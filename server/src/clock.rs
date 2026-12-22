//! 시각과 날짜. 달력은 시스템의 `date`에 맡긴다 —
//! 윤년·월말·시간대를 우리가 다시 구현할 이유가 없고, 보존 삭제가 이 값을 믿는다.

use std::io;
use std::process::Command;

use crate::library::Day;

fn date(args: &[&str]) -> io::Result<String> {
    let out = Command::new("date").args(args).output()?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn day(args: &[&str]) -> io::Result<Day> {
    let s = date(args)?;
    Day::parse(&s).ok_or_else(|| io::Error::other(format!("date가 이상한 값을 줬다: {s}")))
}

/// 오늘 날짜 (로컬). 파일명을 만드는 녹화기와 같은 `TZ`를 쓴다.
pub fn today() -> io::Result<Day> {
    day(&["+%Y%m%d"])
}

pub fn days_ago(n: u32) -> io::Result<Day> {
    day(&["-d", &format!("{n} days ago"), "+%Y%m%d"])
}

/// `2026-07-10T03:00:01+09:00`. 기록용이라 실패하면 빈 문자열이다.
pub fn now() -> String {
    date(&["+%Y-%m-%dT%H:%M:%S%:z"]).unwrap_or_default()
}

/// epoch 초. 경과 시간을 재는 용도라 시간대가 없다.
pub fn epoch() -> u64 {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs())
}

/// 시스템 TZ의 오프셋. `date +%z`가 주는 `+0900` 그대로.
pub fn utc_offset() -> Option<String> {
    date(&["+%z"]).ok()
}
