//! 바이너리에 박힌 화면과 그 자산.

use axum::http::header;
use axum::response::{Html, IntoResponse, Response};

/// 정적 에셋은 전부 바이너리에 박는다.
///
/// CDN에서 hls.js를 받아오면 **보는 기기에 인터넷이 있어야** 재생된다. 인터넷이 끊긴 상태에서
/// CCTV를 확인해야 하는 순간이 진짜로 필요한 순간이다. 버전 드리프트도 막는다
/// (`alexxit/go2rtc:1.9.9`를 박아둔 것과 같은 이유).
/// hls.js 1.6.15, sha256 413a83e2bb0c77ed0bf0be105d539d17ef45dfd984a0b13ecd3b14a901383938
pub const HLS_JS: &str = include_str!("../../assets/hls.min.js");

/// 디자인 토큰은 `design-token/`이 유일한 출처다. 복사본을 만들지 않는다.
const TOKENS_CSS: &str = include_str!("../../../design-token/tokens.css");
const COMPONENTS_CSS: &str = include_str!("../../../design-token/components.css");

pub async fn player_page() -> Html<&'static str> {
    Html(include_str!("../index.html"))
}

pub async fn hls_js() -> Response {
    asset("text/javascript; charset=utf-8", HLS_JS)
}

pub async fn tokens_css() -> Response {
    asset("text/css; charset=utf-8", TOKENS_CSS)
}

pub async fn components_css() -> Response {
    asset("text/css; charset=utf-8", COMPONENTS_CSS)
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
