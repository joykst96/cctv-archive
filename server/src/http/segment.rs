//! 조각 파일을 바이트 구간으로 내준다.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path as AxPath, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio_util::io::ReaderStream;

use super::range::{parse_range, RangeRequest};
use super::AppState;
use crate::library::{CamId, SegmentName};

const TS_MIME: &str = "video/mp2t";

/// GET /{cam}/{date}/{segment}
///
/// 플레이리스트의 URI는 조각 파일명 그대로(상대경로)라 이 경로로 들어온다.
pub async fn segment(
    State(state): State<Arc<AppState>>,
    AxPath((cam, day, name)): AxPath<(String, String, String)>,
    headers: axum::http::HeaderMap,
) -> Response {
    // 이름이 `seg_YYYYMMDD_HHMMSS.ts` 문법을 만족하지 않으면 여기서 끝난다.
    let (Some(cam), Some(name)) = (CamId::parse(&cam), SegmentName::parse(&name)) else {
        return (StatusCode::BAD_REQUEST, "잘못된 조각 이름").into_response();
    };
    let Some(path) = state.config.library.segment_path(&cam, &day, &name) else {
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
