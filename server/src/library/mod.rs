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

use std::collections::BTreeMap;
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
        let ok = s.len() == 8
            && s.bytes().all(|b| b.is_ascii_digit())
            && ("01"..="12").contains(&&s[4..6])
            && ("01"..="31").contains(&&s[6..8]);
        ok.then(|| Day(s.to_string()))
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

/// 없는 디렉터리는 비어 있는 것과 같다.
fn segments_if_any(dir: &Path) -> io::Result<Vec<SegmentName>> {
    match segments_in(dir) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(Vec::new()),
        result => result,
    }
}

/// 디스크에 있는 조각 하나.
pub struct Segment {
    pub name: SegmentName,
    pub path: PathBuf,
    /// ffmpeg가 지금 쓰고 있다.
    pub growing: bool,
}

pub struct Library {
    /// 오늘 녹화가 쌓이는 뿌리.
    pub record_root: PathBuf,
    /// 이관된 과거 날짜의 뿌리. 없어도 된다(아직 이관 전).
    pub archive_root: PathBuf,
}

impl Library {
    /// 하루치 조각을 시간순으로. 이관이 삭제 도중에 끊기면 하루가 로컬과 아카이브에
    /// 나뉘어 있으므로 **조각마다** 합친다. 양쪽에 있으면 로컬을 쓴다.
    pub fn day_segments(&self, cam: &CamId, day: &Day) -> io::Result<Vec<Segment>> {
        let record_dir = self.record_root.join(cam.as_str());
        let local = segments_if_any(&record_dir)?;
        // 디렉터리 **전체**에서 가장 나중 조각이 지금 녹화 중인 조각이다.
        let newest = local.last().cloned();

        let mut found = BTreeMap::new();
        // 녹화 중인 날은 이관된 적이 없다. NAS가 멈춰도 오늘은 볼 수 있어야 하므로 건드리지 않는다.
        if newest.as_ref().is_none_or(|n| n.day() != *day) {
            let archive_dir = self.archive_day(cam, day);
            for name in segments_if_any(&archive_dir)? {
                let path = archive_dir.join(name.as_str());
                found.insert(name, path);
            }
        }
        for name in local.into_iter().filter(|n| n.day() == *day) {
            let path = record_dir.join(name.as_str());
            found.insert(name, path);
        }
        Ok(found
            .into_iter()
            .map(|(name, path)| Segment { growing: newest.as_ref() == Some(&name), name, path })
            .collect())
    }

    fn archive_day(&self, cam: &CamId, day: &Day) -> PathBuf {
        self.archive_root.join(cam.as_str()).join(day.as_str())
    }

    /// 조각 하나의 실제 위치.
    pub fn segment_path(&self, cam: &CamId, day: &Day, name: &SegmentName) -> Option<PathBuf> {
        let local = self.record_root.join(cam.as_str()).join(name.as_str());
        if local.is_file() {
            return Some(local);
        }
        let archived = self.archive_day(cam, day).join(name.as_str());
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
