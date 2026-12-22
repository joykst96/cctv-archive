//! 이관과 순환삭제. **이 프로그램에서 녹화를 지우는 유일한 코드다.**
//!
//! 로컬 삭제는 아카이브에 같은 바이트가 있을 때만, 아카이브 삭제는 보존기간이 지났을 때만.
//! 여기 있는 테스트가 깨지면 고칠 것은 테스트가 아니라 코드다.
//!
//! 바이너리가 `date` 명령을 쓰므로 Windows에서는 Git Bash에서 돌린다.

mod common;
use common::*;
use std::fs;
use std::process::Output;

fn seg(date: &str, time: &str) -> String {
    format!("seg_{date}_{time}.ts")
}

fn flush(s: &Site) -> Output {
    flush_with(s, &[], &[])
}

fn flush_with(s: &Site, flags: &[&str], env: &[(&str, &str)]) -> Output {
    s.run(&[&["flush"], flags].concat(), &[&[("CCTV_RETENTION_DAYS", "60")], env].concat())
}

fn status(s: &Site) -> String {
    fs::read_to_string(s.record().join(".flush-status.json")).unwrap()
}

/// 끝난 하루(조각 3개)와, 지금 녹화 중인 오늘 조각 하나.
fn with_finished_day() -> (Site, String, Vec<String>) {
    let s = Site::new();
    let day = days_ago(2);
    let names: Vec<String> = ["100000", "101000", "102000"].map(|t| seg(&day, t)).into();
    for (i, n) in names.iter().enumerate() {
        put(s.live("cam1", n), &steady(i as u64 * 600 * HZ, 20));
    }
    put(s.live("cam1", &seg(&days_ago(0), "000001")), &steady(1800 * HZ, 20));
    (s, day, names)
}

#[test]
fn moves_a_finished_day() {
    let (s, day, names) = with_finished_day();
    let originals: Vec<_> = names.iter().map(|n| fs::read(s.live("cam1", n)).unwrap()).collect();
    let out = flush(&s);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    for (n, original) in names.iter().zip(&originals) {
        assert_eq!(&fs::read(s.archived("cam1", n)).unwrap(), original, "{n}: 바이트가 다르다");
        assert!(s.archive().join(format!("cam1/{day}/.idx/{n}.idx")).is_file(), "{n}: 인덱스");
        assert!(!s.live("cam1", n).exists(), "{n}: 로컬에 남았다");
    }
    assert!(s.live("cam1", &seg(&days_ago(0), "000001")).is_file(), "오늘 것을 건드렸다");
    assert!(status(&s).contains(r#""ok":true,"flushed":1"#), "{}", status(&s));
    let leftovers: Vec<_> = s.snapshot().into_iter().filter(|(p, _)| p.ends_with(".part")).collect();
    assert!(leftovers.is_empty());

    // 다시 돌려도 아무 일이 없다.
    let before = fs::read_dir(s.archive().join("cam1").join(&day)).unwrap().count();
    assert!(flush(&s).status.success());
    assert_eq!(fs::read_dir(s.archive().join("cam1").join(&day)).unwrap().count(), before);
}

/// 자정 직후에는 가장 나중 조각이 **어제 날짜**이면서 아직 열려 있다.
#[test]
fn leaves_the_day_that_is_still_being_written() {
    let s = Site::new();
    let (older, newest_day) = (days_ago(2), days_ago(1));
    put(s.live("cam1", &seg(&older, "120000")), &steady(0, 20));
    put(s.live("cam1", &seg(&newest_day, "233000")), &steady(600 * HZ, 20));
    put(s.live("cam1", &seg(&newest_day, "235000")), &steady(1800 * HZ, 20));
    assert!(flush(&s).status.success());
    assert!(!s.live("cam1", &seg(&older, "120000")).exists());
    for t in ["233000", "235000"] {
        assert!(s.live("cam1", &seg(&newest_day, t)).is_file(), "쓰고 있는 날을 옮겼다");
    }
}

#[test]
fn dry_run_changes_nothing() {
    let (s, _, _) = with_finished_day();
    put(s.archived("cam1", &seg(&days_ago(400), "120000")), b"old");
    let before = s.snapshot();
    let out = s.run(&["flush", "--dry-run"], &[("CCTV_RETENTION_DAYS", "60")]);
    assert!(out.status.success());
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(log.contains("삭제 대상"), "보존 삭제 예정이 안 보인다: {log}");
    assert!(before == s.snapshot(), "dry-run이 무언가를 바꿨다");
}

/// 아카이브에 **크기는 같고 내용이 다른** 파일이 있으면 믿지 않고 다시 쓴다.
#[test]
fn rewrites_a_corrupt_archive_copy_before_deleting() {
    let (s, _, names) = with_finished_day();
    let original = fs::read(s.live("cam1", &names[1])).unwrap();
    let mut corrupt = original.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0xff;
    put(s.archived("cam1", &names[1]), &corrupt);
    assert!(flush(&s).status.success());
    assert_eq!(fs::read(s.archived("cam1", &names[1])).unwrap(), original);
}

/// 하나라도 옮기지 못하면 그날 로컬은 **하나도** 지우지 않고, 보존 삭제도 멈춘다.
#[test]
fn failure_keeps_local_files_but_not_expired_ones() {
    let (s, _, names) = with_finished_day();
    let expired = s.archived("cam1", &seg(&days_ago(400), "120000"));
    put(expired.clone(), b"old");
    // 마지막 조각 자리를 디렉터리로 막아 rename이 실패하게 한다.
    put(s.archived("cam1", &names[2]).join("blocker"), b"x");

    let out = flush(&s);
    assert!(!out.status.success(), "실패했는데 성공으로 끝났다");
    for n in &names {
        assert!(s.live("cam1", n).is_file(), "{n}: 이관이 실패했는데 지웠다");
    }
    // 아카이브가 가득 차서 실패한 것이라면, 지우지 않는 한 영영 회복되지 않는다.
    assert!(!expired.exists(), "이관 실패가 보존 삭제를 막았다");
    assert!(status(&s).contains(r#""ok":false"#));
}

/// 한 날이 실패해도 다른 카메라의 이관은 계속된다.
#[test]
fn one_bad_day_does_not_block_other_cameras() {
    let (s, day, names) = with_finished_day();
    put(s.archived("cam1", &names[2]).join("blocker"), b"x");
    put(s.live("cam2", &seg(&day, "100000")), &steady(0, 20));
    put(s.live("cam2", &seg(&days_ago(0), "000001")), &steady(600 * HZ, 20));
    assert!(!flush(&s).status.success());
    assert!(s.archived("cam2", &seg(&day, "100000")).is_file());
    assert!(!s.live("cam2", &seg(&day, "100000")).exists());
}

/// 지난번에 복사를 마치고 삭제 도중에 죽었다.
#[test]
fn finishes_an_interrupted_delete() {
    let (s, _, names) = with_finished_day();
    let first = fs::read(s.live("cam1", &names[0])).unwrap();
    for n in &names {
        put(s.archived("cam1", n), &fs::read(s.live("cam1", n)).unwrap());
    }
    fs::remove_file(s.live("cam1", &names[0])).unwrap();
    assert!(flush(&s).status.success());
    assert!(names.iter().all(|n| !s.live("cam1", n).exists()));
    assert_eq!(fs::read(s.archived("cam1", &names[0])).unwrap(), first, "옮겨 둔 조각이 상했다");
}

#[test]
fn unusable_archive_leaves_local_untouched() {
    let (s, _, names) = with_finished_day();
    fs::remove_dir(s.archive()).unwrap();
    fs::write(s.archive(), b"not a directory").unwrap();
    assert!(!flush(&s).status.success());
    assert!(names.iter().all(|n| s.live("cam1", n).is_file()));
}

// ── 순환삭제 ──

/// 경계일은 남기고 그 전날부터 지운다. 하루만 어긋나도 유일본이 사라진다.
#[test]
fn retention_deletes_only_past_the_cutoff() {
    let s = Site::new();
    fs::create_dir_all(s.record().join("cam1")).unwrap();
    let old = |n| s.archived("cam1", &seg(&days_ago(n), "120000"));
    for n in [0, 1, 59, 60, 61, 400] {
        put(old(n), b"x");
    }
    // NAS가 날짜 폴더 안에 만드는 파일. 삭제를 막아서는 안 된다.
    put(old(61).with_file_name(".cache"), b"nas");
    // 날짜가 아닌 이름은 우리 것이 아니다.
    put(s.archive().join("cam1/20200101-backup/keep.ts"), b"x");
    put(s.archive().join("cam1/keep.txt"), b"x");

    assert!(flush(&s).status.success());
    for n in [0, 1, 59, 60] {
        assert!(old(n).is_file(), "{n}일 전 녹화를 지웠다");
    }
    for n in [61, 400] {
        assert!(!old(n).parent().unwrap().exists(), "{n}일 전 녹화가 남았다");
    }
    assert!(s.archive().join("cam1/20200101-backup/keep.ts").is_file());
    assert!(s.archive().join("cam1/keep.txt").is_file());
}

#[test]
fn retention_zero_means_keep_forever() {
    let s = Site::new();
    let ancient = s.archived("cam1", &seg("20010101", "120000"));
    put(ancient.clone(), b"x");
    assert!(s.run(&["flush"], &[("CCTV_RETENTION_DAYS", "0")]).status.success());
    assert!(ancient.is_file());
}

/// 잘못 적은 보존일로 삭제가 돌아서는 안 된다.
#[test]
fn dangerous_retention_values_are_refused() {
    for bad in ["1", "-1", "sixty", "6O"] {
        let s = Site::new();
        let old = s.archived("cam1", &seg(&days_ago(5), "120000"));
        put(old.clone(), b"x");
        assert!(!s.run(&["flush"], &[("CCTV_RETENTION_DAYS", bad)]).status.success(), "{bad}");
        assert!(old.is_file(), "{bad}: 지워졌다");
    }
}

// ── 되돌아오면 안 되는 결함 ──

/// 정전 뒤 남는 빈 조각 하나 때문에 그날 이관과 **모든** 보존 삭제가 영원히 멈춘다.
/// NAS가 차고, 이어서 로컬 디스크가 차면 녹화가 멈춘다.
#[test]
fn unreadable_segment_does_not_block_the_day_or_retention() {
    let (s, day, names) = with_finished_day();
    let empty = seg(&day, "103000");
    put(s.live("cam1", &empty), b"");
    put(s.live("cam1", &seg(&days_ago(0), "001001")), &steady(2400 * HZ, 20));
    let expired = s.archived("cam1", &seg(&days_ago(400), "120000"));
    put(expired.clone(), b"old");
    flush(&s);
    assert!(names.iter().all(|n| s.archived("cam1", n).is_file() && !s.live("cam1", n).exists()));
    assert!(!expired.exists(), "보존 삭제가 막혔다");
    assert!(
        s.live("cam1", &empty).is_file() || s.archived("cam1", &empty).is_file(),
        "읽지 못한 조각을 흔적 없이 버렸다"
    );
}

/// 시계가 미래로 튀면 멀쩡한 녹화가 전부 "보존기간이 지난 것"이 된다.
#[test]
fn refuses_to_delete_many_days_at_once() {
    let s = Site::new();
    let days: Vec<_> = (100..108).map(|n| s.archived("cam1", &seg(&days_ago(n), "120000"))).collect();
    days.iter().for_each(|p| put(p.clone(), b"x"));
    let one = s.archived("cam2", &seg(&days_ago(100), "120000"));
    put(one.clone(), b"x");

    assert!(!flush(&s).status.success(), "거절했으면 실패로 끝나야 알림이 간다");
    assert!(days.iter().chain([&one]).all(|p| p.is_file()), "일부를 지웠다");
    assert!(status(&s).contains("8일치"), "{}", status(&s));

    fs::remove_dir_all(days[0].parent().unwrap()).unwrap();
    assert!(flush(&s).status.success(), "7일까지는 평소처럼 지운다");
    assert!(days.iter().chain([&one]).all(|p| !p.exists()));
}

#[test]
fn bulk_delete_works_when_asked() {
    let s = Site::new();
    let days: Vec<_> = (100..120).map(|n| s.archived("cam1", &seg(&days_ago(n), "120000"))).collect();
    days.iter().for_each(|p| put(p.clone(), b"x"));
    assert!(flush_with(&s, &["--allow-bulk-delete"], &[]).status.success());
    assert!(days.iter().all(|p| !p.exists()));
}

/// NAS가 붙지 않은 빈 폴더에 "이관"하면 로컬 디스크로 옮기고 원본을 지우게 된다.
#[test]
fn missing_marker_stops_everything() {
    let (s, _, names) = with_finished_day();
    let env = [("CCTV_ARCHIVE_MARKER", ".cctv-archive")];
    let expired = s.archived("cam1", &seg(&days_ago(100), "120000"));
    put(expired.clone(), b"x");
    assert!(!flush_with(&s, &[], &env).status.success());
    assert!(names.iter().all(|n| s.live("cam1", n).is_file() && !s.archived("cam1", n).exists()));
    assert!(expired.is_file());
    assert!(status(&s).contains("표시 파일이 없다"), "{}", status(&s));

    put(s.archive().join(".cctv-archive"), b"");
    assert!(flush_with(&s, &[], &env).status.success());
    assert!(names.iter().all(|n| s.archived("cam1", n).is_file()));
}

/// 실패해도 마지막으로 성공한 때는 기억한다. 알림이 이 값을 본다.
#[test]
fn failure_keeps_the_last_success_time() {
    let (s, _, names) = with_finished_day();
    let last = |s: &Site| status(s).split_once(r#""last_success":"#).unwrap().1.split(',').next().unwrap().to_string();
    put(s.archived("cam1", &names[2]).join("blocker"), b"x");
    assert!(!flush(&s).status.success());
    assert_eq!(last(&s), "null");
    fs::remove_dir_all(s.archived("cam1", &names[2])).unwrap();
    assert!(flush(&s).status.success());
    let success = last(&s);
    assert!(success.parse::<u64>().is_ok(), "{success}");
    fs::remove_dir_all(s.archive()).unwrap();
    fs::write(s.archive(), b"not a directory").unwrap();
    assert!(!flush(&s).status.success());
    assert_eq!(last(&s), success);
}

/// 오타가 진짜 이관으로 돌면 안 된다.
#[test]
fn unknown_arguments_are_refused() {
    let (s, _, _) = with_finished_day();
    let before = s.snapshot();
    for args in [&["flush", "--dryrun"][..], &["flush", "--dry-run", "x"], &["flsh"], &["auth"], &["index", "--all"]] {
        assert!(!s.run(args, &[]).status.success(), "{args:?}");
    }
    assert_eq!(s.snapshot(), before);
}

/// 달력에 없는 날짜 폴더는 우리 것이 아니다.
#[test]
fn retention_ignores_impossible_dates() {
    let s = Site::new();
    for d in ["00000000", "20201301", "20200100"] {
        put(s.archive().join("cam1").join(d).join("keep.ts"), b"x");
    }
    assert!(flush(&s).status.success());
    for d in ["00000000", "20201301", "20200100"] {
        assert!(s.archive().join("cam1").join(d).join("keep.ts").is_file(), "{d}");
    }
}

/// 시계가 뒤로 가면 이미 옮긴 이름이 다시 쓰인다. 어느 쪽도 버리면 안 된다.
#[test]
fn same_name_different_recording_keeps_both() {
    let (s, day, names) = with_finished_day();
    let earlier = steady(9000 * HZ, 60);
    put(s.archived("cam1", &names[0]), &earlier);
    let later = fs::read(s.live("cam1", &names[0])).unwrap();
    assert!(flush(&s).status.success());
    assert_eq!(fs::read(s.archived("cam1", &names[0])).unwrap(), later);
    let kept = fs::read_dir(s.archive().join("cam1").join(&day)).unwrap().map(|e| e.unwrap().path());
    let kept: Vec<_> = kept.filter(|p| p.to_string_lossy().contains(".conflict-")).collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(fs::read(&kept[0]).unwrap(), earlier, "먼저 옮긴 녹화가 사라졌다");
}

/// 시계가 미래로 튀었다 돌아오면 미래 이름의 조각이 남는다. 그래도 쓰고 있는 조각은 건드리지 않는다.
#[test]
fn future_named_leftover_does_not_expose_the_open_segment() {
    let s = Site::new();
    put(s.live("cam1", "seg_20990101_000001.ts"), &steady(0, 20));
    std::thread::sleep(std::time::Duration::from_millis(50));
    let open = s.live("cam1", &seg(&days_ago(1), "235001"));
    put(open.clone(), &steady(600 * HZ, 20));
    assert!(flush(&s).status.success());
    assert!(open.is_file(), "쓰고 있는 조각을 옮겼다");
}
