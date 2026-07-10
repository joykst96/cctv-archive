//! 인증 서비스. Caddy의 `forward_auth`가 **모든 요청마다** `/verify`를 부른다.
//!
//! **리다이렉트는 인증이 아니다.** 로그인 후 조회 서버로 보내는 것만으로는 아무것도 막지 못한다 —
//! `/cam1/20260709/seg_20260709_154231.ts` 를 직접 치면 그만이다. 파일명 규칙은 규칙적이고,
//! m3u8을 한 번 받으면 전부 드러난다. 그래서 조회 서버는 호스트 포트를 갖지 않고
//! Caddy만이 유일한 입구다.
//!
//! 세션은 메모리에만 있다. 재시작하면 전원 로그아웃된다. 무인 서버에서 그 편이 안전하다.

use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;

const COOKIE: &str = "cctv_session";

/// 로그인 실패 시 기본 지연. 온라인 브루트포스를 초당 1회 이하로 묶는다.
const FAIL_DELAY: Duration = Duration::from_secs(1);

/// 연속 실패가 이 횟수에 이르면 지연을 키운다.
const LOCK_THRESHOLD: u32 = 3;

/// 문턱을 넘은 뒤의 지연. 성공하면 카운터가 0으로 돌아간다.
/// 지연은 **실패한 응답에만** 걸린다 — 올바른 비밀번호는 즉시 통과하므로
/// 공격자가 아무리 틀려도 정상 로그인은 느려지지 않는다.
const LOCK_DELAY: Duration = Duration::from_secs(10);

pub struct AuthConfig {
    /// argon2 PHC 문자열. `archive-server hash-password`로 만든다.
    pub hash: String,
    pub bind: String,
    pub session: Duration,
    /// TLS 뒤에 있을 때만 켠다. **평문 HTTP에서 켜면 쿠키가 아예 안 실린다.**
    pub cookie_secure: bool,
}

struct Sessions {
    /// 토큰 → 만료 시각. 토큰은 256비트 난수라 추측할 수 없다.
    live: Mutex<HashMap<String, Instant>>,
    /// 연속 로그인 실패 횟수. 성공 시 0으로 리셋.
    failures: AtomicU32,
    cfg: AuthConfig,
}

fn urandom(n: usize) -> std::io::Result<Vec<u8>> {
    // `std::fs::read`는 파일 끝까지 읽으려 한다. /dev/urandom은 끝이 없다.
    let mut buf = vec![0u8; n];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let salt = urandom(16).map_err(|e| e.to_string())?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| e.to_string())?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

fn verify_password(hash: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false; // 해시가 깨졌으면 아무도 못 들어온다. 조용히 통과시키지 않는다.
    };
    Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok()
}

/// `Cookie: a=1; cctv_session=deadbeef` 에서 값만.
fn session_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| k.trim() == COOKIE)
        .map(|(_, v)| v.trim().to_string())
}

/// 열린 리다이렉트를 막는다. `//evil.com`과 `/\evil.com`을 브라우저는 외부 주소로 읽는다.
///
/// **이 함수는 리다이렉트 안전만 본다. HTML 안전은 보지 않는다** — `"<>`를 통과시킨다.
/// 반사되는 곳(로그인 폼의 value 속성)에서는 반드시 `html_escape`를 거쳐야 한다.
pub fn safe_next(next: &str) -> String {
    let ok = next.starts_with('/')
        && !next.starts_with("//")
        && !next.starts_with("/\\")
        && !next.contains(['\r', '\n']);
    if ok { next.to_string() } else { "/".to_string() }
}

/// HTML 속성/본문에 값을 넣기 전. `safe_next`가 `"<>`를 통과시키므로 반드시 필요하다.
/// (`/login?next=/"><script>…` 가 로그인 폼에 반사되던 XSS를 막는다)
pub fn html_escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#x27;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                Ok(v) => {
                    out.push(v);
                    i += 3;
                }
                Err(_) => {
                    out.push(b[i]);
                    i += 1;
                }
            },
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `a=1&b=2` 한 줄 파서. serde를 끌어오지 않는다.
pub fn form_field(body: &str, key: &str) -> Option<String> {
    body.split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| urldecode(k) == key)
        .map(|(_, v)| urldecode(v))
}

fn query_field(uri: &Uri, key: &str) -> Option<String> {
    form_field(uri.query()?, key)
}

impl Sessions {
    fn valid(&self, headers: &HeaderMap) -> bool {
        let Some(token) = session_token(headers) else {
            return false;
        };
        let mut live = self.live.lock().unwrap();
        live.retain(|_, exp| *exp > Instant::now());
        live.contains_key(&token)
    }

    fn issue(&self) -> std::io::Result<String> {
        let token = hex(&urandom(32)?);
        self.live
            .lock()
            .unwrap()
            .insert(token.clone(), Instant::now() + self.cfg.session);
        Ok(token)
    }

    fn cookie(&self, token: &str, max_age: i64) -> String {
        let secure = if self.cfg.cookie_secure { "; Secure" } else { "" };
        // HttpOnly: JS가 못 읽는다. SameSite=Lax: 외부 사이트의 요청에 안 실린다.
        format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
    }
}

/// GET /verify — Caddy가 **요청마다** 부른다. 통과면 204.
/// 아니면 로그인 페이지로 보낸다 — 원래 가려던 곳을 기억해서.
async fn verify(State(s): State<Arc<Sessions>>, headers: HeaderMap) -> Response {
    if s.valid(&headers) {
        return StatusCode::NO_CONTENT.into_response();
    }
    let next = headers
        .get("X-Forwarded-Uri")
        .and_then(|v| v.to_str().ok())
        .map(safe_next)
        .unwrap_or_else(|| "/".into());
    (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, format!("/login?next={}", urlencode(&next)))],
    )
        .into_response()
}

async fn login_page(uri: Uri) -> Html<String> {
    let next = query_field(&uri, "next").map(|n| safe_next(&n)).unwrap_or_else(|| "/".into());
    Html(page(&next, None))
}

async fn login_submit(State(s): State<Arc<Sessions>>, body: Bytes) -> Response {
    let body = String::from_utf8_lossy(&body);
    let next = form_field(&body, "next").map(|n| safe_next(&n)).unwrap_or_else(|| "/".into());
    let password = form_field(&body, "password").unwrap_or_default();

    if !verify_password(&s.cfg.hash, &password) {
        // 연속 실패가 문턱을 넘으면 10초로 키운다. 실패한 응답만 늦춘다.
        let n = s.failures.fetch_add(1, Ordering::Relaxed) + 1;
        let delay = if n >= LOCK_THRESHOLD { LOCK_DELAY } else { FAIL_DELAY };
        tokio::time::sleep(delay).await;
        return (StatusCode::UNAUTHORIZED, Html(page(&next, Some("비밀번호가 틀렸습니다.")))).into_response();
    }
    s.failures.store(0, Ordering::Relaxed); // 성공하면 카운터를 비운다
    let Ok(token) = s.issue() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "토큰을 만들지 못했다").into_response();
    };
    let max_age = s.cfg.session.as_secs() as i64;
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, next),
            (header::SET_COOKIE, s.cookie(&token, max_age)),
        ],
    )
        .into_response()
}

async fn logout(State(s): State<Arc<Sessions>>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers) {
        s.live.lock().unwrap().remove(&token);
    }
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, "/login".to_string()),
            (header::SET_COOKIE, s.cookie("", 0)),
        ],
    )
        .into_response()
}

fn page(next: &str, error: Option<&str>) -> String {
    // next는 URL이지만 여기서는 HTML 속성값이다. safe_next가 `"<>`를 통과시키므로 반드시 이스케이프.
    let next = html_escape(next);
    // error는 지금 고정 문자열뿐이지만, 값이 바뀌어도 안전하도록 함께 이스케이프.
    let err = error
        .map(|e| format!(r#"<p class="err">{}</p>"#, html_escape(e)))
        .unwrap_or_default();
    format!(
        r##"<!doctype html><html lang="ko"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>로그인 — CCTV 아카이브</title>
<link rel="stylesheet" href="/tokens.css"><link rel="stylesheet" href="/components.css">
<style>
  *,*::before,*::after{{box-sizing:border-box}}
  body{{margin:0;min-height:100dvh;display:grid;place-items:center;
       background:var(--bg);color:var(--text);font:var(--font-sans);padding:var(--space-16)}}
  form{{width:100%;max-width:22rem;display:grid;gap:var(--space-12)}}
  h1{{margin:0 0 var(--space-8);font-size:var(--fs-title)}}
  .input{{width:100%;height:2.75rem}}
  .btn{{width:100%;height:2.75rem;justify-content:center}}
  .err{{margin:0;color:var(--err);font-size:var(--fs-body)}}
</style>
<form method="post" action="/login">
  <h1>CCTV 아카이브</h1>
  {err}
  <input type="hidden" name="next" value="{next}">
  <label class="field">
    <span class="label">비밀번호</span>
    <input class="input" type="password" name="password" autocomplete="current-password" autofocus required>
  </label>
  <button class="btn btn-accent" type="submit">로그인</button>
</form>
"##
    )
}

/// **런타임을 새로 만들지 않는다.** main이 이미 `#[tokio::main]`이라
/// 런타임 안에서 런타임을 만들면 패닉한다.
pub async fn serve(cfg: AuthConfig) -> std::io::Result<()> {
    let bind = cfg.bind.clone();
    let state = Arc::new(Sessions {
        live: Mutex::new(HashMap::new()),
        failures: AtomicU32::new(0),
        cfg,
    });
    let app = Router::new()
        .route("/verify", get(verify))
        .route("/login", get(login_page).post(login_submit))
        // POST만 받는다. GET이면 <img src="/logout">만으로 남을 로그아웃시킬 수 있다.
        .route("/logout", post(logout))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&bind).await?;
    eprintln!("인증 서비스 http://{bind}/ (verify, login, logout)");
    axum::serve(listener, app).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_then_verify() {
        let h = hash_password("올바른 말 네 개").unwrap();
        assert!(h.starts_with("$argon2"));
        assert!(verify_password(&h, "올바른 말 네 개"));
        assert!(!verify_password(&h, "틀린 비밀번호"));
    }

    /// 같은 비밀번호라도 소금이 달라 해시가 다르다. 아니면 레인보우 테이블이 통한다.
    #[test]
    fn salt_is_random() {
        assert_ne!(hash_password("같은 것").unwrap(), hash_password("같은 것").unwrap());
    }

    /// 해시가 깨졌을 때 **아무나 통과시키면** 안 된다.
    #[test]
    fn broken_hash_rejects_everyone() {
        for bad in ["", "not-a-hash", "$argon2id$v=19$garbage"] {
            assert!(!verify_password(bad, "anything"), "{bad}");
            assert!(!verify_password(bad, ""), "{bad}");
        }
    }

    #[test]
    fn reads_our_cookie_among_others() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, "a=1; cctv_session=deadbeef; b=2".parse().unwrap());
        assert_eq!(session_token(&h).as_deref(), Some("deadbeef"));

        let mut h2 = HeaderMap::new();
        h2.insert(header::COOKIE, "other=x".parse().unwrap());
        assert_eq!(session_token(&h2), None);
        assert_eq!(session_token(&HeaderMap::new()), None);
    }

    /// 열린 리다이렉트. `//evil.com`을 브라우저는 `https://evil.com`으로 읽는다.
    #[test]
    fn rejects_open_redirects() {
        assert_eq!(safe_next("/cam1/20260709/index.m3u8"), "/cam1/20260709/index.m3u8");
        for bad in ["//evil.com", "/\\evil.com", "https://evil.com", "javascript:x", "/a\r\nSet-Cookie: x"] {
            assert_eq!(safe_next(bad), "/", "{bad} 를 통과시켰다");
        }
    }

    /// 반사 XSS. `/"><script>` 는 safe_next를 통과하지만(리다이렉트로는 안전한 경로),
    /// value 속성에 그대로 넣으면 속성을 탈출한다. page()가 이스케이프해야 한다.
    #[test]
    fn login_page_escapes_next() {
        let evil = "/\"><script>alert(1)</script>";
        assert_eq!(safe_next(evil), evil, "safe_next는 이걸 통과시킨다 — 그래서 이스케이프가 필요");
        let html = page(evil, None);
        assert!(!html.contains("<script>alert"), "스크립트가 살아있다: XSS");
        assert!(html.contains("&lt;script&gt;"), "이스케이프되지 않았다");
        assert!(html.contains(r#"value="/&quot;&gt;"#), "따옴표가 속성을 탈출한다");
    }

    #[test]
    fn html_escape_covers_all_metachars() {
        assert_eq!(html_escape(r#"<>&"'"#), "&lt;&gt;&amp;&quot;&#x27;");
        assert_eq!(html_escape("/cam1/x"), "/cam1/x");
    }

    #[test]
    fn parses_form_and_query() {
        let b = "next=%2Fcam1%2F&password=p%40ss+word";
        assert_eq!(form_field(b, "next").as_deref(), Some("/cam1/"));
        assert_eq!(form_field(b, "password").as_deref(), Some("p@ss word"));
        assert_eq!(form_field(b, "missing"), None);
    }

    /// 지연 선택 규칙. 실제로 재우지 않고 임계 계산만 본다.
    #[test]
    fn delay_escalates_after_threshold() {
        let pick = |n: u32| if n >= LOCK_THRESHOLD { LOCK_DELAY } else { FAIL_DELAY };
        assert_eq!(pick(1), FAIL_DELAY);
        assert_eq!(pick(2), FAIL_DELAY);
        assert_eq!(pick(3), LOCK_DELAY, "3번째부터 10초");
        assert_eq!(pick(9), LOCK_DELAY);
        assert!(LOCK_DELAY > FAIL_DELAY);
    }

    #[test]
    fn token_is_256_bits_of_hex() {
        let t = hex(&urandom(32).unwrap());
        assert_eq!(t.len(), 64);
        assert_ne!(t, hex(&urandom(32).unwrap()));
    }
}
