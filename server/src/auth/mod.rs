//! 로그인. **기본은 거절이다.**
//!
//! 로그인 없이 닿는 경로는 [`OPEN`]에 적힌 것뿐이고, 나머지는 없는 주소까지 전부 막힌다.
//! 새 경로를 추가하고 인증을 깜빡해도 열리지 않는다.
//!
//! **리다이렉트는 인증이 아니다.** 로그인 화면으로 보내기만 해서는 조각 주소를 직접 치는 것을
//! 못 막는다. 파일명은 규칙적이라 추측할 수 있다. 그래서 조각 하나하나의 요청을 검사한다.

mod attempts;
mod page;
mod password;
mod sessions;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use tokio::sync::Semaphore;

use crate::clock;
use crate::config::AuthConfig;
use crate::notify::Notifier;
use attempts::{Attempts, Refusal};
use sessions::Sessions;

pub use attempts::request_unlock;
pub use password::hash as hash_password;

const COOKIE: &str = "cctv_session";

/// 로그인 없이 열린 경로. **정확히 같을 때만** 통과한다. 접두사로 비교하지 않는다.
///
/// 스타일과 스크립트는 로그인 화면이 쓰는 것만. 뷰어의 것(`/viewer.js` 등)은 넣지 않는다.
const OPEN: [&str; 4] = ["/login", "/login.css", "/theme.js", "/healthz"];

/// 틀렸을 때 응답을 늦추는 시간. 맞는 비밀번호는 늦추지 않는다.
const FAIL_DELAY: Duration = Duration::from_secs(1);
/// 여러 주소에서 한꺼번에 두드리는 동안의 지연. 막지는 않는다 —
/// 막으면 남이 일부러 틀려서 주인의 로그인을 막을 수 있다.
const ATTACK_DELAY: Duration = Duration::from_secs(10);

/// 검사 중인 것을 포함해 기다릴 수 있는 로그인 수. 넘치면 검사하지 않고 돌려보낸다.
/// 한 주소는 한 자리만 차지한다. 작으면 여러 주소로 자리를 채워 주인의 로그인을 밀어낼 수 있다.
const QUEUE: usize = 32;
const MAX_FORM_BYTES: usize = 4096;
const FORM_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Auth {
    cfg: AuthConfig,
    sessions: Sessions,
    attempts: Arc<Attempts>,
    queue: Arc<Semaphore>,
    /// 비밀번호 검사는 한 번에 하나. 일부러 무거운 계산이라 몰리면 CPU를 다 쓴다.
    checking: Arc<Semaphore>,
    notifier: Notifier,
}

impl Auth {
    pub fn new(cfg: AuthConfig, notifier: Notifier) -> std::io::Result<Self> {
        std::fs::create_dir_all(&cfg.state_dir)?;
        Ok(Auth {
            sessions: Sessions::load(&cfg),
            attempts: Arc::new(Attempts::load(&cfg.state_dir)),
            queue: Arc::new(Semaphore::new(QUEUE)),
            checking: Arc::new(Semaphore::new(1)),
            notifier,
            cfg,
        })
    }

    /// 접속자 주소. 헤더는 설정했을 때만 믿는다. 앞단 없이 쓰는 곳에서는 위조 통로가 된다.
    /// 앞단이 덧붙이는 값은 맨 뒤에 있으므로 마지막 것을 쓴다.
    pub fn client_ip(&self, headers: &HeaderMap, peer: SocketAddr) -> IpAddr {
        self.cfg
            .client_ip_header
            .as_ref()
            .and_then(|name| headers.get_all(name).iter().next_back())
            .and_then(|v| v.to_str().ok()?.rsplit(',').next()?.trim().parse().ok())
            .unwrap_or(peer.ip())
            .to_canonical()
    }

    fn logged_in(&self, headers: &HeaderMap) -> bool {
        session_token(headers).is_some_and(|t| self.sessions.valid(t, clock::epoch()))
    }

    fn cookie(&self, token: &str, max_age: u64) -> String {
        let secure = if self.cfg.cookie_secure { "; Secure" } else { "" };
        // HttpOnly: JS가 못 읽는다. SameSite=Lax: 외부 사이트의 요청에 안 실린다.
        format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
    }
}

pub fn routes(auth: Arc<Auth>) -> Router {
    Router::new()
        .route("/login", get(login_page).post(login))
        // POST만 받는다. GET이면 <img src="/logout">만으로 남을 로그아웃시킬 수 있다.
        .route("/logout", post(logout))
        .with_state(auth)
}

/// 모든 요청이 지나는 문.
pub async fn require_login(State(auth): State<Arc<Auth>>, req: Request, next: Next) -> Response {
    if OPEN.contains(&req.uri().path()) || auth.logged_in(req.headers()) {
        return next.run(req).await;
    }
    // 화면이 데이터를 요청한 것이면 401. 로그인 화면으로 보내면 그 HTML을 영상이나 JSON으로 읽는다.
    let accept = req.headers().get(header::ACCEPT).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !accept.contains("text/html") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    // 로그인 뒤에는 GET으로 돌아온다. POST로만 되는 주소를 기억하면 405를 보게 된다.
    let wanted = match *req.method() {
        Method::GET | Method::HEAD => req.uri().path_and_query().map_or("/", |p| p.as_str()),
        _ => "/",
    };
    let next: String = form_urlencoded::byte_serialize(safe_next(wanted).as_bytes()).collect();
    (StatusCode::SEE_OTHER, [(header::LOCATION, format!("/login?next={next}"))]).into_response()
}

async fn login_page(uri: Uri) -> Html<String> {
    let next = form_field(uri.query().unwrap_or_default().as_bytes(), "next");
    Html(page::login(safe_next(next.as_deref().unwrap_or("/")), None))
}

async fn login(
    State(auth): State<Arc<Auth>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    // 주인이 방문한 다른 사이트가 틀린 비밀번호를 대신 보내 주인을 차단시키는 것을 막는다.
    let from = headers.get("sec-fetch-site").map(|v| v.as_bytes());
    if !matches!(from, None | Some(b"same-origin" | b"none")) {
        return (StatusCode::FORBIDDEN, "다른 사이트에서 보낸 로그인은 받지 않는다").into_response();
    }
    let Ok(Ok(form)) =
        tokio::time::timeout(FORM_TIMEOUT, axum::body::to_bytes(body, MAX_FORM_BYTES)).await
    else {
        return (StatusCode::BAD_REQUEST, "로그인 요청이 너무 크거나 느리다").into_response();
    };
    let next = form_field(&form, "next");
    let next = safe_next(next.as_deref().unwrap_or("/")).to_string();
    let password = form_field(&form, "password").unwrap_or_default();
    let ip = auth.client_ip(&headers, peer);

    let refuse = |seconds: u64, message: &str| {
        let body = Html(page::login(&next, Some(message)));
        (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, seconds.to_string())], body).into_response()
    };
    const BUSY: &str = "로그인 요청이 몰려 있습니다. 잠시 뒤에 다시 시도해 주세요.";

    let Ok(place) = auth.queue.clone().try_acquire_owned() else { return refuse(5, BUSY) };
    // 세는 것이 검사보다 먼저다. 나중에 세면 동시에 보낸 것들이 전부 검사를 통과해 들어온다.
    let attempt = match auth.attempts.begin(ip, clock::epoch()) {
        Ok(a) => a,
        Err(Refusal::Busy) => return refuse(5, BUSY),
        Err(Refusal::Blocked { seconds }) => {
            let message = format!("여러 번 틀려서 잠시 막혔습니다. {}분 뒤에 다시 시도해 주세요.", seconds.div_ceil(60));
            return refuse(seconds, &message);
        }
    };
    let Ok(turn) = auth.checking.clone().acquire_owned().await else { return refuse(5, BUSY) };

    // 요청과 따로 끝까지 돈다. 접속을 끊어도 실패는 세어지고, 지연도 건너뛸 수 없다.
    let checking = auth.clone();
    let checked = tokio::spawn(async move {
        let (token, attempt, under_attack) = tokio::task::spawn_blocking(move || {
            // 자리는 검사하는 동안만 쥔다. 아래의 지연까지 쥐면 틀린 시도로 줄을 채울 수 있다.
            let (_place, _turn) = (place, turn);
            let auth = checking;
            if password::verify(&auth.cfg.hash, &password) {
                attempt.succeed();
                eprintln!("로그인: {ip}");
                return (Some(auth.sessions.issue(clock::epoch())), attempt, false);
            }
            let failure = attempt.fail(clock::epoch());
            eprintln!("로그인 실패: {ip}{}", if failure.blocked { " (차단)" } else { "" });
            if failure.alert {
                auth.notifier.send("로그인 실패가 한 시간에 100번을 넘었습니다. 누군가 비밀번호를 찾고 있을 수 있습니다.");
            }
            (None, attempt, failure.under_attack)
        })
        .await?;
        if token.is_none() {
            // `attempt`를 쥐고 있는 동안 같은 주소의 다음 시도는 거절된다.
            tokio::time::sleep(if under_attack { ATTACK_DELAY } else { FAIL_DELAY }).await;
        }
        drop(attempt);
        Ok::<_, tokio::task::JoinError>(token)
    })
    .await
    .and_then(|r| r);

    match checked {
        Ok(Some(token)) => (
            StatusCode::SEE_OTHER,
            [
                (header::LOCATION, next),
                (header::SET_COOKIE, auth.cookie(&token, auth.cfg.session.as_secs())),
            ],
        )
            .into_response(),
        Ok(None) => {
            (StatusCode::UNAUTHORIZED, Html(page::login(&next, Some("비밀번호가 틀렸습니다.")))).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn logout(State(auth): State<Arc<Auth>>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers).map(String::from) {
        let auth = auth.clone();
        tokio::task::spawn_blocking(move || auth.sessions.revoke(&token)).await.ok();
    }
    (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, "/login".to_string()), (header::SET_COOKIE, auth.cookie("", 0))],
    )
        .into_response()
}

/// `Cookie: a=1; cctv_session=deadbeef` 에서 값만.
fn session_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| k.trim() == COOKIE)
        .map(|(_, v)| v.trim())
}

fn form_field(form: &[u8], key: &str) -> Option<String> {
    form_urlencoded::parse(form).find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

/// 이 사이트 안의 경로만 돌려준다. 아니면 `/`.
///
/// 브라우저는 `//evil.com`과 `/\evil.com`을 외부 주소로 읽고, 주소 안의 탭과 줄바꿈은
/// 지우고 읽는다(`/<탭>/evil.com`). 그래서 눈에 보이는 ASCII만 받는다.
///
/// **리다이렉트 안전만 본다.** `"<>`는 통과하므로 HTML에 넣을 때는 이스케이프해야 한다.
fn safe_next(next: &str) -> &str {
    let ok = next.starts_with('/')
        && !next.starts_with("//")
        && next.bytes().all(|b| b.is_ascii_graphic() && b != b'\\');
    if ok { next } else { "/" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_our_cookie_among_others() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, "a=1; cctv_session=deadbeef; b=2".parse().unwrap());
        assert_eq!(session_token(&h), Some("deadbeef"));

        let mut h2 = HeaderMap::new();
        h2.insert(header::COOKIE, "other=x".parse().unwrap());
        assert_eq!(session_token(&h2), None);
        assert_eq!(session_token(&HeaderMap::new()), None);
    }

    #[test]
    fn rejects_open_redirects() {
        assert_eq!(safe_next("/cam1/20260709/index.m3u8"), "/cam1/20260709/index.m3u8");
        for bad in [
            "//evil.com", "/\\evil.com", "https://evil.com", "javascript:x", "", "/a\r\nSet-Cookie: x",
            "/\t/evil.com", "/a\\b", "/한글",
        ] {
            assert_eq!(safe_next(bad), "/", "{bad} 를 통과시켰다");
        }
    }

    /// `/"><script>`는 리다이렉트로는 안전한 경로라 통과한다. 화면에 넣을 때 막아야 한다.
    #[test]
    fn login_page_escapes_next() {
        let evil = "/\"><script>alert(1)</script>";
        assert_eq!(safe_next(evil), evil);
        let html = page::login(evil, None);
        assert!(!html.contains("<script>alert"), "스크립트가 살아있다: XSS");
        assert!(html.contains(r#"value="/&quot;&gt;"#), "따옴표가 속성을 탈출한다");
    }

    #[test]
    fn parses_form() {
        let b = b"next=%2Fcam1%2F&password=p%40ss+word";
        assert_eq!(form_field(b, "next").as_deref(), Some("/cam1/"));
        assert_eq!(form_field(b, "password").as_deref(), Some("p@ss word"));
        assert_eq!(form_field(b, "missing"), None);
    }
}
