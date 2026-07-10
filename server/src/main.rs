//! 녹화 조각을 HLS로 서빙한다.
//!
//! `.ts` 경로는 **파일명 파서를 통과한 이름만** 받는다. 경로 조작(`../`)이
//! 문자열 검사가 아니라 문법 자체로 불가능해진다.

mod auth;
mod config;
mod flush;
mod index;
mod name;
mod playlist;
mod ts;

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path as AxPath, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use tokio_util::io::ReaderStream;

use crate::config::Config;
use crate::name::parse_segment_name;
use crate::playlist::{build_playlist, build_timeline, collect_day};

const M3U8_MIME: &str = "application/vnd.apple.mpegurl";
const TS_MIME: &str = "video/mp2t";

/// 정적 에셋은 전부 바이너리에 박는다.
///
/// CDN에서 hls.js를 받아오면 **보는 기기에 인터넷이 있어야** 재생된다. 인터넷이 끊긴 상태에서
/// CCTV를 확인해야 하는 순간이 진짜로 필요한 순간이다. 버전 드리프트도 막는다
/// (`alexxit/go2rtc:1.9.9`를 박아둔 것과 같은 이유).
/// hls.js 1.6.15, sha256 413a83e2bb0c77ed0bf0be105d539d17ef45dfd984a0b13ecd3b14a901383938
const HLS_JS: &str = include_str!("../assets/hls.min.js");

/// 디자인 토큰은 `design-token/`이 유일한 출처다. 복사본을 만들지 않는다.
const TOKENS_CSS: &str = include_str!("../../design-token/tokens.css");
const COMPONENTS_CSS: &str = include_str!("../../design-token/components.css");

struct AppState {
    config: Config,
}

/// `cam1`, `cam2` 같은 이름만. 디렉터리 이름이 경로 조작에 쓰이지 않도록 문자를 제한한다.
fn valid_cam(cam: &str) -> bool {
    !cam.is_empty()
        && cam.len() <= 16
        && cam.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn valid_date(date: &str) -> bool {
    date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit())
}

/// GET /{cam}/{date}/index.m3u8
async fn day_playlist(
    State(state): State<Arc<AppState>>,
    AxPath((cam, date)): AxPath<(String, String)>,
) -> Response {
    if !valid_cam(&cam) || !valid_date(&date) {
        return (StatusCode::BAD_REQUEST, "잘못된 카메라 또는 날짜").into_response();
    }
    // 인덱스가 없는 날은 조각을 통째로 훑는다(카메라당 35초). 그동안 tokio 워커를
    // 붙잡고 있으면 서버 전체가 멈춘다. 파일 IO는 전용 스레드로 보낸다.
    let built = tokio::task::spawn_blocking({
        let (state, cam, date) = (state.clone(), cam.clone(), date.clone());
        move || {
            let Some((dir, live)) = day_dir(&state.config, &cam, &date) else {
                return Ok::<_, std::io::Error>((None, Vec::new()));
            };
            let (entries, skipped) = collect_day(&dir, &date, live)?;
            let body = (!entries.is_empty())
                .then(|| build_playlist(&state.config, &dir, &entries, &skipped));
            Ok::<_, std::io::Error>((body, skipped))
        }
    })
    .await;

    let (body, skipped) = match built {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return (StatusCode::NOT_FOUND, format!("{cam}: {e}")).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    for s in &skipped {
        eprintln!("[skip] {cam}/{s}");
    }
    let Some(body) = body else {
        return (StatusCode::NOT_FOUND, format!("{cam} {date}: 조각 없음")).into_response();
    };
    (
        [
            (header::CONTENT_TYPE, M3U8_MIME),
            // 오늘치는 10분마다 자란다. 캐시되면 새 조각이 안 보인다.
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

/// 하루치 조각이 어디 있나. **로컬이 이긴다** — 이관 도중이라 아카이브가 아직
/// 불완전할 수 있고, 로컬은 검증이 끝나야 지워지기 때문이다.
///
/// 반환값의 `bool`은 "ffmpeg가 이 디렉터리에 지금 쓰고 있다"는 뜻이다.
fn day_dir(cfg: &Config, cam: &str, date: &str) -> Option<(PathBuf, bool)> {
    let live = cfg.record_root.join(cam);
    if dir_has_date(&live, date) {
        return Some((live, true));
    }
    let archived = cfg.archive_root.join(cam).join(date);
    archived.is_dir().then_some((archived, false))
}

fn dir_has_date(dir: &std::path::Path, date: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    entries.filter_map(|e| e.ok()).any(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        parse_segment_name(&n).is_some() && &n[4..12] == date
    })
}

/// 조각 파일 하나의 실제 위치. 라우트에 날짜가 있어서 아카이브를 바로 짚을 수 있다.
fn segment_path(cfg: &Config, cam: &str, date: &str, seg: &str) -> Option<PathBuf> {
    let live = cfg.record_root.join(cam).join(seg);
    if live.is_file() {
        return Some(live);
    }
    let archived = cfg.archive_root.join(cam).join(date).join(seg);
    archived.is_file().then_some(archived)
}

fn dates_in_flat_dir(dir: &std::path::Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| parse_segment_name(n).is_some())
        .map(|n| n[4..12].to_string())
        .collect()
}

/// 카메라와 날짜를 훑는다. 하드코딩하지 않는다 —
/// 카메라를 추가하려면 `record/`에 디렉터리를 하나 더 만들면 된다.
/// 날짜는 로컬과 아카이브를 합친다.
fn scan_cameras(cfg: &Config) -> std::io::Result<Vec<(String, Vec<String>)>> {
    let mut cameras = Vec::new();
    for dirent in std::fs::read_dir(&cfg.record_root)? {
        let dirent = dirent?;
        if !dirent.file_type()?.is_dir() {
            continue;
        }
        let cam = dirent.file_name().to_string_lossy().into_owned();
        if !valid_cam(&cam) {
            continue;
        }
        let mut dates = dates_in_flat_dir(&dirent.path());

        // 아카이브는 날짜 폴더다. 폴더 이름이 곧 날짜.
        if let Ok(archived) = std::fs::read_dir(cfg.archive_root.join(&cam)) {
            dates.extend(
                archived
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|d| valid_date(d)),
            );
        }
        dates.sort_unstable();
        dates.dedup();
        if !dates.is_empty() {
            cameras.push((cam, dates));
        }
    }
    cameras.sort();
    Ok(cameras)
}

/// GET /cameras.json
async fn cameras(State(state): State<Arc<AppState>>) -> Response {
    let scanned = tokio::task::spawn_blocking({
        let state = state.clone();
        move || scan_cameras(&state.config)
    })
    .await;

    let list = match scanned {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let body = list
        .iter()
        .map(|(cam, dates)| {
            let ds = dates.iter().map(|d| format!("\"{d}\"")).collect::<Vec<_>>().join(",");
            format!(r#"{{"name":"{cam}","dates":[{ds}]}}"#)
        })
        .collect::<Vec<_>>()
        .join(",");
    (
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        format!("[{body}]"),
    )
        .into_response()
}

/// GET /{cam}/{date}/timeline.json — 타임라인에 그릴 공백 목록.
async fn day_timeline(
    State(state): State<Arc<AppState>>,
    AxPath((cam, date)): AxPath<(String, String)>,
) -> Response {
    if !valid_cam(&cam) || !valid_date(&date) {
        return (StatusCode::BAD_REQUEST, "잘못된 카메라 또는 날짜").into_response();
    }
    let built = tokio::task::spawn_blocking({
        let (state, cam, date) = (state.clone(), cam.clone(), date.clone());
        move || {
            let Some((dir, live)) = day_dir(&state.config, &cam, &date) else {
                return Ok::<_, std::io::Error>(None);
            };
            let (entries, _) = collect_day(&dir, &date, live)?;
            let json = (!entries.is_empty())
                .then(|| build_timeline(&state.config, &cam, &date, &entries));
            Ok::<_, std::io::Error>(json)
        }
    })
    .await;

    match built {
        Ok(Ok(Some(json))) => (
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            json,
        )
            .into_response(),
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, format!("{cam} {date}: 조각 없음")).into_response(),
        Ok(Err(e)) => (StatusCode::NOT_FOUND, format!("{cam}: {e}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Debug, PartialEq)]
enum RangeRequest {
    /// 헤더가 없거나, 우리가 다루지 못하는 형식이다. 전체를 준다.
    /// RFC 9110 §14.2: 이해할 수 없는 Range는 **거절이 아니라 무시**해야 한다.
    /// 416으로 받아치면 중간 프록시나 다른 플레이어가 재생 자체를 못 한다.
    Ignore,
    /// 문법은 맞는데 시작점이 파일 밖이다. 416.
    Unsatisfiable,
    Bytes(u64, u64),
}

/// `Range: bytes=시작-끝` (끝은 포함). 접미 구간 `bytes=-N`도 받는다.
fn parse_range(value: &str, size: u64) -> RangeRequest {
    use RangeRequest::*;
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return Ignore;
    };
    if spec.contains(',') {
        return Ignore; // 다중 구간은 multipart 응답이 필요하다. 안 쓴다.
    }
    let Some((from, to)) = spec.split_once('-') else {
        return Ignore;
    };
    let (from, to) = (from.trim(), to.trim());

    if from.is_empty() {
        // `bytes=-500` = 마지막 500바이트
        let Ok(n) = to.parse::<u64>() else { return Ignore };
        if n == 0 || size == 0 {
            return Unsatisfiable;
        }
        return Bytes(size.saturating_sub(n), size - 1);
    }
    let Ok(start) = from.parse::<u64>() else { return Ignore };
    let end = match to {
        "" => size.wrapping_sub(1),
        s => match s.parse::<u64>() {
            Ok(v) => v,
            Err(_) => return Ignore,
        },
    };
    if size == 0 || start >= size {
        return Unsatisfiable;
    }
    // RFC 9110 §14.1.2: 끝이 파일을 넘으면 파일 끝으로 자른다.
    let end = end.min(size - 1);
    if start > end {
        return Unsatisfiable;
    }
    Bytes(start, end)
}

/// GET /{cam}/{date}/{segment}
///
/// 플레이리스트의 URI는 조각 파일명 그대로(상대경로)라 이 경로로 들어온다.
/// `date`는 라우팅상 존재할 뿐, 파일 위치는 평평한 `record/{cam}/{name}`이다.
async fn segment(
    State(state): State<Arc<AppState>>,
    AxPath((cam, _date, seg)): AxPath<(String, String, String)>,
    headers: axum::http::HeaderMap,
) -> Response {
    // 이름이 `seg_YYYYMMDD_HHMMSS.ts` 문법을 만족하지 않으면 여기서 끝난다.
    if !valid_cam(&cam) || parse_segment_name(&seg).is_none() {
        return (StatusCode::BAD_REQUEST, "잘못된 조각 이름").into_response();
    }
    let Some(path) = segment_path(&state.config, &cam, &_date, &seg) else {
        return (StatusCode::NOT_FOUND, "조각 없음").into_response();
    };

    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => return (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    };
    let size = match file.metadata().await {
        Ok(m) => m.len(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };

    let requested = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map_or(RangeRequest::Ignore, |v| parse_range(v, size));

    let (start, end) = match requested {
        RangeRequest::Bytes(a, b) => (a, b),
        RangeRequest::Unsatisfiable => {
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{size}"))],
            )
                .into_response();
        }
        RangeRequest::Ignore => {
            // 조각 하나가 200MB다. 메모리에 올리지 않고 흘려보낸다.
            return (
                [
                    (header::CONTENT_TYPE, TS_MIME.to_string()),
                    (header::CONTENT_LENGTH, size.to_string()),
                    (header::ACCEPT_RANGES, "bytes".to_string()),
                ],
                Body::from_stream(ReaderStream::new(file)),
            )
                .into_response();
        }
    };

    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    let len = end - start + 1;
    (
        StatusCode::PARTIAL_CONTENT,
        [
            (header::CONTENT_TYPE, TS_MIME.to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
            (header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}")),
            (header::ACCEPT_RANGES, "bytes".to_string()),
        ],
        Body::from_stream(ReaderStream::new(file.take(len))),
    )
        .into_response()
}

/// GET /health — 마지막 이관 결과. 이관자가 남긴 파일을 그대로 읽어 준다.
async fn health(State(state): State<Arc<AppState>>) -> Response {
    let path = state.config.record_root.join(".flush-status.json");
    match tokio::fs::read_to_string(&path).await {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json; charset=utf-8")], body).into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            r#"{"ok":false,"error":"이관자가 아직 한 번도 돌지 않았다"}"#,
        )
            .into_response(),
    }
}

async fn player_page() -> Html<&'static str> {
    Html(include_str!("index.html"))
}

/// 에셋은 빌드에 박혀 있으므로 내용이 바뀌면 바이너리도 바뀐다.
/// 그래도 무인 운영이라 짧게만 캐시한다 — 새 빌드를 올린 뒤 강제 새로고침을 시키고 싶지 않다.
fn asset(mime: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod range_tests {
    use super::parse_range;
    use super::RangeRequest::*;

    #[test]
    fn parses_what_hls_js_sends() {
        assert_eq!(
            parse_range("bytes=2025700-4056663", 202_986_608),
            Bytes(2_025_700, 4_056_663)
        );
    }

    #[test]
    fn open_ended_range_runs_to_last_byte() {
        assert_eq!(parse_range("bytes=100-", 1000), Bytes(100, 999));
    }

    #[test]
    fn suffix_range_takes_last_n_bytes() {
        assert_eq!(parse_range("bytes=-500", 1000), Bytes(500, 999));
        assert_eq!(parse_range("bytes=-5000", 1000), Bytes(0, 999), "파일보다 길면 전체");
    }

    /// RFC 9110 §14.1.2 — 끝이 파일을 넘으면 자른다. 416이 아니다.
    #[test]
    fn clamps_end_past_eof() {
        assert_eq!(parse_range("bytes=0-1000", 1000), Bytes(0, 999));
        assert_eq!(parse_range("bytes=999-99999", 1000), Bytes(999, 999));
    }

    /// RFC 9110 §14.2 — 이해 못 하는 Range는 무시하고 전체를 준다.
    #[test]
    fn ignores_ranges_we_cannot_serve() {
        assert_eq!(parse_range("bytes=0-0,5-6", 1000), Ignore, "다중 구간");
        assert_eq!(parse_range("items=0-1", 1000), Ignore, "바이트 단위가 아님");
        assert_eq!(parse_range("bytes=abc-1", 1000), Ignore);
        assert_eq!(parse_range("bytes=1-abc", 1000), Ignore);
        assert_eq!(parse_range("nonsense", 1000), Ignore);
    }

    /// 시작점이 파일 밖일 때만 416.
    #[test]
    fn unsatisfiable_only_when_start_is_past_eof() {
        assert_eq!(parse_range("bytes=1000-1000", 1000), Unsatisfiable);
        assert_eq!(parse_range("bytes=500-499", 1000), Unsatisfiable, "역순");
        assert_eq!(parse_range("bytes=0-0", 0), Unsatisfiable, "빈 파일");
        assert_eq!(parse_range("bytes=-0", 1000), Unsatisfiable, "마지막 0바이트");
    }
}

/// `archive-server index record/cam1` — 조각들의 키프레임 인덱스를 만들거나 갱신한다.
fn run_indexer(dir: &std::path::Path) -> std::io::Result<()> {
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| parse_segment_name(n).is_some())
        .collect();
    names.sort();

    let started = std::time::Instant::now();
    let (mut built, mut frames) = (0usize, 0usize);
    for n in &names {
        match index::update(&dir.join(n)) {
            Ok(idx) => {
                built += 1;
                frames += idx.keyframes.len();
            }
            Err(e) => eprintln!("{n}: {e}"),
        }
    }
    eprintln!(
        "조각 {built}/{}개, 키프레임 {frames}개, {:.2}초",
        names.len(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

#[tokio::main]
async fn main() {
    // 빌드가 진짜 이 소스에서 나왔는지 확인하는 유일한 방법.
    // Dockerfile의 의존성 캐시 층이 만든 더미 `fn main() {}`은 조용히 exit 0 한다.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("archive-server {} (hls.js {})", env!("CARGO_PKG_VERSION"), HLS_JS.len());
        return;
    }

    let config = Config::from_env().unwrap_or_else(|e| die(e));

    // `archive-server hash-password` — 비밀번호를 stdin으로 읽어 argon2 해시를 찍는다.
    // 인자로 받으면 셸 히스토리와 `ps`에 남는다.
    let mut args = std::env::args().skip(1);
    let sub = args.next();
    if sub.as_deref() == Some("hash-password") {
        use std::io::Read;
        let mut pw = String::new();
        std::io::stdin().read_to_string(&mut pw).unwrap_or_else(|e| die(e));
        let pw = pw.trim_end_matches(['\n', '\r']);
        if pw.len() < 12 {
            die("비밀번호가 12자 미만이다");
        }
        println!("{}", auth::hash_password(pw).unwrap_or_else(|e| die(e)));
        return;
    }

    // `archive-server auth` — Caddy의 forward_auth가 부르는 인증 서비스
    if sub.as_deref() == Some("auth") {
        // 파일이 우선이다. 환경변수는 `docker inspect`와 /proc/<pid>/environ 으로 샌다.
        // compose는 `.env`와 `env_file`의 `$`를 변수로 해석해 argon2 해시를 뭉갠다 — 파일이면 그럴 일이 없다.
        let hash = match std::env::var("CCTV_AUTH_HASH_FILE") {
            Ok(path) => std::fs::read_to_string(&path)
                .unwrap_or_else(|e| die(format!("{path} 를 읽지 못했다: {e}")))
                .trim()
                .to_string(),
            Err(_) => std::env::var("CCTV_AUTH_HASH").unwrap_or_else(|_| {
                die("CCTV_AUTH_HASH_FILE 도 CCTV_AUTH_HASH 도 없다. `scripts/set-password.sh` 실행")
            }),
        };
        if !hash.starts_with("$argon2") {
            die("CCTV_AUTH_HASH가 argon2 해시가 아니다");
        }
        let hours: u64 = std::env::var("CCTV_SESSION_HOURS")
            .unwrap_or_else(|_| "168".into())
            .parse()
            .unwrap_or_else(|_| die("CCTV_SESSION_HOURS는 정수여야 한다"));
        let cfg = auth::AuthConfig {
            hash,
            bind: std::env::var("CCTV_AUTH_BIND").unwrap_or_else(|_| "0.0.0.0:8090".into()),
            session: std::time::Duration::from_secs(hours * 3600),
            cookie_secure: std::env::var("CCTV_COOKIE_SECURE").as_deref() == Ok("1"),
        };
        auth::serve(cfg).await.unwrap_or_else(|e| die(e));
        return;
    }
    if sub.as_deref() == Some("flush") {
        let dry = args.next().as_deref() == Some("--dry-run");
        eprintln!("설정: {}", config.describe());
        let started = std::time::Instant::now();
        let r = flush::flush_all(&config, dry).unwrap_or_else(|e| die(format!("이관 중단: {e}")));
        eprintln!(
            "{}이관 {}일치, 복사 {}파일 {:.1}GB, 로컬 삭제 {}파일, {:.1}초",
            if dry { "[dry-run] " } else { "" },
            r.flushed_days.len(), r.copied_files, r.copied_bytes as f64 / 1e9,
            r.deleted_files, started.elapsed().as_secs_f64()
        );
        if !r.flushed_days.is_empty() { eprintln!("  옮김: {}", r.flushed_days.join(", ")); }
        if !r.skipped_days.is_empty() { eprintln!("  건너뜀(진행 중/오늘): {}", r.skipped_days.join(", ")); }
        for e in &r.errors { eprintln!("  실패: {e}"); }

        // 순환삭제는 이관이 성공했을 때만. 실패한 채로 지우면 유일본이 사라진다.
        let retained = if r.errors.is_empty() {
            flush::retain(&config, dry).unwrap_or_else(|e| { eprintln!("  순환삭제 실패: {e}"); Vec::new() })
        } else {
            eprintln!("  이관 실패로 순환삭제를 건너뛴다");
            Vec::new()
        };
        if !retained.is_empty() { eprintln!("  보존기간 초과 삭제: {}", retained.join(", ")); }

        if !dry { flush::write_status(&config, &r, &retained); }
        if !r.errors.is_empty() { std::process::exit(1); }
        return;
    }

    // `archive-server index [디렉터리]` — 기본은 모든 카메라
    if sub.as_deref() == Some("index") {
        let dirs: Vec<PathBuf> = match args.next() {
            Some(d) => vec![PathBuf::from(d)],
            None => scan_cameras(&config)
                .unwrap_or_else(|e| die(e))
                .into_iter()
                .map(|(cam, _)| config.record_root.join(cam))
                .collect(),
        };
        for d in dirs {
            eprintln!("{}", d.display());
            run_indexer(&d).unwrap_or_else(|e| die(e));
        }
        return;
    }

    if !config.record_root.is_dir() {
        die(format!("녹화 디렉터리가 없다: {}", config.record_root.display()));
    }
    // 무인 운영이다. 어떤 설정으로 돌고 있는지 로그에 남는다.
    eprintln!("설정: {}", config.describe());
    match scan_cameras(&config) {
        Ok(v) if v.is_empty() => eprintln!("경고: 조각이 있는 카메라 디렉터리가 없다"),
        Ok(v) => for (cam, dates) in &v {
            eprintln!("  {cam}: {}일치 ({} ~ {})", dates.len(), dates[0], dates[dates.len() - 1]);
        },
        Err(e) => die(e),
    }

    let bind = config.bind.clone();
    let state = Arc::new(AppState { config });
    let app = Router::new()
        .route("/", get(player_page))
        .route("/cameras.json", get(cameras))
        .route("/health", get(health))
        .route("/hls.min.js", get(|| async { asset("text/javascript; charset=utf-8", HLS_JS) }))
        .route("/tokens.css", get(|| async { asset("text/css; charset=utf-8", TOKENS_CSS) }))
        .route(
            "/components.css",
            get(|| async { asset("text/css; charset=utf-8", COMPONENTS_CSS) }),
        )
        .route("/{cam}/{date}/index.m3u8", get(day_playlist))
        .route("/{cam}/{date}/timeline.json", get(day_timeline))
        .route("/{cam}/{date}/{segment}", get(segment))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .unwrap_or_else(|e| die(format!("{bind} 를 열지 못했다: {e}")));
    eprintln!("http://{bind}/ 에서 듣는 중");
    axum::serve(listener, app).await.unwrap();
}
