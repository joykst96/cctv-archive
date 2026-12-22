//! 환경변수 설정. 값은 전부 기동 시 한 번 읽고 출력한다 —
//! 무인 운영에서 어떤 값으로 돌고 있는지 모르면 안 된다.

use std::path::PathBuf;
use std::time::Duration;

use axum::http::HeaderName;

use crate::clock;
use crate::hls::HlsOptions;
use crate::library::Library;
use crate::notify;

pub struct Config {
    pub library: Library,
    pub hls: HlsOptions,
    pub bind: String,
    /// 아카이브 보존기간(일). `0`이면 순환삭제를 하지 않는다.
    /// 여기서 지우는 것은 **유일본**이다.
    pub retention_days: u32,
    /// 아카이브 뿌리에 있어야 하는 파일 이름. 없으면 이관하지 않는다.
    pub archive_marker: Option<String>,
    /// 이만큼 조각이 자라지 않으면 녹화가 멈춘 것으로 본다(분). `0`이면 보지 않는다.
    pub stall_minutes: u64,
}

pub struct AuthConfig {
    /// argon2 PHC 문자열. `archive-server hash-password`로 만든다.
    pub hash: String,
    pub session: Duration,
    /// TLS 뒤에 있을 때만 켠다. **평문 HTTP에서 켜면 쿠키가 아예 안 실린다.**
    pub cookie_secure: bool,
    /// 앞단이 접속자 주소를 적어 주는 헤더. 없으면 접속한 소켓의 주소를 쓴다.
    pub client_ip_header: Option<HeaderName>,
    /// 세션과 로그인 차단을 남기는 곳.
    pub state_dir: PathBuf,
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

/// `+09:00` / `-05:30` 형태만 받는다.
fn valid_tz_offset(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 6
        && (b[0] == b'+' || b[0] == b'-')
        && b[3] == b':'
        && b[1..3].iter().chain(&b[4..6]).all(u8::is_ascii_digit)
        && s[1..3].parse::<u8>().is_ok_and(|h| h <= 14)
        && s[4..6].parse::<u8>().is_ok_and(|m| m < 60)
}

/// 시스템 TZ에서 오프셋을 얻는다. 컨테이너에 `TZ=Asia/Seoul`을 주면 자동으로 맞는다.
/// `date +%z`는 `+0900`을 주므로 콜론을 끼운다.
fn system_tz_offset() -> Option<String> {
    let raw = clock::utc_offset()?;
    if raw.len() != 5 || !raw.is_ascii() {
        return None;
    }
    let with_colon = format!("{}:{}", &raw[..3], &raw[3..]);
    valid_tz_offset(&with_colon).then_some(with_colon)
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let tz_offset = match env("CCTV_TZ_OFFSET") {
            Some(v) => {
                if !valid_tz_offset(&v) {
                    return Err(format!("CCTV_TZ_OFFSET이 ±HH:MM 형식이 아니다: {v}"));
                }
                v
            }
            None => system_tz_offset()
                .ok_or("시스템 TZ 오프셋을 읽지 못했다. CCTV_TZ_OFFSET을 지정할 것")?,
        };

        let parse = |key: &str, default: &str| -> String { env(key).unwrap_or_else(|| default.into()) };

        let gop_seconds: f64 = parse("CCTV_GOP_SECONDS", "2.0")
            .parse()
            .map_err(|_| "CCTV_GOP_SECONDS는 숫자여야 한다")?;
        if !(gop_seconds > 0.0 && gop_seconds < 60.0) {
            return Err(format!("CCTV_GOP_SECONDS가 이상하다: {gop_seconds}"));
        }
        let fragment_gops: usize = parse("CCTV_FRAGMENT_GOPS", "3")
            .parse()
            .map_err(|_| "CCTV_FRAGMENT_GOPS는 정수여야 한다")?;
        if fragment_gops == 0 {
            return Err("CCTV_FRAGMENT_GOPS는 1 이상이어야 한다".into());
        }

        let retention_days: u32 = parse("CCTV_RETENTION_DAYS", "60")
            .parse()
            .map_err(|_| "CCTV_RETENTION_DAYS는 정수여야 한다")?;
        if retention_days > 0 && retention_days < 2 {
            return Err("CCTV_RETENTION_DAYS가 1이면 어제 것이 곧장 지워진다. 최소 2".into());
        }

        let archive_marker = env("CCTV_ARCHIVE_MARKER");
        if archive_marker.as_ref().is_some_and(|m| m.contains(['/', '\\'])) {
            return Err("CCTV_ARCHIVE_MARKER는 경로가 아니라 파일 이름이어야 한다".into());
        }
        let stall_minutes: u64 = parse("CCTV_STALL_MINUTES", "5")
            .parse()
            .map_err(|_| "CCTV_STALL_MINUTES는 정수여야 한다")?;

        Ok(Config {
            library: Library {
                record_root: PathBuf::from(parse("CCTV_RECORD_DIR", "record")),
                archive_root: PathBuf::from(parse("CCTV_ARCHIVE_DIR", "archive")),
            },
            hls: HlsOptions { tz_offset, gop_seconds, fragment_gops },
            bind: parse("CCTV_BIND", "127.0.0.1:8081"),
            retention_days,
            archive_marker,
            stall_minutes,
        })
    }

    pub fn describe(&self) -> String {
        let (library, hls) = (&self.library, &self.hls);
        format!(
            "record={} archive={}{} bind={} tz={} gop={}초 fragment={}GOP({}초) 보존={}일",
            library.record_root.display(),
            library.archive_root.display(),
            if library.archive_root.is_dir() { "" } else { "(없음)" },
            self.bind,
            hls.tz_offset,
            hls.gop_seconds,
            hls.fragment_gops,
            hls.gop_seconds * hls.fragment_gops as f64,
            self.retention_days,
        )
    }
}

pub fn state_dir() -> PathBuf {
    PathBuf::from(env("CCTV_STATE_DIR").unwrap_or_else(|| "state".into()))
}

/// 비밀은 파일로만 받는다. 환경변수는 `docker inspect`와 /proc/<pid>/environ 으로 새고,
/// compose는 `$`를 변수로 해석해 argon2 해시를 뭉갠다.
fn read_secret(path: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path} 를 읽지 못했다: {e}"))?;
    Ok(text.trim().to_string())
}

impl AuthConfig {
    pub fn from_env() -> Result<Self, String> {
        let path = env("CCTV_AUTH_HASH_FILE").unwrap_or_else(|| "secrets/auth_hash".into());
        let hash = read_secret(&path)
            .map_err(|e| format!("{e}\n비밀번호를 정하지 않으면 서버를 띄우지 않는다. scripts/set-password.sh 실행"))?;
        if !hash.starts_with("$argon2") {
            return Err(format!("{path} 의 내용이 argon2 해시가 아니다"));
        }
        let hours: u64 = env("CCTV_SESSION_HOURS")
            .unwrap_or_else(|| "720".into())
            .parse()
            .ok()
            .filter(|h| (1..=8760).contains(h))
            .ok_or("CCTV_SESSION_HOURS는 1에서 8760 사이의 정수여야 한다")?;
        let cookie_secure = match env("CCTV_COOKIE_SECURE").as_deref() {
            None | Some("0") => false,
            Some("1") => true,
            Some(other) => return Err(format!("CCTV_COOKIE_SECURE는 0 또는 1이어야 한다: {other}")),
        };
        let client_ip_header = env("CCTV_CLIENT_IP_HEADER")
            .map(|h| h.parse().map_err(|_| format!("CCTV_CLIENT_IP_HEADER가 헤더 이름이 아니다: {h}")))
            .transpose()?;
        Ok(AuthConfig {
            hash,
            session: Duration::from_secs(hours * 3600),
            cookie_secure,
            client_ip_header,
            state_dir: state_dir(),
        })
    }

    pub fn describe(&self) -> String {
        format!(
            "세션={}시간 Secure쿠키={} 접속자주소={}",
            self.session.as_secs() / 3600,
            if self.cookie_secure { "켬" } else { "끔" },
            self.client_ip_header.as_ref().map_or("소켓", |h| h.as_str()),
        )
    }
}

/// 알림을 보낼 곳. 정하지 않으면 로그에만 남긴다.
pub fn notify_target() -> Result<Option<notify::Target>, String> {
    let Some(path) = env("CCTV_NOTIFY_URL_FILE") else { return Ok(None) };
    let url = read_secret(&path)?;
    let looks_right = (url.starts_with("https://") || url.starts_with("http://"))
        && url.bytes().all(|b| b.is_ascii_graphic());
    if !looks_right {
        return Err(format!("{path} 의 내용이 주소가 아니다"));
    }
    Ok(Some(notify::Target { url, json_key: env("CCTV_NOTIFY_JSON_KEY") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_real_offsets() {
        for s in ["+09:00", "-05:00", "+05:30", "+14:00", "-00:00"] {
            assert!(valid_tz_offset(s), "{s}");
        }
    }

    #[test]
    fn rejects_malformed_offsets() {
        for s in ["+0900", "09:00", "+9:00", "+09:60", "+15:00", "", "+09:0a", "Asia/Seoul"] {
            assert!(!valid_tz_offset(s), "{s} 를 받아들였다");
        }
    }
}
