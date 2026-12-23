//! 모든 응답에 붙는 헤더와 접근 로그.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;

use crate::auth::Auth;

/// 여러 겹의 방어. XSS는 코드에서 이스케이프로 막지만 CSP가 두 번째 그물이다.
///
/// 스크립트와 스타일은 전부 파일이라 인라인은 하나도 허용하지 않는다.
/// hls.js가 영상을 `blob:` 주소로 넘기므로 media-src에는 `blob:`이 있어야 한다. 없으면 재생이 안 된다.
const SECURITY: [(HeaderName, &str); 4] = [
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "no-referrer"),
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; img-src 'self' data:; media-src 'self' blob:; object-src 'none'; \
         form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    ),
];

pub async fn finish(
    State(auth): State<Arc<Auth>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let ip = auth.client_ip(req.headers(), peer);
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let started = Instant::now();
    let mut response = next.run(req).await;

    let headers = response.headers_mut();
    for (name, value) in SECURITY {
        headers.insert(name, HeaderValue::from_static(value));
    }
    // 따로 정하지 않은 응답은 앞단(CDN)에도 브라우저에도 남지 않는다. 영상이 여기 해당한다.
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("private, no-store"));

    // 재생 중에는 6초마다 조각 요청이 온다. 그것까지 남기면 정작 볼 것이 밀려난다.
    let routine = path == "/healthz"
        || (path.ends_with(".ts") && matches!(response.status(), StatusCode::OK | StatusCode::PARTIAL_CONTENT));
    if !routine {
        let shown: String = path.chars().take(200).collect();
        eprintln!("{ip} {method} {shown} {} {}ms", response.status().as_u16(), started.elapsed().as_millis());
    }
    response
}
