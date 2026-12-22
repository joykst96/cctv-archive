//! 하루치 재생목록과 타임라인.

use std::io;
use std::sync::Arc;

use axum::extract::{Path as AxPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use super::{blocking, uncached, AppState, JSON};
use crate::config::Config;
use crate::hls::{self, DayRecording};
use crate::library::{CamId, Day};

const M3U8_MIME: &str = "application/vnd.apple.mpegurl";

/// GET /{cam}/{date}/index.m3u8
pub async fn playlist(state: State<Arc<AppState>>, path: AxPath<(String, String)>) -> Response {
    respond(state, path, M3U8_MIME, |cfg, cam, day| {
        let recording = DayRecording::load(&cfg.library, cam, day)?;
        for s in &recording.skipped {
            eprintln!("[skip] {cam}/{s}");
        }
        Ok((!recording.is_empty()).then(|| hls::playlist::build(&cfg.hls, &recording)))
    })
    .await
}

/// GET /{cam}/{date}/timeline.json — 타임라인에 그릴 공백 목록.
pub async fn timeline(state: State<Arc<AppState>>, path: AxPath<(String, String)>) -> Response {
    respond(state, path, JSON, |cfg, cam, day| {
        let recording = DayRecording::load(&cfg.library, cam, day)?;
        Ok((!recording.is_empty()).then(|| hls::timeline::build(&cfg.hls, cam, day, &recording)))
    })
    .await
}

/// `build`가 `None`을 주면 그날 조각이 없다는 뜻이다.
async fn respond<F>(
    State(state): State<Arc<AppState>>,
    AxPath((cam, day)): AxPath<(String, String)>,
    mime: &'static str,
    build: F,
) -> Response
where
    F: FnOnce(&Config, &CamId, &Day) -> io::Result<Option<String>> + Send + 'static,
{
    let (Some(cam), Some(day)) = (CamId::parse(&cam), Day::parse(&day)) else {
        return (StatusCode::BAD_REQUEST, "잘못된 카메라 또는 날짜").into_response();
    };
    let built = blocking(&state, {
        let (cam, day) = (cam.clone(), day.clone());
        move |cfg| build(cfg, &cam, &day)
    })
    .await;

    match built {
        Ok(Ok(Some(body))) => uncached(mime, body),
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, format!("{cam} {day}: 조각 없음")).into_response(),
        Ok(Err(e)) => (StatusCode::NOT_FOUND, format!("{cam}: {e}")).into_response(),
        Err(response) => response,
    }
}
