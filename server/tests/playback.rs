//! 조회 서버의 바깥 동작을 고정한다: 재생목록, 타임라인, 카메라 목록, 바이트 구간, 접근 제한.

mod common;
use common::*;
use std::fs;
use std::time::{Duration, SystemTime};

const DAY: &str = "20260710";

fn seg(date: &str, time: &str) -> String {
    format!("seg_{date}_{time}.ts")
}

/// 실제로 겪는 상황을 하루에 모았다.
fn site() -> Site {
    let s = Site::new();
    let t = |secs: u64| 1_000 * HZ + secs * HZ;

    // cam1: 오늘. 정상 → 카메라 멈춤 → ffmpeg 재시작 → 망가진 조각 둘 → 녹화 중
    put(s.live("cam1", &seg(DAY, "120000")), &steady(t(0), 20));
    put(s.live("cam1", &seg(DAY, "120020")), &segment(t(20), &[0.0, 2.0, 4.0, 13.5, 15.5, 17.5]));
    put(s.live("cam1", &seg(DAY, "120040")), &steady(t(40), 20));
    put(s.live("cam1", &seg(DAY, "120110")), &steady(5 * HZ, 20)); // PCR이 0 근처로 리셋
    put(s.live("cam1", &seg(DAY, "120130")), b""); // 정전 직후의 빈 파일
    put(s.live("cam1", &seg(DAY, "120140")), &[0x00; 4096]); // 손상
    let mut growing = steady(35 * HZ, 14);
    growing.extend([0x47; 100]); // 아직 다 안 써진 패킷
    put(s.live("cam1", &seg(DAY, "120200")), &growing);
    put(s.live("cam1", "index.m3u8"), b"not ours");
    put(s.live("cam1", "seg_20260710_120000.ts.part"), b"not ours");

    // cam2: 이관된 날. PCR이 조각 안에서 한 바퀴 돌고, 마지막 조각은 자정을 넘는다
    let near_wrap = PCR_WRAP - 25 * HZ;
    put(s.archived("cam2", &seg("20260708", "235920")), &steady(near_wrap, 20));
    put(s.archived("cam2", &seg("20260708", "235940")), &steady(near_wrap + 20 * HZ, 22));
    put(s.live("cam2", &seg(DAY, "090000")), &steady(t(0), 10));

    // 조각이 없는 카메라와, 카메라 이름이 아닌 디렉터리
    fs::create_dir_all(s.record().join("cam3")).unwrap();
    put(s.live("NOT-A-CAM", &seg(DAY, "090000")), &steady(t(0), 10));
    s
}

// ── 기준 출력 ──

#[test]
fn outputs_match_golden() {
    let s = site();
    let server = Server::archive(&s);
    for (path, name) in [
        ("/cameras.json", "cameras.json"),
        ("/cam1/20260710/index.m3u8", "cam1-live.m3u8"),
        ("/cam1/20260710/timeline.json", "cam1-live.timeline.json"),
        ("/cam2/20260708/index.m3u8", "cam2-archived.m3u8"),
        ("/cam2/20260708/timeline.json", "cam2-archived.timeline.json"),
    ] {
        let r = server.get(path);
        assert_eq!(r.status, 200, "{path}");
        assert_eq!(r.header("cache-control"), Some("private, no-store"), "{path}");
        golden(name, &r.text());
        // 두 번째 요청은 사이드카에서 읽는다. 결과가 같아야 한다.
        assert_eq!(server.get(path).text(), r.text(), "{path}: 사이드카를 거치자 달라졌다");
    }
    let idx = s.record().join("cam1/.idx/seg_20260710_120020.ts.idx");
    golden("cam1-120020.idx", &fs::read_to_string(idx).unwrap());
}

/// NAS에 이미 쌓인 사이드카를 계속 읽을 수 있어야 한다. 조각을 다시 훑지 않고 그 값을 쓴다.
#[test]
fn reads_existing_sidecar_format() {
    let s = site();
    let name = seg("20260708", "235920");
    let size = fs::metadata(s.archived("cam2", &name)).unwrap().len();
    let idx = s.archive().join(format!("cam2/20260708/.idx/{name}.idx"));
    put(idx, format!("#idx1 bytes={size}\n0 270000000\n564 351000000\n").as_bytes());
    let body = Server::archive(&s).get("/cam2/20260708/index.m3u8").text();
    assert!(body.contains("#EXTINF:3.000000,\n#EXT-X-BYTERANGE:564@0\n"), "{body}");
}

/// 녹화 중인 조각은 이어 훑는다. 처음부터 훑은 것과 결과가 같아야 한다.
#[test]
fn growing_segment_resumes_to_the_same_index() {
    let s = Site::new();
    let name = seg(DAY, "120000");
    let whole = steady(7 * HZ, 40);
    // 패킷 한가운데서 끊는다. 실제 녹화 중 파일이 그렇다.
    put(s.live("cam1", &name), &whole[..whole.len() / 2 + 77]);
    let server = Server::archive(&s);
    let half = server.get("/cam1/20260710/index.m3u8").text();
    put(s.live("cam1", &name), &whole);
    let resumed = server.get("/cam1/20260710/index.m3u8").text();
    assert_ne!(half, resumed, "자란 부분이 보이지 않는다");

    fs::remove_dir_all(s.record().join("cam1/.idx")).unwrap();
    assert_eq!(resumed, server.get("/cam1/20260710/index.m3u8").text());
}

/// 재생목록이 가리키는 모든 구간이 실제 파일 안에 있고, 빈틈 없이 이어지며, PAT에서 시작한다.
#[test]
fn every_fragment_is_playable_bytes() {
    let s = site();
    let server = Server::archive(&s);
    let body = server.get("/cam2/20260708/index.m3u8").text();
    let lines: Vec<&str> = body.lines().collect();
    let mut expected_start = std::collections::HashMap::new();
    let mut count = 0;
    for w in lines.windows(2) {
        let Some(range) = w[0].strip_prefix("#EXT-X-BYTERANGE:") else { continue };
        let (len, start) = range.split_once('@').unwrap();
        let (len, start): (u64, u64) = (len.parse().unwrap(), start.parse().unwrap());
        let next = expected_start.entry(w[1].to_string()).or_insert(0);
        assert_eq!(*next, start, "{}: 구간이 이어지지 않는다", w[1]);
        *next = start + len;
        let r = server.get_with(
            &format!("/cam2/20260708/{}", w[1]),
            &[("Range", &format!("bytes={start}-{}", start + len - 1))],
        );
        assert_eq!((r.status, r.body.len() as u64), (206, len));
        assert_eq!(&r.body[..3], [0x47, 0x40, 0x00], "PAT에서 시작하지 않는다");
        count += 1;
    }
    assert!(count >= 6, "프래그먼트가 {count}개뿐이다");
    for (name, end) in expected_start {
        assert_eq!(end, fs::metadata(s.archived("cam2", &name)).unwrap().len(), "꼬리가 빠졌다");
    }
}

// ── 바이트 구간 ──

#[test]
fn serves_segments_by_range() {
    let s = site();
    let server = Server::archive(&s);
    let name = seg(DAY, "120000");
    let file = fs::read(s.live("cam1", &name)).unwrap();
    let url = format!("/cam1/{DAY}/{name}");

    let r = server.get_with(&url, &[("Range", "bytes=188-563")]);
    assert_eq!(r.status, 206);
    assert_eq!(r.body, &file[188..564]);
    assert_eq!(r.header("content-range"), Some(&*format!("bytes 188-563/{}", file.len())));
    assert_eq!(r.header("content-type"), Some("video/mp2t"));

    let whole = server.get(&url);
    assert_eq!((whole.status, &whole.body), (200, &file));
    let past = server.get_with(&url, &[("Range", "bytes=99999999-")]);
    assert_eq!(past.status, 416);
}

/// 이관된 조각도 같은 주소로 나온다.
#[test]
fn serves_archived_segments() {
    let s = site();
    let name = seg("20260708", "235920");
    let r = Server::archive(&s).get(&format!("/cam2/20260708/{name}"));
    assert_eq!(r.status, 200);
    assert_eq!(r.body, fs::read(s.archived("cam2", &name)).unwrap());
}

// ── 접근 제한 ──

#[test]
fn rejects_paths_outside_the_library() {
    let s = site();
    put(s.root().join("secret.ts"), b"top secret");
    // 이름은 멀쩡한 조각이지만 녹화 폴더 밖에 있다. 카메라 칸으로 빠져나가면 닿는다.
    put(s.root().join("outside").join(seg(DAY, "120000")), b"top secret");
    let server = Server::archive(&s);
    for path in [
        "/../secret.ts",
        "/cam1/20260710/../../../secret.ts",
        "/cam1/20260710/..%2F..%2F..%2Fsecret.ts",
        "/cam1/20260710/%2e%2e%2fsecret.ts",
        "/..%2Fcam1/20260710/index.m3u8",
        "/cam1/..%2F20260710/index.m3u8",
        "/cam1/2026071x/index.m3u8",
        "/CAM1/20260710/index.m3u8",
        "/NOT-A-CAM/20260710/index.m3u8",
        "/..%2Foutside/20260710/seg_20260710_120000.ts",
        "/cam1%2F..%2F..%2Foutside/20260710/seg_20260710_120000.ts",
        "/cam1/20260710/.idx",
        "/cam1/20260710/seg_20260710_120000.ts.part",
        "/cam1/20260710/seg_20260710_120000.ts.idx",
        "/.flush-status.json",
    ] {
        let r = server.get(path);
        assert!(matches!(r.status, 400 | 404), "{path} → {}", r.status);
        assert!(!r.body.windows(10).any(|w| w == b"top secret"), "{path} 로 샜다");
    }
}

#[test]
fn unknown_day_or_segment_is_404() {
    let s = site();
    let server = Server::archive(&s);
    for path in [
        "/cam1/20250101/index.m3u8",
        "/cam1/20250101/timeline.json",
        "/cam9/20260710/index.m3u8",
        "/cam1/20260710/seg_20260710_235959.ts",
    ] {
        assert_eq!(server.get(path).status, 404, "{path}");
    }
}

/// 조회 서버는 읽기만 한다. 쓰는 메서드는 어디에도 없다.
#[test]
fn write_methods_are_refused() {
    let s = site();
    let server = Server::archive(&s);
    let url = format!("/cam1/{DAY}/{}", seg(DAY, "120000"));
    for method in ["POST", "PUT", "DELETE", "PATCH"] {
        for path in ["/", "/cameras.json", &url] {
            assert_eq!(server.send(method, path, &[], b"").unwrap().status, 405, "{method} {path}");
        }
    }
    assert!(s.live("cam1", &seg(DAY, "120000")).is_file());
}

// ── 되돌아오면 안 되는 결함 ──

#[test]
fn date_part_of_segment_url_is_validated() {
    let s = site();
    let name = seg("20200101", "000000");
    put(s.root().join("outside").join(&name), b"outside the archive");
    let r = Server::archive(&s).get(&format!("/cam2/..%2F..%2Foutside/{name}"));
    assert_eq!(r.status, 400);
}

#[test]
fn day_split_between_local_and_archive_is_merged() {
    let s = Site::new();
    put(s.archived("cam1", &seg(DAY, "120000")), &steady(0, 20));
    put(s.archived("cam1", &seg(DAY, "120020")), &steady(20 * HZ, 20));
    put(s.live("cam1", &seg(DAY, "120020")), &steady(20 * HZ, 20));
    put(s.live("cam1", &seg("20260711", "120000")), &steady(40 * HZ, 20));
    let body = Server::archive(&s).get("/cam1/20260710/index.m3u8").text();
    assert!(body.contains(&seg(DAY, "120000")), "이미 옮긴 조각이 사라졌다");
}

#[test]
fn concurrent_requests_never_drop_a_segment() {
    let s = Site::new();
    let names: Vec<String> = (0..6).map(|i| seg(DAY, &format!("12{i:02}00"))).collect();
    for (i, n) in names.iter().enumerate() {
        put(s.live("cam1", n), &steady(i as u64 * 60 * HZ, 60));
    }
    let server = Server::archive(&s);
    for round in 0..20 {
        fs::remove_dir_all(s.record().join("cam1/.idx")).ok();
        std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..6)
                .map(|_| scope.spawn(|| server.get("/cam1/20260710/index.m3u8").text()))
                .collect();
            for j in jobs {
                let body = j.join().unwrap();
                for n in &names {
                    assert!(body.contains(&format!("\n{n}\n")), "{round}회차: {n} 이 빠졌다");
                }
            }
        });
    }
}

/// 인덱스는 다시 만들 수 있는 사본이다. 저장하지 못해도 재생은 돼야 한다.
#[test]
fn plays_even_if_the_index_cannot_be_saved() {
    let s = Site::new();
    let name = seg(DAY, "120000");
    put(s.live("cam1", &name), &steady(0, 20));
    put(s.live("cam1", ".idx"), b"a file where the directory should be");
    let body = Server::archive(&s).get("/cam1/20260710/index.m3u8").text();
    assert!(body.contains(&format!("\n{name}\n")), "{body}");
}

// ── 상태 ──

#[test]
fn health_reports_a_stalled_camera_and_failed_flush() {
    let s = Site::new();
    let name = seg(&days_ago(0), "000001");
    put(s.live("cam1", &name), &steady(0, 20));
    put(s.live("cam2", &name), &steady(0, 20));
    put(s.record().join("NOT-A-CAM/old.txt"), b"x");
    let server = Server::archive(&s);
    let ok = server.get("/health");
    assert_eq!((ok.status, ok.text().contains(r#""problems":[]"#)), (200, true), "{}", ok.text());

    let hour_ago = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options().write(true).open(s.live("cam2", &name)).unwrap().set_modified(hour_ago).unwrap();
    put(s.record().join(".flush-status.json"), br#"{"ok":false,"errors":["cam1/20260710: \"x\""]}"#);
    let bad = server.get("/health");
    assert_eq!(bad.status, 503);
    let text = bad.text();
    assert!(text.contains("cam2: 녹화가 멈췄습니다. 마지막 기록이 60분 전"), "{text}");
    assert!(!text.contains("cam1: 녹화"), "{text}");
    assert!(text.contains(r#"이관에 실패했습니다: cam1/20260710: \"x\""#), "{text}");
}

/// 로그인 없이 열린 경로라 고장 나도 이유를 말하지 않는다.
#[test]
fn healthz_tells_only_whether_recordings_are_readable() {
    let s = Site::new();
    let server = Server::start(&s, &[]);
    let r = server.get("/healthz");
    assert_eq!((r.status, r.body.len()), (204, 0));
    fs::remove_dir_all(s.record()).unwrap();
    let r = server.get("/healthz");
    assert_eq!((r.status, r.body.len()), (503, 0));
}
