//! 로그인한 세션. 서버를 다시 띄워도 이어지도록 디스크에 남긴다.
//!
//! 토큰 원문은 저장하지 않는다. 파일이 새도 그것으로 로그인할 수 없다.
//! 비밀번호 해시의 지문을 함께 적어, 비밀번호를 바꾸면 전부 무효가 된다.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use blake2::{Blake2s256, Digest};

use crate::config::AuthConfig;
use crate::{clock, files, random};

pub struct Sessions {
    /// 토큰의 해시 → 만료 시각(epoch 초). 쓰는 동안 연장되지 않는다.
    live: Mutex<HashMap<String, u64>>,
    /// 저장은 한 번에 하나. 먼저 만든 목록이 나중 것을 덮으면 로그아웃이 되살아난다.
    saving: Mutex<()>,
    file: PathBuf,
    header: String,
    ttl: Duration,
}

fn digest(s: &str) -> String {
    random::hex(&Blake2s256::digest(s.as_bytes()))
}

impl Sessions {
    pub fn load(cfg: &AuthConfig) -> Self {
        let file = cfg.state_dir.join("sessions");
        let header = format!("#sessions1 {}", digest(&cfg.hash));
        let mut live = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(&file) {
            let mut lines = text.lines();
            if lines.next() == Some(&header) {
                let now = clock::epoch();
                live.extend(lines.filter_map(|l| {
                    let (key, expires) = l.split_once(' ')?;
                    let expires: u64 = expires.parse().ok()?;
                    (expires > now).then(|| (key.to_string(), expires))
                }));
            }
        }
        Sessions { live: Mutex::new(live), saving: Mutex::new(()), file, header, ttl: cfg.session }
    }

    pub fn valid(&self, token: &str, now: u64) -> bool {
        self.live.lock().unwrap().get(&digest(token)).is_some_and(|expires| *expires > now)
    }

    pub fn issue(&self, now: u64) -> String {
        let token = random::token();
        self.live.lock().unwrap().insert(digest(&token), now + self.ttl.as_secs());
        self.save(now);
        token
    }

    pub fn revoke(&self, token: &str) {
        self.live.lock().unwrap().remove(&digest(token));
        self.save(clock::epoch());
    }

    /// 저장에 실패해도 지금 세션은 유효하다. 다시 띄우면 로그아웃될 뿐이다.
    fn save(&self, now: u64) {
        let _one_at_a_time = self.saving.lock().unwrap();
        let mut text = format!("{}\n", self.header);
        {
            let mut live = self.live.lock().unwrap();
            live.retain(|_, expires| *expires > now);
            for (key, expires) in live.iter() {
                text.push_str(&format!("{key} {expires}\n"));
            }
        }
        if let Err(e) = files::write_private(&self.file, text.as_bytes()) {
            eprintln!("세션을 저장하지 못했다 {}: {e}", self.file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(dir: &std::path::Path, hash: &str) -> AuthConfig {
        AuthConfig {
            hash: hash.into(),
            session: Duration::from_secs(100),
            cookie_secure: false,
            client_ip_header: None,
            state_dir: dir.into(),
        }
    }

    #[test]
    fn expires_without_renewal() {
        let dir = tempfile::tempdir().unwrap();
        let s = Sessions::load(&config(dir.path(), "h"));
        let t = s.issue(1000);
        assert!(s.valid(&t, 1050));
        assert!(s.valid(&t, 1099));
        assert!(!s.valid(&t, 1100), "쓰는 동안 연장됐다");
    }

    #[test]
    fn survives_restart_but_not_a_new_password() {
        let dir = tempfile::tempdir().unwrap();
        let now = clock::epoch();
        let t = Sessions::load(&config(dir.path(), "h")).issue(now);
        assert!(!std::fs::read_to_string(dir.path().join("sessions")).unwrap().contains(&t), "토큰 원문을 저장했다");
        assert!(Sessions::load(&config(dir.path(), "h")).valid(&t, now));
        assert!(!Sessions::load(&config(dir.path(), "h2")).valid(&t, now), "비밀번호를 바꿨는데 세션이 남았다");
    }

    #[test]
    fn revoked_stays_revoked_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let s = Sessions::load(&config(dir.path(), "h"));
        let (a, b) = (s.issue(clock::epoch()), s.issue(clock::epoch()));
        s.revoke(&a);
        let again = Sessions::load(&config(dir.path(), "h"));
        assert!(!again.valid(&a, clock::epoch()));
        assert!(again.valid(&b, clock::epoch()));
    }
}
