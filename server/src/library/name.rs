//! `seg_YYYYMMDD_HHMMSS.ts` 파일명 파싱.
//!
//! 파일명은 절대 벽시계 시각의 **유일한 출처**다. PCR은 프로세스 시작부터의
//! 상대 카운터라 epoch 정보를 담지 않는다.

use super::Day;

/// 문법을 통과한 조각 파일명. 사전순이 곧 시간순이다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SegmentName {
    text: String,
    time: SegmentTime,
}

impl SegmentName {
    pub fn parse(name: &str) -> Option<Self> {
        let time = parse_segment_name(name)?;
        Some(SegmentName { text: name.to_string(), time })
    }
    pub fn as_str(&self) -> &str {
        &self.text
    }
    pub fn time(&self) -> &SegmentTime {
        &self.time
    }
    /// 파일명의 날짜. **조각 내용의 날짜와 다를 수 있다** — 23:50 조각은 다음 날 1~2초를 담는다.
    pub fn day(&self) -> Day {
        Day::parse(&self.text[4..12]).expect("이름 문법이 숫자 8자리를 보장한다")
    }
}

impl std::fmt::Display for SegmentName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SegmentTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

fn two_digits(b: &[u8]) -> Option<u8> {
    let hi = (b[0] as char).to_digit(10)? as u8;
    let lo = (b[1] as char).to_digit(10)? as u8;
    Some(hi * 10 + lo)
}

/// 엄격하게 판정한다. `.tmp`, `.m3u8`, 자릿수가 다른 이름은 전부 거절한다 —
/// 녹화 디렉터리에 우리가 만들지 않은 파일이 섞여도 조용히 삼키면 안 된다.
fn parse_segment_name(name: &str) -> Option<SegmentTime> {
    let b = name.as_bytes();
    if b.len() != 22 || !name.starts_with("seg_") || !name.ends_with(".ts") {
        return None;
    }
    if b[12] != b'_' {
        return None;
    }
    let year = two_digits(&b[4..6])? as u16 * 100 + two_digits(&b[6..8])? as u16;
    let time = SegmentTime {
        year,
        month: two_digits(&b[8..10])?,
        day: two_digits(&b[10..12])?,
        hour: two_digits(&b[13..15])?,
        minute: two_digits(&b[15..17])?,
        second: two_digits(&b[17..19])?,
    };
    let ok = (1..=12).contains(&time.month)
        && (1..=31).contains(&time.day)
        && time.hour <= 23
        && time.minute <= 59
        && time.second <= 59;
    ok.then_some(time)
}

impl SegmentTime {
    /// 자정으로부터의 초. 파일명이 초 단위라 오차 최대 1초.
    pub fn seconds_of_day(&self) -> f64 {
        self.hour as f64 * 3600.0 + self.minute as f64 * 60.0 + self.second as f64
    }

    /// `#EXT-X-PROGRAM-DATE-TIME` 값. RFC 8216은 ISO 8601을 요구한다.
    ///
    /// 파일명은 초 단위로 잘려 있어 실제 시작보다 최대 1초 이르다. 그래서 PDT는
    /// 하루의 첫 조각과 불연속 직후에만 박고, 나머지는 플레이어가 EXTINF로 잇게 한다.
    /// 조각마다 박으면 그 값들이 EXTINF 합계와 어긋난다.
    ///
    /// `tz_offset`은 녹화 컨테이너의 TZ와 같아야 한다 (`HlsOptions::tz_offset`).
    pub fn program_date_time(&self, tz_offset: &str) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.000{}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, tz_offset
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_segment_name() {
        let t = parse_segment_name("seg_20260710_030001.ts").unwrap();
        assert_eq!(
            t,
            SegmentTime { year: 2026, month: 7, day: 10, hour: 3, minute: 0, second: 1 }
        );
    }

    #[test]
    fn formats_program_date_time() {
        let t = parse_segment_name("seg_20260710_030001.ts").unwrap();
        assert_eq!(t.program_date_time("+09:00"), "2026-07-10T03:00:01.000+09:00");
    }

    /// 자정 직후 조각. 인수인계 §2 — 경계는 00:00:00이 아니라 00:00:01이다.
    #[test]
    fn formats_midnight_segment() {
        let t = parse_segment_name("seg_20260710_000001.ts").unwrap();
        assert_eq!(t.program_date_time("+09:00"), "2026-07-10T00:00:01.000+09:00");
    }

    /// 오프셋이 무시되면 다른 시간대의 사용자가 조용히 9시간 밀린 타임라인을 본다.
    #[test]
    fn program_date_time_uses_given_offset() {
        let t = parse_segment_name("seg_20260710_030001.ts").unwrap();
        assert_eq!(t.program_date_time("-05:00"), "2026-07-10T03:00:01.000-05:00");
    }

    #[test]
    fn segment_times_sort_chronologically() {
        let mut v = ["seg_20260710_000001.ts", "seg_20260709_235001.ts"]
            .map(|n| parse_segment_name(n).unwrap());
        v.sort();
        assert_eq!(v[0].day, 9);
    }

    #[test]
    fn rejects_non_segment_files() {
        for name in [
            "index.m3u8",
            "seg_20260710_030001.ts.tmp", // 이관 중 임시 파일
            "seg_20260710_030001.TS",     // 확장자 대문자
            "seg_2026071_030001.ts",      // 날짜 7자리
            "seg_20260710-030001.ts",     // 구분자 다름
            "seg_2026o710_030001.ts",     // 숫자 아닌 문자
            ".seg_20260710_030001.ts",
            "../../etc/passwd",
        ] {
            assert_eq!(parse_segment_name(name), None, "{name} 을 받아들였다");
        }
    }

    /// 범위를 안 보면 쓰레기 시각이 PDT로 흘러 들어간다.
    #[test]
    fn rejects_impossible_dates() {
        for name in [
            "seg_20261310_030001.ts", // 13월
            "seg_20260700_030001.ts", // 0일
            "seg_20260710_240001.ts", // 24시
            "seg_20260710_036001.ts", // 60분
            "seg_20260710_030060.ts", // 60초
        ] {
            assert_eq!(parse_segment_name(name), None, "{name} 을 받아들였다");
        }
    }
}
