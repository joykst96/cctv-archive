//! 로그인 시도 세기.
//!
//! - 주소마다 다섯 번 틀리면 15분 막는다. 되풀이하면 두 배씩, 최대 하루.
//! - 같은 주소는 한 번에 하나만 검사한다.
//! - 전체 실패가 한 시간에 100번을 넘으면 알리고 응답을 늦춘다. **막지는 않는다.**
//!
//! 이미 로그인한 세션은 여기를 지나지 않는다.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{IpAddr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::files;

const MAX_FAILURES: u32 = 5;
const FIRST_BLOCK: u64 = 15 * 60;
const LONGEST_BLOCK: u64 = 24 * 3600;
/// 막히기 전의 실패는 이만큼 조용하면 잊는다.
const FORGET_FAILURES: u64 = 3600;
/// 막힌 전력은 풀리고 나서 이만큼 조용하면 잊는다.
const FORGET_BLOCKS: u64 = 24 * 3600;
const ATTACK_WINDOW: u64 = 3600;
const ATTACK_FAILURES: usize = 100;
/// 기억하는 주소 수. 넘치면 막힌 적 없는 것 가운데 오래 조용했던 것부터 잊는다.
const MAX_CLIENTS: usize = 10_000;

#[derive(Default)]
struct Client {
    failures: u32,
    blocks: u32,
    blocked_until: u64,
    last: u64,
    checking: bool,
}

#[derive(Default)]
struct State {
    clients: HashMap<IpAddr, Client>,
    /// 전체 실패 시각.
    recent: VecDeque<u64>,
    alerted_at: Option<u64>,
}

pub struct Attempts {
    state: Mutex<State>,
    saving: Mutex<()>,
    dir: PathBuf,
}

#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// 같은 주소의 앞선 시도가 아직 끝나지 않았다.
    Busy,
    Blocked { seconds: u64 },
}

pub struct Failure {
    pub blocked: bool,
    pub under_attack: bool,
    pub alert: bool,
}

/// 진행 중인 시도 하나. 놓으면 같은 주소가 다시 시도할 수 있다.
pub struct Attempt {
    attempts: Arc<Attempts>,
    key: IpAddr,
}

/// IPv6는 한 집이 /64를 통째로 받는다. 주소 하나씩 세면 제한이 없는 것과 같다.
fn key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & (!0u128 << 64))),
        v4 => v4,
    }
}

fn unlock_marker(dir: &Path) -> PathBuf {
    dir.join("unlock")
}

fn blocks_file(dir: &Path) -> PathBuf {
    dir.join("login-blocks")
}

/// 차단을 전부 풀어 달라고 남긴다. 돌고 있는 서버가 다음 로그인 때 보고 지운다.
pub fn request_unlock(dir: &Path) -> io::Result<()> {
    files::write_private(&unlock_marker(dir), b"")
}

impl Attempts {
    pub fn load(dir: &Path) -> Self {
        let mut state = State::default();
        for line in std::fs::read_to_string(blocks_file(dir)).unwrap_or_default().lines() {
            let mut f = line.split(' ');
            let mut parsed = || -> Option<(IpAddr, Client)> {
                let ip = f.next()?.parse().ok()?;
                let blocks = f.next()?.parse().ok()?;
                let blocked_until = f.next()?.parse().ok()?;
                Some((ip, Client { blocks, blocked_until, last: blocked_until, ..Client::default() }))
            };
            state.clients.extend(parsed());
        }
        Attempts { state: Mutex::new(state), saving: Mutex::new(()), dir: dir.into() }
    }

    pub fn begin(self: &Arc<Self>, ip: IpAddr, now: u64) -> Result<Attempt, Refusal> {
        let key = key(ip);
        let mut state = self.state.lock().unwrap();
        if std::fs::remove_file(unlock_marker(&self.dir)).is_ok() {
            state.clients.values_mut().for_each(|c| {
                (c.failures, c.blocks, c.blocked_until) = (0, 0, 0);
            });
            // 남겨 두면 다시 띄울 때 차단이 되살아난다.
            std::fs::remove_file(blocks_file(&self.dir)).ok();
            eprintln!("로그인 차단을 전부 풀었다");
        }
        if state.clients.len() >= MAX_CLIENTS && !state.clients.contains_key(&key) {
            let idle = state.clients.iter().filter(|(_, c)| !c.checking);
            if let Some(oldest) = idle.min_by_key(|(_, c)| (c.blocks > 0, c.last)).map(|(k, _)| *k) {
                state.clients.remove(&oldest);
            }
        }

        let c = state.clients.entry(key).or_default();
        // 시계가 뒤로 갔다면 가장 긴 차단보다 오래 남을 수 없다.
        c.blocked_until = c.blocked_until.min(now + LONGEST_BLOCK);
        if c.blocked_until > now {
            return Err(Refusal::Blocked { seconds: c.blocked_until - now });
        }
        if c.checking {
            return Err(Refusal::Busy);
        }
        if now.saturating_sub(c.last.max(c.blocked_until)) > FORGET_BLOCKS {
            c.blocks = 0;
        }
        if now.saturating_sub(c.last) > FORGET_FAILURES {
            c.failures = 0;
        }
        c.checking = true;
        c.last = now;
        c.failures += 1;
        if c.failures >= MAX_FAILURES {
            c.blocked_until = now + (FIRST_BLOCK << c.blocks.min(10)).min(LONGEST_BLOCK);
            c.blocks += 1;
            c.failures = 0;
        }
        Ok(Attempt { attempts: self.clone(), key })
    }

    /// 막힌 주소만 남긴다. 다시 띄워서 차단을 벗어날 수 없게.
    fn save(&self) {
        let _one_at_a_time = self.saving.lock().unwrap();
        let text: String = {
            let state = self.state.lock().unwrap();
            let blocked = state.clients.iter().filter(|(_, c)| c.blocks > 0);
            blocked.map(|(ip, c)| format!("{ip} {} {}\n", c.blocks, c.blocked_until)).collect()
        };
        if let Err(e) = files::write_private(&blocks_file(&self.dir), text.as_bytes()) {
            eprintln!("로그인 차단을 저장하지 못했다: {e}");
        }
    }
}

impl Attempt {
    pub fn succeed(&self) {
        let was_blocked = {
            let mut state = self.attempts.state.lock().unwrap();
            let Some(c) = state.clients.get_mut(&self.key) else { return };
            (c.failures, c.blocked_until) = (0, 0);
            std::mem::take(&mut c.blocks) > 0
        };
        if was_blocked {
            self.attempts.save();
        }
    }

    pub fn fail(&self, now: u64) -> Failure {
        let failure = {
            let mut state = self.attempts.state.lock().unwrap();
            state.recent.push_back(now);
            while state.recent.front().is_some_and(|t| t + ATTACK_WINDOW < now) {
                state.recent.pop_front();
            }
            let under_attack = state.recent.len() > ATTACK_FAILURES;
            let alert = under_attack && state.alerted_at.is_none_or(|t| t + ATTACK_WINDOW < now);
            if alert {
                state.alerted_at = Some(now);
            }
            let blocked = state.clients.get(&self.key).is_some_and(|c| c.blocked_until > now);
            Failure { blocked, under_attack, alert }
        };
        if failure.blocked {
            self.attempts.save();
        }
        failure
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if let Some(c) = self.attempts.state.lock().unwrap().clients.get_mut(&self.key) {
            c.checking = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> (tempfile::TempDir, Arc<Attempts>) {
        let dir = tempfile::tempdir().unwrap();
        let a = Arc::new(Attempts::load(dir.path()));
        (dir, a)
    }
    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }
    fn fail(a: &Arc<Attempts>, who: &str, now: u64) -> Failure {
        a.begin(ip(who), now).ok().expect("거절됐다").fail(now)
    }
    fn refused(a: &Arc<Attempts>, who: &str, now: u64) -> Option<Refusal> {
        a.begin(ip(who), now).err()
    }

    #[test]
    fn five_failures_block_for_longer_each_time() {
        let (_d, a) = fresh();
        let mut now = 1000;
        for minutes in [15, 30, 60] {
            for n in 1..=5 {
                assert_eq!(fail(&a, "10.0.0.1", now).blocked, n == 5);
            }
            assert_eq!(refused(&a, "10.0.0.1", now), Some(Refusal::Blocked { seconds: minutes * 60 }));
            assert_eq!(refused(&a, "10.0.0.2", now), None, "남까지 막혔다");
            now += minutes * 60;
        }
    }

    #[test]
    fn success_clears_the_count() {
        let (_d, a) = fresh();
        for _ in 0..3 {
            (0..4).for_each(|_| assert!(!fail(&a, "10.0.0.1", 1000).blocked));
            a.begin(ip("10.0.0.1"), 1000).ok().unwrap().succeed();
        }
    }

    /// 다섯 번째에 맞히면 막히지 않는다.
    #[test]
    fn fifth_try_can_still_succeed() {
        let (_d, a) = fresh();
        (0..4).for_each(|_| drop(fail(&a, "10.0.0.1", 1000)));
        a.begin(ip("10.0.0.1"), 1000).ok().unwrap().succeed();
        assert_eq!(refused(&a, "10.0.0.1", 1000), None);
    }

    /// 결과를 기다리지 않고 접속을 끊어도 한 번으로 센다.
    #[test]
    fn abandoned_attempts_count() {
        let (_d, a) = fresh();
        (0..5).for_each(|_| drop(a.begin(ip("10.0.0.1"), 1000).ok().unwrap()));
        assert!(matches!(refused(&a, "10.0.0.1", 1000), Some(Refusal::Blocked { .. })));
    }

    #[test]
    fn one_attempt_at_a_time_per_address() {
        let (_d, a) = fresh();
        let first = a.begin(ip("10.0.0.1"), 1000).ok().unwrap();
        assert_eq!(refused(&a, "10.0.0.1", 1000), Some(Refusal::Busy));
        assert_eq!(refused(&a, "::ffff:10.0.0.1", 1000), Some(Refusal::Busy));
        drop(first);
        assert_eq!(refused(&a, "10.0.0.1", 1000), None);
    }

    #[test]
    fn ipv6_is_counted_per_64() {
        let (_d, a) = fresh();
        for i in 1..=5 {
            fail(&a, &format!("2001:db8:0:1::{i}"), 1000);
        }
        assert!(refused(&a, "2001:db8:0:1:ffff::9", 1000).is_some());
        assert!(refused(&a, "2001:db8:0:2::1", 1000).is_none());
    }

    #[test]
    fn blocks_survive_restart_and_unlock_clears_them() {
        let (d, a) = fresh();
        (0..5).for_each(|_| drop(fail(&a, "10.0.0.1", 1000)));
        let a = Arc::new(Attempts::load(d.path()));
        assert!(refused(&a, "10.0.0.1", 1001).is_some(), "다시 띄웠더니 풀렸다");
        request_unlock(d.path()).unwrap();
        assert!(refused(&a, "10.0.0.1", 1001).is_none());
        let again = Arc::new(Attempts::load(d.path()));
        assert!(refused(&again, "10.0.0.1", 1001).is_none(), "풀었는데 다시 띄우니 되살아났다");
        assert!(!unlock_marker(d.path()).exists());
    }

    #[test]
    fn widespread_failures_alert_once_an_hour_and_never_block_others() {
        let (_d, a) = fresh();
        let mut alerts = 0;
        for i in 0..300u32 {
            let f = fail(&a, &format!("10.1.{}.{}", i / 250, i % 250), 1000 + u64::from(i));
            assert_eq!(f.under_attack, i >= 100);
            alerts += u32::from(f.alert);
        }
        assert_eq!(alerts, 1);
        assert!(refused(&a, "10.9.9.9", 1300).is_none(), "주인까지 막혔다");
        assert!(!fail(&a, "10.9.9.9", 1300 + 3700).under_attack);
    }

    #[test]
    fn remembers_a_bounded_number_of_addresses() {
        let (_d, a) = fresh();
        (0..5).for_each(|_| drop(fail(&a, "192.0.2.1", 999)));
        for i in 0..MAX_CLIENTS as u32 + 50 {
            drop(a.begin(IpAddr::V4((0x0a00_0000 + i).into()), 1000 + u64::from(i)));
        }
        assert_eq!(a.state.lock().unwrap().clients.len(), MAX_CLIENTS);
        assert!(refused(&a, "192.0.2.1", 1000).is_some(), "주소를 많이 만들어 차단을 밀어냈다");
    }
}
