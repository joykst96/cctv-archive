//! 완결된 날짜를 NAS로 옮긴다.
//!
//! **파일시스템이 유일한 진실이다.** 이관 여부를 어디에도 기록하지 않는다.
//! "NAS에 같은 바이트로 있나"를 볼 뿐이다. 그래서 멱등하고, 중간에 죽어도 다시 돌리면 이어서 한다.
//!
//! 순서는 절대 바뀌지 않는다: **복사 → NAS에서 다시 읽어 검증 → 그 다음에 로컬 삭제.**

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use crate::clock;
use crate::config::Config;
use crate::library::{segments_in, Day, Library, SegmentName};
use crate::media::index;

/// 비교·복사 버퍼. NFS rsize/wsize가 256KB라 그 배수로 잡는다.
const CHUNK: usize = 1 << 20;

#[derive(Default)]
struct Report {
    copied_files: usize,
    copied_bytes: u64,
    deleted_files: usize,
    flushed_days: Vec<String>,
    skipped_days: Vec<String>,
    errors: Vec<String>,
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

/// 하루치를 옮긴다. **모든 조각이 검증된 뒤에야** 로컬을 지운다.
fn flush_day(
    library: &Library,
    cam: &str,
    day: &Day,
    dry_run: bool,
    report: &mut Report,
) -> io::Result<()> {
    let src_dir = library.record_root.join(cam);
    let dst_dir = library.archive_root.join(cam).join(day.as_str());
    let mut names = segments_in(&src_dir)?;
    names.retain(|n| n.day() == *day);
    if names.is_empty() {
        return Ok(());
    }
    if dry_run {
        let bytes: u64 = names
            .iter()
            .filter_map(|n| src_dir.join(n.as_str()).metadata().ok())
            .map(|m| m.len())
            .sum();
        eprintln!("  [dry-run] {cam}/{day}: 조각 {}개, {:.1}GB", names.len(), bytes as f64 / 1e9);
        report.flushed_days.push(format!("{cam}/{day}"));
        return Ok(());
    }

    std::fs::create_dir_all(dst_dir.join(".idx"))?;
    for name in &names {
        // 인덱스가 없으면 만들어서 함께 옮긴다. 그래야 과거 날짜도 동적 m3u8이 나온다.
        let (src, dst) = (src_dir.join(name.as_str()), dst_dir.join(name.as_str()));
        index::update(&src).map_err(|e| io::Error::other(e.to_string()))?;
        copy_and_verify(&src, &dst, report)?;

        let idx_name = format!("{name}.idx");
        copy_and_verify(
            &src_dir.join(".idx").join(&idx_name),
            &dst_dir.join(".idx").join(&idx_name),
            report,
        )?;
    }

    // 여기까지 왔으면 전부 NAS에 있고 바이트가 같다.
    for name in &names {
        std::fs::remove_file(src_dir.join(name.as_str()))?;
        std::fs::remove_file(src_dir.join(".idx").join(format!("{name}.idx"))).ok();
        report.deleted_files += 1;
    }
    report.flushed_days.push(format!("{cam}/{day}"));
    Ok(())
}

/// 보존기간이 지난 아카이브 날짜 폴더를 지운다.
///
/// **로컬은 건드리지 않는다.** 로컬 삭제는 이관 검증이 끝난 뒤에만, `flush_day`가 한다.
/// 여기서 지우는 것은 유일본이므로, cutoff 계산이 틀리면 되돌릴 수 없다 —
/// 그래서 날짜 산술을 직접 하지 않고 `date`에 맡긴다.
fn retain(cfg: &Config, dry_run: bool) -> io::Result<Vec<String>> {
    if cfg.retention_days == 0 {
        return Ok(Vec::new());
    }
    let archive_root = &cfg.library.archive_root;
    nas_alive(archive_root)?;
    let cutoff = clock::days_ago(cfg.retention_days)?;
    let mut removed = Vec::new();

    let Ok(cams) = std::fs::read_dir(archive_root) else { return Ok(removed) };
    for cam in cams.filter_map(|e| e.ok()) {
        if !cam.file_type()?.is_dir() {
            continue;
        }
        for dirent in std::fs::read_dir(cam.path())?.filter_map(|e| e.ok()) {
            let Some(day) = Day::parse(&dirent.file_name().to_string_lossy()) else {
                continue; // 날짜 폴더가 아니다
            };
            if day >= cutoff {
                continue;
            }
            let label = format!("{}/{day}", cam.file_name().to_string_lossy());
            if dry_run {
                eprintln!("  [dry-run] 삭제 대상 {label}");
            } else {
                std::fs::remove_dir_all(dirent.path())?;
            }
            removed.push(label);
        }
    }
    Ok(removed)
}

/// 마지막 실행 결과. 서버가 `/health`로 노출한다.
/// **DB가 아니라 관측 결과의 기록**이다. 이걸 잃어도 시스템 상태는 파일시스템에 그대로 있다.
fn write_status(library: &Library, report: &Report, retained: &[String]) {
    let ts = clock::now();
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
    let path = library.flush_status_path();
    if let Err(e) = std::fs::write(&path, json) {
        eprintln!("상태 파일을 쓰지 못했다 {}: {e}", path.display());
    }
}

fn flush_all(library: &Library, dry_run: bool) -> io::Result<Report> {
    let mut report = Report::default();
    if !dry_run {
        nas_alive(&library.archive_root)?;
    }
    let today = clock::today()?;

    for dirent in std::fs::read_dir(&library.record_root)? {
        let dirent = dirent?;
        if !dirent.file_type()?.is_dir() {
            continue;
        }
        let cam = dirent.file_name().to_string_lossy().into_owned();
        let names = segments_in(&dirent.path())?;
        let Some(newest) = names.last() else { continue };

        // 지금 ffmpeg가 쓰고 있는 조각. 자정 직후에는 **어제 날짜**일 수 있다
        // (23:50 조각이 00:00:01까지 열려 있다). 그 날짜는 통째로 건너뛴다.
        let live_day = newest.day();

        let mut days: Vec<Day> = names.iter().map(SegmentName::day).collect();
        days.dedup();

        for day in days {
            if day >= today || day == live_day {
                report.skipped_days.push(format!("{cam}/{day}"));
                continue;
            }
            if let Err(e) = flush_day(library, &cam, &day, dry_run, &mut report) {
                report.errors.push(format!("{cam}/{day}: {e}"));
            }
        }
    }
    Ok(report)
}

/// 이관하고, 성공했으면 순환삭제까지. 옮기지 못한 날이 있으면 `false`.
pub fn run(cfg: &Config, dry_run: bool) -> io::Result<bool> {
    let started = std::time::Instant::now();
    let r = flush_all(&cfg.library, dry_run)?;
    eprintln!(
        "{}이관 {}일치, 복사 {}파일 {:.1}GB, 로컬 삭제 {}파일, {:.1}초",
        if dry_run { "[dry-run] " } else { "" },
        r.flushed_days.len(),
        r.copied_files,
        r.copied_bytes as f64 / 1e9,
        r.deleted_files,
        started.elapsed().as_secs_f64()
    );
    if !r.flushed_days.is_empty() {
        eprintln!("  옮김: {}", r.flushed_days.join(", "));
    }
    if !r.skipped_days.is_empty() {
        eprintln!("  건너뜀(진행 중/오늘): {}", r.skipped_days.join(", "));
    }
    for e in &r.errors {
        eprintln!("  실패: {e}");
    }

    // 순환삭제는 이관이 성공했을 때만. 실패한 채로 지우면 유일본이 사라진다.
    let ok = r.errors.is_empty();
    let retained = if ok {
        retain(cfg, dry_run).unwrap_or_else(|e| {
            eprintln!("  순환삭제 실패: {e}");
            Vec::new()
        })
    } else {
        eprintln!("  이관 실패로 순환삭제를 건너뛴다");
        Vec::new()
    };
    if !retained.is_empty() {
        eprintln!("  보존기간 초과 삭제: {}", retained.join(", "));
    }
    if !dry_run {
        write_status(&cfg.library, &r, &retained);
    }
    Ok(ok)
}
