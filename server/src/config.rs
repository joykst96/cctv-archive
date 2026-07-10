//! 환경변수 설정. 값은 전부 기동 시 한 번 읽고 출력한다 —
//! 무인 운영에서 어떤 값으로 돌고 있는지 모르면 안 된다.

use std::path::PathBuf;

pub struct Config {
    /// `record/{cam}/seg_*.ts`가 있는 뿌리 디렉터리. 오늘 녹화가 여기 쌓인다.
    pub record_root: PathBuf,
    /// `archive/{cam}/{YYYYMMDD}/seg_*.ts`. 이관된 과거 날짜.
    ///
    /// 없어도 된다(아직 이관 전). 조회 서버는 **로컬을 먼저 보고 없으면 여기를 본다** —
    /// 이관 도중(복사됐지만 로컬이 아직 있는 상태)에도 온전한 쪽이 이긴다.
    pub archive_root: PathBuf,
    pub bind: String,
    /// `#EXT-X-PROGRAM-DATE-TIME`에 붙는 오프셋. `±HH:MM`.
    ///
    /// **녹화 컨테이너의 `TZ`와 반드시 같아야 한다.** 파일명은 `-strftime 1`이 만든
    /// 로컬시각이고 epoch 정보가 없다. 여기가 틀리면 모든 PDT가 통째로 밀리는데
    /// 재생은 멀쩡해 보인다. 서머타임이 있는 지역에서는 이 고정값이 성립하지 않는다.
    pub tz_offset: String,
    /// 카메라의 키프레임 간격(초). 프래그먼트 경계와 공백 판정의 기준.
    pub gop_seconds: f64,
    /// 프래그먼트 하나에 넣을 GOP 수. 2초 GOP × 3 = 6초 프래그먼트.
    pub fragment_gops: usize,
    /// 아카이브 보존기간(일). `0`이면 순환삭제를 하지 않는다.
    /// 여기서 지우는 것은 **유일본**이다. 실측 46GB/일, NAS 3.6TB → 78일까지 가능.
    pub retention_days: u32,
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
    let out = std::process::Command::new("date").arg("+%z").output().ok()?;
    let raw = String::from_utf8(out.stdout).ok()?;
    let raw = raw.trim();
    if raw.len() != 5 {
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
            record_root: PathBuf::from(parse("CCTV_RECORD_DIR", "record")),
            archive_root: PathBuf::from(parse("CCTV_ARCHIVE_DIR", "archive")),
            bind: parse("CCTV_BIND", "0.0.0.0:8081"),
            tz_offset,
            gop_seconds,
            fragment_gops,
            retention_days,
        })
    }

    /// 키프레임 간격이 이보다 벌어지면 영상이 안 들어온 것으로 본다.
    /// GOP 하나는 정상이므로 거기에 1초 여유를 둔다.
    /// (실측: 정상 간격의 99.3%가 GOP ±1%, 지터가 최대 GOP+0.75초)
    pub fn gap_min_seconds(&self) -> f64 {
        self.gop_seconds + 1.0
    }

    pub fn describe(&self) -> String {
        format!(
            "record={} archive={}{} bind={} tz={} gop={}초 fragment={}GOP({}초) 보존={}일",
            self.record_root.display(),
            self.archive_root.display(),
            if self.archive_root.is_dir() { "" } else { "(없음)" },
            self.bind,
            self.tz_offset,
            self.gop_seconds,
            self.fragment_gops,
            self.gop_seconds * self.fragment_gops as f64,
            self.retention_days,
        )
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
