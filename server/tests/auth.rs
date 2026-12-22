//! 인증 서비스의 바깥 동작. 인터넷에 열린 유일한 비인증 표면이다.
//!
//! 바이너리가 `/dev/urandom`을 읽으므로 Unix에서만 돈다(CI는 Linux).
#![cfg(unix)]

mod common;
use common::*;
use std::io::Write;
use std::process::Stdio;
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse battery";
const FORM: (&str, &str) = ("Content-Type", "application/x-www-form-urlencoded");

fn hash(site: &Site, password: &str) -> std::process::Output {
    let mut child = site
        .command(&["hash-password"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(password.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn auth(env: &[(&str, &str)]) -> (Site, Server) {
    let site = Site::new();
    let out = hash(&site, PASSWORD);
    assert!(out.status.success());
    let file = site.root().join("auth_hash");
    std::fs::write(&file, out.stdout).unwrap();
    let mut c = site.command(&["auth"]);
    c.env("CCTV_AUTH_HASH_FILE", &file).envs(env.iter().copied());
    let server = Server::start(c, "CCTV_AUTH_BIND");
    (site, server)
}

fn login(server: &Server, password: &str, next: &str) -> Response {
    let body = format!("next={next}&password={}", password.replace(' ', "+"));
    server.post("/login", &[FORM], body.as_bytes())
}

/// `Set-Cookie`에서 브라우저가 되돌려 보낼 부분만.
fn cookie(r: &Response) -> String {
    r.header("set-cookie").unwrap().split(';').next().unwrap().to_string()
}

fn verify(server: &Server, cookie: &str) -> u16 {
    server.get_with("/verify", &[("Cookie", cookie)]).status
}

#[test]
fn session_lifecycle() {
    let (_site, server) = auth(&[]);
    assert_eq!(server.get("/verify").status, 303);

    let ok = login(&server, PASSWORD, "/cam1/20260710/index.m3u8");
    assert_eq!(ok.status, 303);
    assert_eq!(ok.header("location"), Some("/cam1/20260710/index.m3u8"));
    let c = cookie(&ok);
    assert_eq!(verify(&server, &c), 204);

    let out = server.post("/logout", &[("Cookie", &c)], b"");
    assert_eq!(out.status, 303);
    assert!(out.header("set-cookie").unwrap().contains("Max-Age=0"));
    // 브라우저 쿠키만 지우는 게 아니라 서버에서도 끝나야 한다.
    assert_eq!(verify(&server, &c), 303, "로그아웃한 토큰이 아직 통한다");
}

#[test]
fn cookie_attributes() {
    let (_a, plain) = auth(&[]);
    let c = login(&plain, PASSWORD, "/").header("set-cookie").unwrap().to_string();
    for attr in ["HttpOnly", "SameSite=Lax", "Path=/"] {
        assert!(c.contains(attr), "{attr} 가 없다: {c}");
    }
    assert!(!c.contains("Secure"));

    let (_b, tls) = auth(&[("CCTV_COOKIE_SECURE", "1"), ("CCTV_SESSION_HOURS", "2")]);
    let c = login(&tls, PASSWORD, "/").header("set-cookie").unwrap().to_string();
    assert!(c.contains("; Secure"), "{c}");
    assert!(c.contains("Max-Age=7200"), "{c}");
}

#[test]
fn forged_sessions_are_refused() {
    let (_site, server) = auth(&[]);
    let real = cookie(&login(&server, PASSWORD, "/"));
    let zeros = format!("cctv_session={}", "0".repeat(64));
    let upper = real.to_uppercase().replace("CCTV_SESSION", "cctv_session");
    for forged in ["", "cctv_session=", "cctv_session", &zeros, &real[..real.len() - 1], &upper] {
        // 토큰이 전부 숫자면 대문자로 바꿔도 같다.
        if forged != real {
            assert_eq!(verify(&server, forged), 303, "{forged}");
        }
    }
    // 앞단이 붙이는 헤더를 흉내 내도 통과하지 못한다.
    let spoof = [("X-Forwarded-User", "admin"), ("Remote-User", "admin"), ("X-Forwarded-Uri", "/login")];
    assert_eq!(server.get_with("/verify", &spoof).status, 303);
}

#[test]
fn wrong_password_gets_no_cookie_and_waits() {
    let (_site, server) = auth(&[]);
    for wrong in ["", "wrong", "correct horse batter", "Correct horse battery"] {
        let started = Instant::now();
        let r = login(&server, wrong, "/");
        assert_eq!(r.status, 401, "{wrong:?}");
        assert!(r.header("set-cookie").is_none());
        assert!(started.elapsed() >= Duration::from_secs(1), "실패가 즉시 돌아왔다");
        if wrong.is_empty() {
            // 직전에 실패했어도 올바른 비밀번호는 막히지 않는다.
            assert_eq!(login(&server, PASSWORD, "/").status, 303);
        }
    }
}

#[test]
fn login_never_redirects_off_site() {
    let (_site, server) = auth(&[]);
    for next in ["//evil.example", "/%5Cevil.example", "https://evil.example", "/a%0d%0aSet-Cookie:x=1"] {
        let r = login(&server, PASSWORD, next);
        assert_eq!(r.header("location"), Some("/"), "{next}");
    }
}

#[test]
fn login_page_does_not_reflect_markup() {
    let (_site, server) = auth(&[]);
    let html = server.get("/login?next=/%22%3E%3Cscript%3Ealert(1)%3C/script%3E").text();
    assert!(!html.contains("<script>alert"), "{html}");
}

/// GET으로 로그아웃되면 이미지 태그 하나로 남을 내보낼 수 있다.
#[test]
fn logout_needs_post() {
    let (_site, server) = auth(&[]);
    assert_eq!(server.get("/logout").status, 405);
}

/// 로그인 전에 보이는 것은 로그인 화면뿐이다.
#[test]
fn auth_service_exposes_nothing_else() {
    let (_site, server) = auth(&[]);
    for path in ["/", "/health", "/cameras.json", "/login/x", "/cam1/20260710/index.m3u8"] {
        assert_eq!(server.get(path).status, 404, "{path}");
    }
}

#[test]
fn refuses_weak_password_and_bad_hash() {
    let site = Site::new();
    assert!(!hash(&site, "short").status.success());
    let file = site.root().join("auth_hash");
    // 해시 자리에 평문이 들어가면 떠서는 안 된다.
    std::fs::write(&file, "plaintext-password").unwrap();
    let out = site.run(&["auth"], &[("CCTV_AUTH_HASH_FILE", file.to_str().unwrap())]);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("plaintext-password"), "비밀번호를 로그에 찍었다");
    let out = site.run(&["auth"], &[]);
    assert!(!out.status.success(), "해시 없이 떴다");
}

// ── 고칠 것 ──

/// 브라우저는 URL 안의 탭을 지우고 읽는다. `/<탭>/evil.example`은 `//evil.example`이 된다.
#[test]
#[ignore = "2단계: next에 섞인 제어문자를 거르지 않는다"]
fn login_redirect_rejects_control_characters() {
    let (_site, server) = auth(&[]);
    for next in ["/%09/evil.example", "/%09%5Cevil.example", "/%01/evil.example"] {
        let r = login(&server, PASSWORD, next);
        assert_eq!(r.header("location"), Some("/"), "{next}");
    }
}

/// 지연이 요청마다 따로 걸려서, 한꺼번에 보내면 제한이 되지 않는다.
#[test]
#[ignore = "2단계: 동시에 보내면 로그인 제한이 통하지 않는다"]
fn parallel_guesses_are_throttled() {
    let (_site, server) = auth(&[]);
    std::thread::scope(|s| {
        let jobs: Vec<_> = (0..40).map(|_| s.spawn(|| login(&server, "wrong", "/").status)).collect();
        let statuses: Vec<u16> = jobs.into_iter().map(|j| j.join().unwrap()).collect();
        let checked = statuses.iter().filter(|s| **s == 401).count();
        let refused = statuses.iter().filter(|s| **s == 429).count();
        assert_eq!(checked + refused, 40);
        assert!(checked <= 10, "동시에 {checked}번이나 비밀번호를 시험했다");
    });
}

/// 비밀번호를 마구 던지는 동안에도 이미 로그인한 사람의 재생은 멈추면 안 된다.
/// argon2가 tokio 워커를 붙잡으면 `/verify`가 밀리고 모든 조각 요청이 밀린다.
#[test]
#[ignore = "2단계: 비밀번호 검사가 다른 요청을 막는다"]
fn guessing_does_not_stall_verify() {
    let (_site, server) = auth(&[]);
    let c = cookie(&login(&server, PASSWORD, "/"));
    std::thread::scope(|s| {
        for _ in 0..200 {
            s.spawn(|| server.send("POST", "/login", &[FORM], b"password=wrong"));
        }
        std::thread::sleep(Duration::from_millis(150));
        let started = Instant::now();
        assert_eq!(verify(&server, &c), 204);
        let took = started.elapsed();
        assert!(took < Duration::from_millis(250), "/verify가 {took:?} 걸렸다");
    });
}

#[test]
#[ignore = "2단계: 자체 URL 디코더가 패닉한다"]
fn malformed_percent_encoding_is_answered() {
    let (_site, server) = auth(&[]);
    let r = server.send("POST", "/login", &[FORM], "password=%€".as_bytes());
    assert_eq!(r.expect("응답 없이 끊겼다").status, 401);
}
