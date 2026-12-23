//! 바이너리에 박힌 화면. `web/`을 빌드한 결과다.
//!
//! CDN에서 받아오면 **보는 기기에 인터넷이 있어야** 재생된다. 인터넷이 끊긴 상태에서
//! CCTV를 확인해야 하는 순간이 진짜로 필요한 순간이다.

use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, MethodRouter};

const HTML: &str = "text/html; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";

macro_rules! built {
    ($file:literal) => {
        include_str!(concat!("../../../web/dist/", $file))
    };
}

/// 로그인 없이 열리는 것은 여기가 아니라 `auth::OPEN`이 정한다.
const FILES: [(&str, &str, &str); 6] = [
    ("/", HTML, built!("index.html")),
    ("/viewer.js", JS, built!("viewer.js")),
    ("/viewer.css", CSS, built!("viewer.css")),
    ("/hls.worker.js", JS, built!("hls.worker.js")),
    ("/login.css", CSS, built!("login.css")),
    ("/theme.js", JS, built!("theme.js")),
];

/// 브라우저가 매번 "바뀌었나"를 묻게 한다. 새 버전을 올리면 새로고침 한 번에 전부 바뀐다.
/// 시간으로 캐시하면 새 화면과 옛 스크립트가 섞이는 때가 생긴다.
const ETAG: &str = concat!("\"", env!("SOURCE_ID"), "\"");

pub fn routes() -> impl Iterator<Item = (&'static str, MethodRouter<std::sync::Arc<super::AppState>>)> {
    FILES.into_iter().map(|(path, mime, body)| (path, get(move |headers: HeaderMap| async move { file(&headers, mime, body) })))
}

fn file(headers: &HeaderMap, mime: &'static str, body: &'static str) -> Response {
    let cache = [(header::ETAG, ETAG), (header::CACHE_CONTROL, "private, no-cache")];
    // 앞단(CDN)이 압축하면서 약한 태그(W/)로 바꿔 돌려준다.
    let known = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    if known.is_some_and(|v| v.split(',').any(|t| t.trim().trim_start_matches("W/") == ETAG)) {
        return (StatusCode::NOT_MODIFIED, cache).into_response();
    }
    (cache, [(header::CONTENT_TYPE, mime)], body).into_response()
}
