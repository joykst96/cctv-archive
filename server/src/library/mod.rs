//! 어떤 녹화가 어디 있나. **디스크 배치를 아는 유일한 곳이다.**
//!
//! ```text
//! record/{cam}/seg_YYYYMMDD_HHMMSS.ts              오늘. 평평하다
//! archive/{cam}/{YYYYMMDD}/seg_YYYYMMDD_HHMMSS.ts  이관된 과거
//! ```
//!
//! [`CamId`], [`Day`], [`SegmentName`]은 검사를 통과해야만 만들어진다.
//! 이 타입을 요구하는 함수에는 검사하지 않은 문자열을 넘길 수 없다.

mod name;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub use name::{SegmentName, SegmentTime};

/// `cam1`, `cam2` 같은 이름만. 디렉터리 이름이 경로 조작에 쓰이지 않도록 문자를 제한한다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CamId(String);

impl CamId {
    pub fn parse(s: &str) -> Option<Self> {
        let ok = !s.is_empty()
            && s.len() <= 16
            && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        ok.then(|| CamId(s.to_string()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `YYYYMMDD`. 사전순이 곧 시간순이라 그대로 비교한다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(String);

impl Day {
    pub fn parse(s: &str) -> Option<Self> {
        (s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit())).then(|| Day(s.to_string()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 디렉터리 안의 조각을 시간순으로. `.idx`와 우리가 만들지 않은 파일은 걸러진다.
pub fn segments_in(dir: &Path) -> io::Result<Vec<SegmentName>> {
    let mut names = Vec::new();
    for dirent in std::fs::read_dir(dir)? {
        names.extend(SegmentName::parse(&dirent?.file_name().to_string_lossy()));
    }
    names.sort();
    Ok(names)
}

/// 하루치 조각이 있는 디렉터리.
pub struct DayDir {
    pub path: PathBuf,
    /// ffmpeg가 이 디렉터리에 지금 쓰고 있다.
    pub live: bool,
}

pub struct Library {
    /// 오늘 녹화가 쌓이는 뿌리.
    pub record_root: PathBuf,
    /// 이관된 과거 날짜의 뿌리. 없어도 된다(아직 이관 전).
    pub archive_root: PathBuf,
}

impl Library {
    /// **로컬이 이긴다** — 이관 도중이라 아카이브가 아직 불완전할 수 있고,
    /// 로컬은 검증이 끝나야 지워지기 때문이다.
    pub fn day_dir(&self, cam: &CamId, day: &Day) -> Option<DayDir> {
        let live = self.record_root.join(cam.as_str());
        if segments_in(&live).is_ok_and(|names| names.iter().any(|n| n.day() == *day)) {
            return Some(DayDir { path: live, live: true });
        }
        let archived = self.archive_root.join(cam.as_str()).join(day.as_str());
        archived.is_dir().then_some(DayDir { path: archived, live: false })
    }

    /// 조각 하나의 실제 위치.
    ///
    /// ⚠ `day`는 검사하지 않은 문자열이다. 2단계에서 [`Day`]로 바꾼다
    /// (테스트 `date_part_of_segment_url_is_validated`).
    pub fn segment_path(&self, cam: &CamId, day: &str, name: &SegmentName) -> Option<PathBuf> {
        let live = self.record_root.join(cam.as_str()).join(name.as_str());
        if live.is_file() {
            return Some(live);
        }
        let archived = self.archive_root.join(cam.as_str()).join(day).join(name.as_str());
        archived.is_file().then_some(archived)
    }

    /// 마지막 이관 결과. 이관자가 쓰고 `/health`가 읽는다.
    pub fn flush_status_path(&self) -> PathBuf {
        self.record_root.join(".flush-status.json")
    }

    /// 카메라와 날짜를 훑는다. 하드코딩하지 않는다 —
    /// 카메라를 추가하려면 `record/`에 디렉터리를 하나 더 만들면 된다.
    /// 날짜는 로컬과 아카이브를 합친다.
    pub fn cameras(&self) -> io::Result<Vec<(CamId, Vec<Day>)>> {
        let mut cameras = Vec::new();
        for dirent in std::fs::read_dir(&self.record_root)? {
            let dirent = dirent?;
            if !dirent.file_type()?.is_dir() {
                continue;
            }
            let Some(cam) = CamId::parse(&dirent.file_name().to_string_lossy()) else { continue };
            let local = segments_in(&dirent.path()).unwrap_or_default();
            let mut days: Vec<Day> = local.iter().map(SegmentName::day).collect();

            // 아카이브는 날짜 폴더다. 폴더 이름이 곧 날짜.
            if let Ok(archived) = std::fs::read_dir(self.archive_root.join(cam.as_str())) {
                days.extend(
                    archived
                        .filter_map(|e| e.ok())
                        .filter_map(|e| Day::parse(&e.file_name().to_string_lossy())),
                );
            }
            days.sort_unstable();
            days.dedup();
            if !days.is_empty() {
                cameras.push((cam, days));
            }
        }
        cameras.sort();
        Ok(cameras)
    }
}
