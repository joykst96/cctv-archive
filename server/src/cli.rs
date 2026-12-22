//! 명령줄. 하나의 바이너리가 서브커맨드로 여러 역할을 한다.
//!
//! ```text
//! archive-server                    조회 서버
//! archive-server auth               인증 서비스
//! archive-server index [디렉터리]    키프레임 인덱스 (기본: 모든 카메라)
//! archive-server flush [--dry-run]  이관과 순환삭제
//! archive-server hash-password      stdin의 비밀번호를 argon2 해시로
//! archive-server --version
//! ```

use std::fmt::Display;
use std::io::Read;
use std::path::PathBuf;

use crate::config::{AuthConfig, Config};
use crate::jobs::{flush, indexer};
use crate::{auth, http};

fn die(msg: impl Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

pub async fn run() {
    let mut args = std::env::args().skip(1);
    let command = args.next();

    // 빌드가 진짜 이 소스에서 나왔는지 확인하는 유일한 방법.
    // Dockerfile의 의존성 캐시 층이 만든 더미 `fn main() {}`은 조용히 exit 0 한다.
    // 설정이 잘못돼도 답해야 하므로 설정을 읽기 전에 처리한다.
    if command.as_deref() == Some("--version") {
        println!("archive-server {} (hls.js {})", env!("CARGO_PKG_VERSION"), http::HLS_JS.len());
        return;
    }

    let config = Config::from_env().unwrap_or_else(|e| die(e));
    match command.as_deref() {
        Some("hash-password") => hash_password(),
        Some("auth") => {
            let cfg = AuthConfig::from_env().unwrap_or_else(|e| die(e));
            auth::serve(cfg).await.unwrap_or_else(|e| die(e));
        }
        Some("flush") => {
            let dry_run = args.next().as_deref() == Some("--dry-run");
            eprintln!("설정: {}", config.describe());
            let ok = flush::run(&config, dry_run)
                .unwrap_or_else(|e| die(format!("이관 중단: {e}")));
            if !ok {
                std::process::exit(1);
            }
        }
        Some("index") => index(&config, args.next()),
        _ => serve(config).await,
    }
}

/// 비밀번호를 인자로 받지 않는다. 셸 히스토리와 `ps`에 남는다.
fn hash_password() {
    let mut pw = String::new();
    std::io::stdin().read_to_string(&mut pw).unwrap_or_else(|e| die(e));
    let pw = pw.trim_end_matches(['\n', '\r']);
    if pw.len() < 12 {
        die("비밀번호가 12자 미만이다");
    }
    println!("{}", auth::hash_password(pw).unwrap_or_else(|e| die(e)));
}

fn index(config: &Config, dir: Option<String>) {
    let dirs: Vec<PathBuf> = match dir {
        Some(d) => vec![PathBuf::from(d)],
        None => config
            .library
            .cameras()
            .unwrap_or_else(|e| die(e))
            .into_iter()
            .map(|(cam, _)| config.library.record_root.join(cam.as_str()))
            .collect(),
    };
    for d in dirs {
        eprintln!("{}", d.display());
        indexer::run(&d).unwrap_or_else(|e| die(e));
    }
}

async fn serve(config: Config) {
    let record_root = &config.library.record_root;
    if !record_root.is_dir() {
        die(format!("녹화 디렉터리가 없다: {}", record_root.display()));
    }
    // 무인 운영이다. 어떤 설정으로 돌고 있는지 로그에 남는다.
    eprintln!("설정: {}", config.describe());
    let cameras = config.library.cameras().unwrap_or_else(|e| die(e));
    if cameras.is_empty() {
        eprintln!("경고: 조각이 있는 카메라 디렉터리가 없다");
    }
    for (cam, days) in &cameras {
        eprintln!("  {cam}: {}일치 ({} ~ {})", days.len(), days[0], days[days.len() - 1]);
    }

    let bind = config.bind.clone();
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .unwrap_or_else(|e| die(format!("{bind} 를 열지 못했다: {e}")));
    eprintln!("http://{bind}/ 에서 듣는 중");
    axum::serve(listener, http::router(config)).await.unwrap();
}
