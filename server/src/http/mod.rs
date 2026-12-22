//! 조회 서버. 읽기만 한다.

mod assets;
mod day;
mod range;
mod segment;

use std::io;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

pub use assets::HLS_JS;

use crate::config::Config;

const JSON: &str = "application/json; charset=utf-8";

struct AppState {
    config: Config,
}

pub fn router(config: Config) -> Router {
    Router::new()
        .route("/", get(assets::player_page))
        .route("/cameras.json", get(cameras))
        .route("/health", get(health))
        .route("/hls.min.js", get(assets::hls_js))
        .route("/tokens.css", get(assets::tokens_css))
        .route("/components.css", get(assets::components_css))
        .route("/{cam}/{date}/index.m3u8", get(day::playlist))
        .route("/{cam}/{date}/timeline.json", get(day::timeline))
        .route("/{cam}/{date}/{segment}", get(segment::segment))
        .with_state(Arc::new(AppState { config }))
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
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-cache")], body).into_response()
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

/// GET /health — 마지막 이관 결과. 이관자가 남긴 파일을 그대로 읽어 준다.
async fn health(State(state): State<Arc<AppState>>) -> Response {
    let path = state.config.library.flush_status_path();
    match tokio::fs::read_to_string(&path).await {
        Ok(body) => ([(header::CONTENT_TYPE, JSON)], body).into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, JSON)],
            r#"{"ok":false,"error":"이관자가 아직 한 번도 돌지 않았다"}"#,
        )
            .into_response(),
    }
}
