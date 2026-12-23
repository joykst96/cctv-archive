//! 명령줄. 하나의 바이너리가 서브커맨드로 여러 역할을 한다.
//!
//! ```text
//! archive-server                    조회 서버
//! archive-server index [디렉터리]    키프레임 인덱스 (기본: 모든 카메라)
//! archive-server flush              이관과 순환삭제
//!     --dry-run                     무엇을 할지만 보여준다
//!     --allow-bulk-delete           보존기간이 지난 날이 많아도 지운다
//! archive-server hash-password      stdin의 비밀번호를 argon2 해시로
//! archive-server unlock             로그인 차단을 전부 푼다
//! archive-server notify-test        알림을 한 번 보내 본다
//! archive-server --version
//! ```

use std::fmt::Display;
use std::io::Read;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use crate::auth::Auth;
use crate::config::{self, AuthConfig, Config};
use crate::jobs::{flush, indexer, watch};
use crate::notify::Notifier;
use crate::{auth, clock, http};

fn die(msg: impl Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

pub async fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    // 모르는 인자는 거절한다. `flush --dryrun`이 진짜 이관으로 돌면 안 된다.
    match args[..] {
        [] => serve(load()).await,
        // 빌드가 진짜 이 소스에서 나왔는지 확인하는 유일한 방법.
        // Dockerfile의 의존성 캐시 층이 만든 더미 `fn main() {}`은 조용히 exit 0 한다.
        // 설정이 잘못돼도 답해야 하므로 설정을 읽지 않는다.
        ["--version"] => println!("{}", version()),
        ["hash-password"] => hash_password(),
        ["unlock"] => {
            auth::request_unlock(&config::state_dir()).unwrap_or_else(|e| die(e));
            eprintln!("다음 로그인부터 풀린다");
        }
        ["notify-test"] => {
            notifier().deliver("알림 시험입니다.").unwrap_or_else(|e| die(e));
            eprintln!("보냈다");
        }
        ["index"] => index(&load(), None),
        ["index", dir] if !dir.starts_with('-') => index(&load(), Some(dir)),
        ["flush", ref flags @ ..] => run_flush(flags),
        _ => die(format!("모르는 명령: {}", args.join(" "))),
    }
}

fn version() -> String {
    format!("archive-server {} (소스 {})", env!("CARGO_PKG_VERSION"), env!("SOURCE_ID"))
}

fn load() -> Config {
    Config::from_env().unwrap_or_else(|e| die(e))
}

fn notifier() -> Notifier {
    Notifier::new(config::notify_target().unwrap_or_else(|e| die(e)))
}

fn run_flush(flags: &[&str]) {
    let mut options = flush::Options::default();
    for flag in flags {
        match *flag {
            "--dry-run" => options.dry_run = true,
            "--allow-bulk-delete" => options.allow_bulk_delete = true,
            other => die(format!("모르는 옵션: {other}")),
        }
    }
    let config = load();
    eprintln!("설정: {}", config.describe());
    let ok = flush::run(&config, options).unwrap_or_else(|e| die(format!("이관 중단: {e}")));
    if !ok {
        std::process::exit(1);
    }
}

/// 비밀번호를 인자로 받지 않는다. 셸 히스토리와 `ps`에 남는다.
fn hash_password() {
    let mut pw = String::new();
    std::io::stdin().read_to_string(&mut pw).unwrap_or_else(|e| die(e));
    let pw = pw.trim_end_matches(['\n', '\r']);
    if pw.chars().count() < 12 {
        die("비밀번호가 12자 미만이다");
    }
    println!("{}", auth::hash_password(pw).unwrap_or_else(|e| die(e)));
}

fn index(config: &Config, dir: Option<&str>) {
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
    // 무인 운영이다. 어떤 코드가 어떤 설정으로 돌고 있는지 로그에 남는다.
    let auth_config = AuthConfig::from_env().unwrap_or_else(|e| die(e));
    let notifier = notifier();
    eprintln!("{}", version());
    eprintln!("설정: {} {}", config.describe(), auth_config.describe());
    let cameras = config.library.cameras().unwrap_or_else(|e| die(e));
    if cameras.is_empty() {
        eprintln!("경고: 조각이 있는 카메라 디렉터리가 없다");
    }
    for (cam, days) in &cameras {
        eprintln!("  {cam}: {}일치 ({} ~ {})", days.len(), days[0], days[days.len() - 1]);
    }

    if auth_config.cookie_secure && auth_config.client_ip_header.is_none() {
        eprintln!("경고: HTTPS 앞단이 있는데 CCTV_CLIENT_IP_HEADER가 없다. 모든 접속자가 한 사람으로 보여, 남이 틀린 것 때문에 로그인이 막힐 수 있다");
    }
    let state_dir = auth_config.state_dir.clone();
    let auth = Auth::new(auth_config, notifier.clone())
        .unwrap_or_else(|e| die(format!("{} 에 쓸 수 없다: {e}", state_dir.display())));

    let bind = config.bind.clone();
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .unwrap_or_else(|e| die(format!("{bind} 를 열지 못했다: {e}")));
    eprintln!("http://{bind}/ 에서 듣는 중");

    let (config, started) = (Arc::new(config), clock::epoch());
    watch::spawn(config.clone(), notifier, started);
    let app = http::router(config, Arc::new(auth), started);
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
}
