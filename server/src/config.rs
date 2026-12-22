//! 환경변수 설정. 값은 전부 기동 시 한 번 읽고 출력한다 —
//! 무인 운영에서 어떤 값으로 돌고 있는지 모르면 안 된다.

use std::path::PathBuf;
use std::time::Duration;

use crate::clock;
use crate::hls::HlsOptions;
use crate::library::Library;

pub struct Config {
    pub library: Library,
    pub hls: HlsOptions,
    pub bind: String,
    /// 아카이브 보존기간(일). `0`이면 순환삭제를 하지 않는다.
    /// 여기서 지우는 것은 **유일본**이다.
    pub retention_days: u32,
}

pub struct AuthConfig {
    /// argon2 PHC 문자열. `archive-server hash-password`로 만든다.
    pub hash: String,
    pub bind: String,
    pub session: Duration,
    /// TLS 뒤에 있을 때만 켠다. **평문 HTTP에서 켜면 쿠키가 아예 안 실린다.**
    pub cookie_secure: bool,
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

        Ok(Config {
            library: Library {
                record_root: PathBuf::from(parse("CCTV_RECORD_DIR", "record")),
                archive_root: PathBuf::from(parse("CCTV_ARCHIVE_DIR", "archive")),
            },
            hls: HlsOptions { tz_offset, gop_seconds, fragment_gops },
            bind: parse("CCTV_BIND", "0.0.0.0:8081"),
            retention_days,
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

impl AuthConfig {
    pub fn from_env() -> Result<Self, String> {
        // 파일이 우선이다. 환경변수는 `docker inspect`와 /proc/<pid>/environ 으로 샌다.
        // compose는 `.env`와 `env_file`의 `$`를 변수로 해석해 argon2 해시를 뭉갠다 — 파일이면 그럴 일이 없다.
        let hash = match std::env::var("CCTV_AUTH_HASH_FILE") {
            Ok(path) => std::fs::read_to_string(&path)
                .map_err(|e| format!("{path} 를 읽지 못했다: {e}"))?
                .trim()
                .to_string(),
            Err(_) => std::env::var("CCTV_AUTH_HASH").map_err(|_| {
                "CCTV_AUTH_HASH_FILE 도 CCTV_AUTH_HASH 도 없다. `scripts/set-password.sh` 실행"
            })?,
        };
        if !hash.starts_with("$argon2") {
            return Err("CCTV_AUTH_HASH가 argon2 해시가 아니다".into());
        }
        let hours: u64 = std::env::var("CCTV_SESSION_HOURS")
            .unwrap_or_else(|_| "168".into())
            .parse()
            .map_err(|_| "CCTV_SESSION_HOURS는 정수여야 한다")?;
        Ok(AuthConfig {
            hash,
            bind: std::env::var("CCTV_AUTH_BIND").unwrap_or_else(|_| "0.0.0.0:8090".into()),
            session: Duration::from_secs(hours * 3600),
            cookie_secure: std::env::var("CCTV_COOKIE_SECURE").as_deref() == Ok("1"),
        })
    }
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
