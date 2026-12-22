//! 감시. 녹화나 이관이 멈추면 알린다.
//!
//! 컨테이너 상태로는 알 수 없다. 카메라가 데이터만 안 보내면 녹화기는 살아 있다.
//! 그래서 결과물을 본다: **조각이 지금도 자라고 있는가, 이관이 최근에 성공했는가.**

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::flush;
use crate::clock;
use crate::config::Config;
use crate::library::{segments_in, CamId};
use crate::notify::Notifier;

const INTERVAL: Duration = Duration::from_secs(60);
/// 이관은 매시간 돈다. 하루치를 옮기는 데 십수 분 걸리는 것을 감안한다.
const FLUSH_OVERDUE: u64 = 3 * 3600;
/// 풀리지 않은 문제는 하루에 한 번 다시 알린다.
const REMIND: u64 = 24 * 3600;

/// 문제의 이름 → 설명. 이름이 같으면 같은 문제다.
pub type Problems = BTreeMap<String, String>;

/// 마지막으로 조각에 쓴 뒤 지난 시간. 조각이 하나도 없으면 `None`.
///
/// 이름이 아니라 수정 시각을 본다. 시계가 튀어 미래 이름의 조각이 남아 있어도 속지 않는다.
fn idle(cfg: &Config, cam: &str) -> io::Result<Option<Duration>> {
    let dir = cfg.library.record_root.join(cam);
    let mut newest: Option<SystemTime> = None;
    for name in segments_in(&dir)? {
        // 훑는 사이에 이관자가 지울 수 있다.
        if let Ok(modified) = dir.join(name.as_str()).metadata().and_then(|m| m.modified()) {
            newest = newest.max(Some(modified));
        }
    }
    Ok(newest.map(|t| t.elapsed().unwrap_or_default()))
}

/// 지금 잘못된 것. `started`는 서버가 뜬 시각(epoch 초)이다.
/// 로컬만 본다. NAS가 멈췄을 때 감시까지 같이 멈추면 안 된다.
pub fn problems(cfg: &Config, started: u64) -> Problems {
    let mut out = Problems::new();

    if cfg.stall_minutes > 0 {
        match std::fs::read_dir(&cfg.library.record_root) {
            Err(e) => drop(out.insert("녹화 폴더".into(), format!("녹화 폴더를 읽지 못합니다: {e}"))),
            Ok(dirs) => {
                for d in dirs.filter_map(Result::ok) {
                    let name = d.file_name().to_string_lossy().into_owned();
                    if CamId::parse(&name).is_none() || !d.path().is_dir() {
                        continue;
                    }
                    match idle(cfg, &name) {
                        Err(e) => drop(out.insert(name.clone(), format!("{name}: 녹화 폴더를 읽지 못합니다: {e}"))),
                        Ok(Some(t)) if t.as_secs() >= cfg.stall_minutes * 60 => {
                            out.insert(name.clone(), format!("{name}: 녹화가 멈췄습니다. 마지막 기록이 {}분 전입니다.", t.as_secs() / 60));
                        }
                        Ok(_) => {}
                    }
                }
            }
        }
    }

    let status = flush::Status::read(&cfg.library);
    let now = clock::epoch();
    if let Some(first) = status.errors.first() {
        out.insert("이관".into(), format!("이관에 실패했습니다: {first}"));
    } else if now.saturating_sub(status.last_success.unwrap_or(started)) > FLUSH_OVERDUE {
        out.insert("이관".into(), "이관이 3시간 넘게 성공하지 않았습니다.".into());
    }
    out
}

/// 무엇을 알렸는지. 같은 문제를 매분 보내지 않는다.
#[derive(Default)]
struct Announced(BTreeMap<String, u64>);

impl Announced {
    fn update(&mut self, problems: &Problems, now: u64) -> Vec<String> {
        let mut messages = Vec::new();
        for (key, text) in problems {
            let due = self.0.get(key).is_none_or(|sent| now.saturating_sub(*sent) >= REMIND);
            if due {
                messages.push(text.clone());
                self.0.insert(key.clone(), now);
            }
        }
        self.0.retain(|key, _| {
            let still = problems.contains_key(key);
            if !still {
                messages.push(format!("{key}: 다시 정상입니다."));
            }
            still
        });
        messages
    }
}

/// 서버 안에서 계속 돈다. 파일이 잠기거나 느려도 재생에 영향이 없도록 전용 스레드를 쓴다.
pub fn spawn(cfg: Arc<Config>, notifier: Notifier, started: u64) {
    std::thread::spawn(move || {
        let mut announced = Announced::default();
        // 막 켜졌으면 녹화기도 붙는 중이다. 한 번은 기다려 준다.
        std::thread::sleep(Duration::from_secs(cfg.stall_minutes.max(1) * 60));
        loop {
            for message in announced.update(&problems(&cfg, started), clock::epoch()) {
                notifier.send(&message);
            }
            std::thread::sleep(INTERVAL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announces_start_daily_reminder_and_recovery_once() {
        let mut a = Announced::default();
        let bad = Problems::from([("cam1".into(), "멈춤".into())]);
        assert_eq!(a.update(&bad, 1000), ["멈춤"]);
        assert!(a.update(&bad, 1060).is_empty(), "매분 보낸다");
        assert_eq!(a.update(&bad, 1000 + REMIND), ["멈춤"]);
        assert_eq!(a.update(&Problems::new(), 2 * REMIND), ["cam1: 다시 정상입니다."]);
        assert!(a.update(&Problems::new(), 2 * REMIND + 60).is_empty());
    }
}
