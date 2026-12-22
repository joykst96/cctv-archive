//! 녹화 조각을 HLS로 서빙하고, 끝난 날을 아카이브로 옮긴다.
//!
//! 의존 방향은 한쪽뿐이다:
//!
//! ```text
//! cli → http → auth, jobs, hls → library, media
//! ```
//!
//! `clock`, `files`, `random`, `notify`는 어디서나 쓰는 바닥 도구다.

mod auth;
mod cli;
mod clock;
mod config;
mod files;
mod hls;
mod http;
mod jobs;
mod library;
mod media;
mod notify;
mod random;

#[tokio::main]
async fn main() {
    cli::run().await
}
