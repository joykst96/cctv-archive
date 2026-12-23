//! 로그인의 바깥 동작. 인터넷에 열린 유일한 비인증 표면이다.

mod common;
use common::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Stdio;
use std::time::{Duration, Instant};

const DAY: &str = "20260710";
const SEG: &str = "seg_20260710_120000.ts";
/// 주소창으로 연 것처럼.
const BROWSER: (&str, &str) = ("Accept", "text/html,application/xhtml+xml,*/*;q=0.8");

fn auth(env: &[(&str, &str)]) -> (Site, Server) {
    let site = Site::new();
    put(site.live("cam1", SEG), &steady(0, 20));
    let server = Server::start(&site, env);
    (site, server)
}

fn status(server: &Server, cookie: &str) -> u16 {
    server.get_with("/cameras.json", &[("Cookie", cookie)]).status
}

#[test]
fn session_lifecycle() {
    let (_site, server) = auth(&[]);
    let ok = server.login(PASSWORD, "/cam1/20260710/index.m3u8");
    assert_eq!(ok.status, 303);
    assert_eq!(ok.header("location"), Some("/cam1/20260710/index.m3u8"));
    let c = ok.cookie();
    assert_eq!(status(&server, &c), 200);

    let out = server.post("/logout", &[("Cookie", &c)], b"");
    assert_eq!(out.status, 303);
    assert!(out.header("set-cookie").unwrap().contains("Max-Age=0"));
    // 브라우저 쿠키만 지우는 게 아니라 서버에서도 끝나야 한다.
    assert_eq!(status(&server, &c), 401, "로그아웃한 토큰이 아직 통한다");
}

/// 로그인 전에는 있는 주소와 없는 주소를 구별할 수도 없어야 한다.
#[test]
fn everything_else_is_closed_by_default() {
    let (_site, server) = auth(&[]);
    let segment = format!("/cam1/{DAY}/{SEG}");
    for path in [
        "/", "/health", "/cameras.json", "/viewer.js", "/viewer.css", "/hls.worker.js", "/index.html", "/logout", "/verify", "/no/such/path", &segment,
        "/login/", "/login/x", "/loginx", "/LOGIN", "/login/../cameras.json", "/login%2f..%2fcameras.json",
        "//login", "/./login", "/%6cogin", "/healthz/", "/healthz/../health", "/login.css/../cameras.json",
    ] {
        for method in ["GET", "HEAD", "POST", "PUT", "OPTIONS"] {
            // 주소창이면 로그인 화면으로 보내고, 화면이 부른 데이터면 401로 알린다.
            let page = server.send(method, path, &[BROWSER], b"").unwrap();
            assert_eq!(page.status, 303, "{method} {path}");
            assert!(page.header("location").unwrap().starts_with("/login?next="), "{method} {path}");
            assert!(page.body.is_empty(), "{method} {path}");
            let data = server.send(method, path, &[("Accept", "*/*")], b"").unwrap();
            assert_eq!((data.status, data.body.len()), (401, 0), "{method} {path}");
        }
    }
    for path in ["/login", "/login.css", "/theme.js"] {
        assert_eq!(server.get(path).status, 200, "{path}");
    }
}

/// 화면이 부르는 파일이 하나라도 빠지면 빈 화면이 된다. 로그인 화면은 로그인 전에 다 떠야 한다.
#[test]
fn pages_can_load_everything_they_ask_for() {
    let (_site, server) = auth(&[]);
    let cookie = server.login(PASSWORD, "/").cookie();
    let signed_in = [("Cookie", cookie.as_str())];
    for (page, headers) in [("/login", &[][..]), ("/", &signed_in[..])] {
        let html = server.get_with(page, headers).text();
        let files: Vec<&str> = html
            .split(['"', '\''])
            .filter(|s| s.starts_with('/') && (s.ends_with(".js") || s.ends_with(".css")))
            .collect();
        assert!(files.len() >= 2, "{page}: {files:?}");
        for file in files {
            let r = server.get_with(file, headers);
            assert_eq!(r.status, 200, "{page}가 부른 {file}");
            // 같은 빌드면 다시 보내지 않는다. 앞단이 압축하면 태그 앞에 W/가 붙는다.
            let tag = format!("W/{}", r.header("etag").unwrap());
            let again = server.get_with(file, &[headers, &[("If-None-Match", &tag)]].concat());
            assert_eq!((again.status, again.body.len()), (304, 0), "{file}");
        }
        let csp = server.get_with(page, headers).header("content-security-policy").unwrap().to_string();
        assert!(!csp.contains("unsafe"), "{csp}");
        assert!(!html.contains("<style") && !html.contains(" style="), "{page}: 인라인 스타일은 CSP가 막는다");
    }
}

#[test]
fn remembers_where_you_were_going() {
    let (_site, server) = auth(&[]);
    let to = |r: &Response| r.header("location").unwrap().to_string();
    assert_eq!(to(&server.get_with("/?cam=cam1&at=3", &[BROWSER])), "/login?next=%2F%3Fcam%3Dcam1%26at%3D3");
    assert_eq!(to(&server.get_with("//evil.example/x", &[BROWSER])), "/login?next=%2F");
    // 로그인 뒤에는 GET으로 돌아오므로 POST 전용 주소는 기억하지 않는다.
    assert_eq!(to(&server.post("/logout", &[BROWSER], b"")), "/login?next=%2F");
}

#[test]
fn every_response_carries_security_headers_and_is_not_stored() {
    let (_site, server) = auth(&[]);
    let c = server.login(PASSWORD, "/").cookie();
    let segment = format!("/cam1/{DAY}/{SEG}");
    let playlist = format!("/cam1/{DAY}/index.m3u8");
    for path in ["/login", "/", "/cameras.json", "/nope", &segment, &playlist] {
        for cookie in ["", &c] {
            let r = server.get_with(path, &[("Cookie", cookie)]);
            assert_eq!(r.header("x-content-type-options"), Some("nosniff"), "{path}");
            assert_eq!(r.header("x-frame-options"), Some("DENY"), "{path}");
            assert_eq!(r.header("referrer-policy"), Some("no-referrer"), "{path}");
            assert!(r.header("content-security-policy").unwrap().contains("default-src 'self'"), "{path}");
            // 화면 파일에는 녹화 정보가 없다. 저장은 하되 매번 바뀌었는지 묻는다.
            let expected = if path == "/" && r.status == 200 { "private, no-cache" } else { "private, no-store" };
            assert_eq!(r.header("cache-control"), Some(expected), "{path} {}", r.status);
        }
    }
}

#[test]
fn cookie_attributes() {
    let (_a, plain) = auth(&[]);
    let c = plain.login(PASSWORD, "/").header("set-cookie").unwrap().to_string();
    for attr in ["HttpOnly", "SameSite=Lax", "Path=/"] {
        assert!(c.contains(attr), "{attr} 가 없다: {c}");
    }
    assert!(!c.contains("Secure"));

    let (_b, tls) = auth(&[("CCTV_COOKIE_SECURE", "1"), ("CCTV_SESSION_HOURS", "2")]);
    let c = tls.login(PASSWORD, "/").header("set-cookie").unwrap().to_string();
    assert!(c.contains("; Secure"), "{c}");
    assert!(c.contains("Max-Age=7200"), "{c}");
}

#[test]
fn forged_sessions_are_refused() {
    let (_site, server) = auth(&[]);
    let real = server.login(PASSWORD, "/").cookie();
    let zeros = format!("cctv_session={}", "0".repeat(64));
    let upper = real.to_uppercase().replace("CCTV_SESSION", "cctv_session");
    for forged in ["", "cctv_session=", "cctv_session", &zeros, &real[..real.len() - 1], &upper] {
        // 토큰이 전부 숫자면 대문자로 바꿔도 같다.
        if forged != real {
            assert_eq!(status(&server, forged), 401, "{forged}");
        }
    }
    // 앞단이 붙이는 헤더를 흉내 내도 통과하지 못한다.
    let spoof = [
        ("X-Forwarded-User", "admin"), ("Remote-User", "admin"), ("X-Forwarded-Uri", "/login"),
        ("X-Original-URL", "/login"), ("X-Rewrite-URL", "/login"),
    ];
    assert_eq!(server.get_with("/cameras.json", &spoof).status, 401);
}

/// 다시 띄워도 로그인은 이어지고, 비밀번호를 바꾸면 전부 끊긴다.
#[test]
fn sessions_survive_restart_but_not_a_password_change() {
    let (site, server) = auth(&[]);
    let c = server.login(PASSWORD, "/").cookie();
    drop(server);
    let server = Server::start(&site, &[]);
    assert_eq!(status(&server, &c), 200);
    drop(server);
    put(site.root().join("secrets/auth_hash"), &hash_password(&site, "another long password").stdout);
    assert_eq!(status(&Server::start(&site, &[]), &c), 401);
}

#[test]
fn wrong_password_gets_no_cookie_and_waits() {
    let (_site, server) = auth(&[]);
    for wrong in ["", "wrong", "correct horse batter", "Correct horse battery"] {
        let started = Instant::now();
        let r = server.login(wrong, "/");
        assert_eq!(r.status, 401, "{wrong:?}");
        assert!(r.header("set-cookie").is_none());
        assert!(started.elapsed() >= Duration::from_secs(1), "실패가 즉시 돌아왔다");
        if wrong.is_empty() {
            // 직전에 실패했어도 올바른 비밀번호는 막히지 않는다.
            assert_eq!(server.login(PASSWORD, "/").status, 303);
        }
    }
}

/// 다섯 번 틀리면 맞는 비밀번호도 막힌다. 다른 주소와 이미 로그인한 사람은 그대로다.
/// 다시 띄워도 풀리지 않고, 서버에서 직접 풀 수 있다.
#[test]
fn repeated_failures_block_only_that_address() {
    let env = [("CCTV_CLIENT_IP_HEADER", "X-Real-Ip")];
    let (site, server) = auth(&env);
    let (bad, good) = ([("X-Real-Ip", "203.0.113.7")], [("X-Real-Ip", "203.0.113.8")]);
    let session = server.login_with(PASSWORD, "/", &bad).cookie();
    for _ in 0..5 {
        assert_eq!(server.login_with("wrong", "/", &bad).status, 401);
    }
    let blocked = server.login_with(PASSWORD, "/", &bad);
    assert_eq!(blocked.status, 429);
    assert!(blocked.header("set-cookie").is_none());
    let wait: u64 = blocked.header("retry-after").unwrap().parse().unwrap();
    assert!((880..=900).contains(&wait), "{wait}");
    assert_eq!(server.login_with(PASSWORD, "/", &good).status, 303);
    assert_eq!(status(&server, &session), 200, "로그인한 사람까지 막혔다");

    drop(server);
    let server = Server::start(&site, &env);
    assert_eq!(server.login_with(PASSWORD, "/", &bad).status, 429, "다시 띄웠더니 풀렸다");
    assert!(site.run(&["unlock"], &[]).status.success());
    assert_eq!(server.login_with(PASSWORD, "/", &bad).status, 303);
}

/// 설정하지 않은 헤더를 믿으면 요청마다 주소를 바꿔 제한을 피할 수 있다.
#[test]
fn address_headers_are_ignored_unless_configured() {
    let (_site, server) = auth(&[]);
    for i in 0..5 {
        let ip = format!("203.0.113.{i}");
        let r = server.login_with("wrong", "/", &[("X-Forwarded-For", &ip), ("CF-Connecting-IP", &ip)]);
        assert_eq!(r.status, 401);
    }
    assert_eq!(server.login_with("wrong", "/", &[("X-Forwarded-For", "203.0.113.99")]).status, 429);
}

/// 앞단은 받은 값 뒤에 자기가 본 주소를 덧붙인다. 앞쪽은 접속자가 지어낼 수 있다.
#[test]
fn only_the_last_forwarded_address_counts() {
    let (_site, server) = auth(&[("CCTV_CLIENT_IP_HEADER", "X-Forwarded-For")]);
    for i in 0..5 {
        let v = format!("198.51.100.{i}, 203.0.113.7");
        assert_eq!(server.login_with("wrong", "/", &[("X-Forwarded-For", &v)]).status, 401);
    }
    assert_eq!(server.login_with("wrong", "/", &[("X-Forwarded-For", "9.9.9.9, 203.0.113.7")]).status, 429);
}

/// 지연이 요청마다 따로 걸리면, 한꺼번에 보내는 것으로 제한을 피할 수 있다.
#[test]
fn parallel_guesses_are_throttled() {
    let (_site, server) = auth(&[]);
    std::thread::scope(|s| {
        let jobs: Vec<_> = (0..40).map(|_| s.spawn(|| server.login("wrong", "/").status)).collect();
        let statuses: Vec<u16> = jobs.into_iter().map(|j| j.join().unwrap()).collect();
        let checked = statuses.iter().filter(|s| **s == 401).count();
        let refused = statuses.iter().filter(|s| **s == 429).count();
        assert_eq!(checked + refused, 40);
        assert!((1..=5).contains(&checked), "동시에 {checked}번이나 비밀번호를 시험했다");
    });
}

/// 비밀번호를 마구 던지는 동안에도 이미 로그인한 사람의 재생은 멈추면 안 된다.
#[test]
fn guessing_does_not_stall_playback() {
    let (_site, server) = auth(&[("CCTV_CLIENT_IP_HEADER", "X-Real-Ip")]);
    let c = server.login(PASSWORD, "/").cookie();
    std::thread::scope(|s| {
        for i in 0..200 {
            let (server, ip) = (&server, format!("10.0.0.{i}"));
            s.spawn(move || server.send("POST", "/login", &[FORM, ("X-Real-Ip", &ip)], b"password=wrong"));
        }
        std::thread::sleep(Duration::from_millis(150));
        let started = Instant::now();
        assert_eq!(status(&server, &c), 200);
        let took = started.elapsed();
        assert!(took < Duration::from_millis(250), "{took:?} 걸렸다");
    });
}

/// 틀린 시도는 1초 뒤에 답을 받는다. 그동안 줄까지 차지하면 여러 주소로 주인을 밀어낼 수 있다.
#[test]
fn delayed_failures_do_not_hold_the_queue() {
    let (_site, server) = auth(&[("CCTV_CLIENT_IP_HEADER", "X-Real-Ip")]);
    std::thread::scope(|s| {
        for i in 0..40 {
            let (server, ip) = (&server, format!("10.0.0.{i}"));
            s.spawn(move || server.login_with("wrong", "/", &[("X-Real-Ip", &ip)]));
        }
        std::thread::sleep(Duration::from_millis(850));
        assert_eq!(server.login_with(PASSWORD, "/", &[("X-Real-Ip", "192.0.2.1")]).status, 303);
    });
}

/// 맞으면 바로 답이 오므로, 답이 늦으면 틀린 줄 알고 끊어 버릴 수 있다. 그래도 지연은 남아야 한다.
#[test]
fn hanging_up_does_not_skip_the_delay() {
    let (_site, server) = auth(&[]);
    server.send_and_hang_up("POST", "/login", &[FORM], b"password=wrong", Duration::from_millis(300));
    assert_eq!(server.login(PASSWORD, "/").status, 429);
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(server.login(PASSWORD, "/").status, 303);
}

#[test]
fn login_never_redirects_off_site() {
    let (_site, server) = auth(&[]);
    for next in [
        "//evil.example", "/%5Cevil.example", "https://evil.example", "/a%0d%0aSet-Cookie:x=1",
        // 브라우저는 URL 안의 탭을 지우고 읽는다. `/<탭>/evil.example`은 `//evil.example`이 된다.
        "/%09/evil.example", "/%09%5Cevil.example", "/%01/evil.example", "/%ed%95%9c",
    ] {
        let r = server.login(PASSWORD, next);
        assert_eq!(r.header("location"), Some("/"), "{next}");
    }
}

/// 주인이 방문한 다른 사이트가 틀린 비밀번호를 보내 주인을 차단시킬 수 있었다.
#[test]
fn other_sites_cannot_submit_the_form() {
    let (_site, server) = auth(&[]);
    for from in ["cross-site", "same-site"] {
        for _ in 0..6 {
            assert_eq!(server.login_with("wrong", "/", &[("Sec-Fetch-Site", from)]).status, 403);
        }
    }
    assert_eq!(server.login_with(PASSWORD, "/", &[("Sec-Fetch-Site", "same-origin")]).status, 303);
}

#[test]
fn odd_forms_are_answered() {
    let (_site, server) = auth(&[]);
    let r = server.send("POST", "/login", &[FORM], "password=%€".as_bytes());
    assert_eq!(r.expect("응답 없이 끊겼다").status, 401);
    let huge = vec![b'a'; 10_000];
    let r = server.send("POST", "/login", &[FORM], &huge);
    assert_eq!(r.expect("응답 없이 끊겼다").status, 400);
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
    let c = server.login(PASSWORD, "/").cookie();
    assert_eq!(server.get_with("/logout", &[("Cookie", &c)]).status, 405);
    assert_eq!(status(&server, &c), 200);
}

#[test]
fn refuses_to_start_without_a_proper_password() {
    let site = Site::new();
    assert!(!hash_password(&site, "short").status.success());
    assert!(!hash_password(&site, "한글네글자").status.success(), "바이트가 아니라 글자로 센다");
    let out = site.run(&[], &[]);
    assert!(!out.status.success(), "비밀번호 없이 떴다");
    // 해시 자리에 평문이 들어가면 떠서는 안 된다.
    put(site.root().join("secrets/auth_hash"), b"plaintext-password");
    let out = site.run(&[], &[]);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("plaintext-password"), "비밀번호를 로그에 찍었다");
}

/// 로그는 사고 뒤에 읽는 유일한 단서지만, 거기 비밀번호나 토큰이 있어서는 안 된다.
#[test]
fn log_shows_failures_but_no_secrets() {
    let site = Site::new();
    put(site.root().join("secrets/auth_hash"), &hash_password(&site, PASSWORD).stdout);
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut child = site
        .command(&[])
        .env("CCTV_BIND", format!("127.0.0.1:{port}"))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let request = |body: &str| {
        let mut s = loop {
            match std::net::TcpStream::connect(("127.0.0.1", port)) {
                Ok(s) => break s,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let head = format!("POST /login?password=in-url HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
        s.write_all(format!("{head}{body}").as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    };
    request("password=my-mistyped-secret");
    let ok = request("password=correct+horse+battery");
    let token = ok.split("cctv_session=").nth(1).unwrap()[..64].to_string();
    child.kill().unwrap();
    let mut log = String::new();
    child.stderr.take().unwrap().read_to_string(&mut log).unwrap();
    child.wait().unwrap();
    assert!(log.contains("로그인 실패: 127.0.0.1"), "{log}");
    assert!(log.contains("127.0.0.1 POST /login 401"), "{log}");
    for secret in ["my-mistyped-secret", "correct", "in-url", "$argon2", &token] {
        assert!(!log.contains(secret), "{secret} 이 로그에 있다: {log}");
    }
}

// ── 알림 ──

/// 받는 쪽을 흉내 낸다. 진짜 `curl`로 나간 요청을 그대로 본다.
#[test]
fn notification_reaches_the_configured_url() {
    let site = Site::new();
    assert!(!site.run(&["notify-test"], &[]).status.success(), "보낼 곳이 없는데 성공했다");
    for (json, expected) in [(None, "\r\n\r\nCCTV: 알림 시험입니다."), (Some("content"), "\r\n\r\n{\"content\":\"CCTV: 알림 시험입니다.\"}")] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/topic?a=1&b=[x]", listener.local_addr().unwrap());
        put(site.root().join("url"), url.as_bytes());
        let receiver = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            while let Ok(n @ 1..) = s.read(&mut buf) {
                got.extend_from_slice(&buf[..n]);
            }
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8(got).unwrap()
        });
        let mut env = vec![("CCTV_NOTIFY_URL_FILE", "url")];
        env.extend(json.map(|k| ("CCTV_NOTIFY_JSON_KEY", k)));
        let out = site.run(&["notify-test"], &env);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let got = receiver.join().unwrap();
        assert!(got.starts_with("POST /topic?a=1&b=[x] "), "{got}");
        assert!(got.ends_with(expected), "{got}");
    }
}
