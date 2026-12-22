//! 조회 서버. 읽기만 한다.

mod access;
mod assets;
mod day;
mod range;
mod segment;

use std::io;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use axum::Router;

use crate::auth::{self, Auth};
use crate::config::Config;
use crate::jobs::{flush, watch};

const JSON: &str = "application/json; charset=utf-8";

struct AppState {
    config: Arc<Config>,
    /// 서버가 뜬 시각(epoch 초).
    started: u64,
}

pub fn router(config: Arc<Config>, auth: Arc<Auth>, started: u64) -> Router {
    Router::new()
        .route("/", get(assets::player_page))
        .route("/cameras.json", get(cameras))
        .route("/health", get(health))
        .route("/healthz", get(healthz))
        .route("/hls.min.js", get(assets::hls_js))
        .route("/tokens.css", get(assets::tokens_css))
        .route("/components.css", get(assets::components_css))
        .route("/{cam}/{date}/index.m3u8", get(day::playlist))
        .route("/{cam}/{date}/timeline.json", get(day::timeline))
        .route("/{cam}/{date}/{segment}", get(segment::segment))
        .with_state(Arc::new(AppState { config, started }))
        .merge(auth::routes(auth.clone()))
        // 아래 두 겹은 위의 모든 경로와 "없는 주소"까지 감싼다. 경로를 추가할 때는 이 위에 둔다.
        .layer(from_fn_with_state(auth.clone(), auth::require_login))
        .layer(from_fn_with_state(auth, access::finish))
}

/// 파일 IO는 전용 스레드로 보낸다. 인덱스가 없는 날은 조각을 통째로 훑는데(카메라당 35초),
/// 그동안 tokio 워커를 붙잡고 있으면 서버 전체가 멈춘다.
async fn blocking<T, F>(state: &Arc<AppState>, work: F) -> Result<io::Result<T>, Response>
where
    T: Send + 'static,
    F: FnOnce(&Config) -> io::Result<T> + Send + 'static,
{
    let state = state.clone();
    tokio::task::spawn_blocking(move || work(&state.config))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response())
}

/// 오늘치는 10분마다 자란다. 캐시되면 새 조각이 안 보인다.
fn uncached(mime: &'static str, body: String) -> Response {
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, no-store")], body).into_response()
}

/// GET /cameras.json
async fn cameras(State(state): State<Arc<AppState>>) -> Response {
    let list = match blocking(&state, |cfg| cfg.library.cameras()).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(response) => return response,
    };
    let body = list
        .iter()
        .map(|(cam, days)| {
            let ds = days.iter().map(|d| format!("\"{d}\"")).collect::<Vec<_>>().join(",");
            format!(r#"{{"name":"{cam}","dates":[{ds}]}}"#)
        })
        .collect::<Vec<_>>()
        .join(",");
    uncached(JSON, format!("[{body}]"))
}

/// GET /health — 지금 잘못된 것과 마지막 이관 기록. 문제가 있으면 503.
async fn health(State(state): State<Arc<AppState>>) -> Response {
    let started = state.started;
    let checked = blocking(&state, move |cfg| {
        Ok((watch::problems(cfg, started), flush::Status::read(&cfg.library).raw))
    })
    .await;
    let (problems, flush) = match checked {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(response) => return response,
    };
    let ok = problems.is_empty();
    let body = serde_json::json!({
        "ok": ok,
        "problems": problems.into_values().collect::<Vec<_>>(),
        "flush": flush,
    });
    let status = if ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (status, uncached(JSON, body.to_string())).into_response()
}

/// GET /healthz — 컨테이너 헬스체크. 로그인 없이 열려 있으므로 **상태 코드 말고는 아무것도 말하지 않는다.**
///
/// 로그인이 필요한 경로로 헬스체크를 하면 서버가 녹화를 못 읽어도 로그인 화면으로 가는 303을 받고
/// 정상으로 안다.
async fn healthz(State(state): State<Arc<AppState>>) -> StatusCode {
    let readable = blocking(&state, |cfg| std::fs::read_dir(&cfg.library.record_root).map(drop)).await;
    if matches!(readable, Ok(Ok(()))) { StatusCode::NO_CONTENT } else { StatusCode::SERVICE_UNAVAILABLE }
}
