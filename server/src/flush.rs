//! 완결된 날짜를 NAS로 옮긴다.
//!
//! **파일시스템이 유일한 진실이다.** 이관 여부를 어디에도 기록하지 않는다.
//! "NAS에 같은 바이트로 있나"를 볼 뿐이다. 그래서 멱등하고, 중간에 죽어도 다시 돌리면 이어서 한다.
//!
//! 순서는 절대 바뀌지 않는다: **복사 → NAS에서 다시 읽어 검증 → 그 다음에 로컬 삭제.**

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::index;
use crate::name::parse_segment_name;

/// 비교·복사 버퍼. NFS rsize/wsize가 256KB라 그 배수로 잡는다.
const CHUNK: usize = 1 << 20;

#[derive(Default)]
pub struct Report {
    pub copied_files: usize,
    pub copied_bytes: u64,
    pub deleted_files: usize,
    pub flushed_days: Vec<String>,
    pub skipped_days: Vec<String>,
    pub errors: Vec<String>,
}

/// 마운트는 `hard`,`timeo=600`,`retrans=2`다. **NAS가 죽으면 IO가 영원히 블록된다.**
/// 아무것도 옮기기 전에 쓰고 읽어서 살아 있는지 확인한다.
fn nas_alive(root: &Path) -> io::Result<()> {
    std::fs::create_dir_all(root)?;
    let probe = root.join(".alive");
    let token = format!("{}", std::process::id());
    std::fs::write(&probe, &token)?;
    let back = std::fs::read_to_string(&probe)?;
    std::fs::remove_file(&probe)?;
    if back != token {
        return Err(io::Error::other("NAS 마커를 다시 읽었더니 값이 다르다"));
    }
    Ok(())
}

/// 두 파일이 바이트 단위로 같은가. 해시가 아니라 직접 비교한다 —
/// 의존성이 늘지 않고, 충돌 가능성도 없다. 어차피 양쪽을 다 읽어야 한다.
fn files_equal(a: &Path, b: &Path) -> io::Result<bool> {
    let (ma, mb) = (a.metadata()?, b.metadata()?);
    if ma.len() != mb.len() {
        return Ok(false);
    }
    let (mut fa, mut fb) = (File::open(a)?, File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; CHUNK], vec![0u8; CHUNK]);
    loop {
        let n = fa.read(&mut ba)?;
        if n == 0 {
            return Ok(true);
        }
        fb.read_exact(&mut bb[..n])?;
        if ba[..n] != bb[..n] {
            return Ok(false);
        }
    }
}

/// 이미 같은 바이트로 있으면 건너뛴다. 아니면 `.part`로 쓰고 fsync 후 rename한다.
/// rename은 같은 파일시스템 안이라 원자적이다 — 반쯤 쓰인 파일이 조회에 노출되지 않는다.
///
/// 그리고 **NAS에서 다시 읽어** 검증한다. 쓰는 동안의 검증은 쓰기 오류를 못 잡는다.
fn copy_and_verify(src: &Path, dst: &Path, report: &mut Report) -> io::Result<()> {
    if dst.is_file() && files_equal(src, dst)? {
        return Ok(()); // 지난번에 복사까지는 끝났다
    }
    let part = dst.with_extension("part");
    {
        let mut r = File::open(src)?;
        let mut w = File::create(&part)?;
        let n = io::copy(&mut r, &mut w)?;
        w.flush()?;
        w.sync_all()?;
        report.copied_bytes += n;
    }
    std::fs::rename(&part, dst)?;

    if !files_equal(src, dst)? {
        std::fs::remove_file(dst).ok();
        return Err(io::Error::other(format!("검증 실패: {}", dst.display())));
    }
    report.copied_files += 1;
    Ok(())
}

fn segments_of(dir: &Path, date: &str) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| parse_segment_name(n).is_some() && &n[4..12] == date)
        .collect();
    names.sort();
    Ok(names)
}

/// 하루치를 옮긴다. **모든 조각이 검증된 뒤에야** 로컬을 지운다.
fn flush_day(
    cfg: &Config,
    cam: &str,
    date: &str,
    dry_run: bool,
    report: &mut Report,
) -> io::Result<()> {
    let src_dir = cfg.record_root.join(cam);
    let dst_dir = cfg.archive_root.join(cam).join(date);
    let names = segments_of(&src_dir, date)?;
    if names.is_empty() {
        return Ok(());
    }
    if dry_run {
        let bytes: u64 = names
            .iter()
            .filter_map(|n| src_dir.join(n).metadata().ok())
            .map(|m| m.len())
            .sum();
        eprintln!("  [dry-run] {cam}/{date}: 조각 {}개, {:.1}GB", names.len(), bytes as f64 / 1e9);
        report.flushed_days.push(format!("{cam}/{date}"));
        return Ok(());
    }

    std::fs::create_dir_all(dst_dir.join(".idx"))?;
    for name in &names {
        // 인덱스가 없으면 만들어서 함께 옮긴다. 그래야 과거 날짜도 동적 m3u8이 나온다.
        index::update(&src_dir.join(name)).map_err(|e| io::Error::other(e.to_string()))?;
        copy_and_verify(&src_dir.join(name), &dst_dir.join(name), report)?;

        let idx_name = format!("{name}.idx");
        copy_and_verify(
            &src_dir.join(".idx").join(&idx_name),
            &dst_dir.join(".idx").join(&idx_name),
            report,
        )?;
    }

    // 여기까지 왔으면 전부 NAS에 있고 바이트가 같다.
    for name in &names {
        std::fs::remove_file(src_dir.join(name))?;
        std::fs::remove_file(src_dir.join(".idx").join(format!("{name}.idx"))).ok();
        report.deleted_files += 1;
    }
    report.flushed_days.push(format!("{cam}/{date}"));
    Ok(())
}

/// 오늘 날짜 (로컬). `date +%Y%m%d`. TZ 오프셋과 같은 출처를 쓴다.
fn today() -> io::Result<String> {
    date_arg("+%Y%m%d")
}

/// `date -d "{n} days ago" +%Y%m%d`. 날짜 연산을 직접 하지 않는다 —
/// 윤년·월말을 우리가 다시 구현할 이유가 없다.
fn days_ago(n: u32) -> io::Result<String> {
    let out = std::process::Command::new("date")
        .arg("-d")
        .arg(format!("{n} days ago"))
        .arg("+%Y%m%d")
        .output()?;
    check_date(String::from_utf8_lossy(&out.stdout).trim())
}

fn date_arg(fmt: &str) -> io::Result<String> {
    let out = std::process::Command::new("date").arg(fmt).output()?;
    check_date(String::from_utf8_lossy(&out.stdout).trim())
}

fn check_date(s: &str) -> io::Result<String> {
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(io::Error::other(format!("date가 이상한 값을 줬다: {s}")));
    }
    Ok(s.to_string())
}

/// 보존기간이 지난 아카이브 날짜 폴더를 지운다.
///
/// **로컬은 건드리지 않는다.** 로컬 삭제는 이관 검증이 끝난 뒤에만, `flush_day`가 한다.
/// 여기서 지우는 것은 유일본이므로, cutoff 계산이 틀리면 되돌릴 수 없다 —
/// 그래서 날짜 산술을 직접 하지 않고 `date`에 맡긴다.
pub fn retain(cfg: &Config, dry_run: bool) -> io::Result<Vec<String>> {
    if cfg.retention_days == 0 {
        return Ok(Vec::new());
    }
    nas_alive(&cfg.archive_root)?;
    let cutoff = days_ago(cfg.retention_days)?;
    let mut removed = Vec::new();

    let Ok(cams) = std::fs::read_dir(&cfg.archive_root) else { return Ok(removed) };
    for cam in cams.filter_map(|e| e.ok()) {
        if !cam.file_type()?.is_dir() {
            continue;
        }
        for day in std::fs::read_dir(cam.path())?.filter_map(|e| e.ok()) {
            let date = day.file_name().to_string_lossy().into_owned();
            if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
                continue; // 날짜 폴더가 아니다
            }
            if date >= cutoff {
                continue;
            }
            let label = format!("{}/{date}", cam.file_name().to_string_lossy());
            if dry_run {
                eprintln!("  [dry-run] 삭제 대상 {label}");
            } else {
                std::fs::remove_dir_all(day.path())?;
            }
            removed.push(label);
        }
    }
    Ok(removed)
}

/// 마지막 실행 결과. 서버가 `/health`로 노출한다.
/// **DB가 아니라 관측 결과의 기록**이다. 이걸 잃어도 시스템 상태는 파일시스템에 그대로 있다.
pub fn write_status(cfg: &Config, report: &Report, retained: &[String]) {
    let ts = std::process::Command::new("date")
        .arg("+%Y-%m-%dT%H:%M:%S%:z")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let errs: Vec<String> = report.errors.iter().map(|e| format!("{e:?}")).collect();
    let json = format!(
        r#"{{"at":"{ts}","ok":{},"flushed":{},"copied_bytes":{},"deleted_files":{},"retained_removed":{},"errors":[{}]}}"#,
        report.errors.is_empty(),
        report.flushed_days.len(),
        report.copied_bytes,
        report.deleted_files,
        retained.len(),
        errs.join(",")
    );
    let path = cfg.record_root.join(".flush-status.json");
    if let Err(e) = std::fs::write(&path, json) {
        eprintln!("상태 파일을 쓰지 못했다 {}: {e}", path.display());
    }
}

pub fn flush_all(cfg: &Config, dry_run: bool) -> io::Result<Report> {
    let mut report = Report::default();
    if !dry_run {
        nas_alive(&cfg.archive_root)?;
    }
    let today = today()?;

    for dirent in std::fs::read_dir(&cfg.record_root)? {
        let dirent = dirent?;
        if !dirent.file_type()?.is_dir() {
            continue;
        }
        let cam = dirent.file_name().to_string_lossy().into_owned();
        let dir = dirent.path();

        let mut names: Vec<String> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| parse_segment_name(n).is_some())
            .collect();
        if names.is_empty() {
            continue;
        }
        names.sort();

        // 지금 ffmpeg가 쓰고 있는 조각. 자정 직후에는 **어제 날짜**일 수 있다
        // (23:50 조각이 00:00:01까지 열려 있다). 그 날짜는 통째로 건너뛴다.
        let live_date = names.last().unwrap()[4..12].to_string();

        let mut dates: Vec<String> = names.iter().map(|n| n[4..12].to_string()).collect();
        dates.dedup();

        for date in dates {
            if date >= today || date == live_date {
                report.skipped_days.push(format!("{cam}/{date}"));
                continue;
            }
            if let Err(e) = flush_day(cfg, &cam, &date, dry_run, &mut report) {
                report.errors.push(format!("{cam}/{date}: {e}"));
            }
        }
    }
    Ok(report)
}
