//! `Range` 헤더 해석.

#[derive(Debug, PartialEq)]
pub enum RangeRequest {
    /// 헤더가 없거나, 우리가 다루지 못하는 형식이다. 전체를 준다.
    /// RFC 9110 §14.2: 이해할 수 없는 Range는 **거절이 아니라 무시**해야 한다.
    /// 416으로 받아치면 중간 프록시나 다른 플레이어가 재생 자체를 못 한다.
    Ignore,
    /// 문법은 맞는데 시작점이 파일 밖이다. 416.
    Unsatisfiable,
    Bytes(u64, u64),
}

/// `Range: bytes=시작-끝` (끝은 포함). 접미 구간 `bytes=-N`도 받는다.
pub fn parse_range(value: &str, size: u64) -> RangeRequest {
    use RangeRequest::*;
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return Ignore;
    };
    if spec.contains(',') {
        return Ignore; // 다중 구간은 multipart 응답이 필요하다. 안 쓴다.
    }
    let Some((from, to)) = spec.split_once('-') else {
        return Ignore;
    };
    let (from, to) = (from.trim(), to.trim());

    if from.is_empty() {
        // `bytes=-500` = 마지막 500바이트
        let Ok(n) = to.parse::<u64>() else { return Ignore };
        if n == 0 || size == 0 {
            return Unsatisfiable;
        }
        return Bytes(size.saturating_sub(n), size - 1);
    }
    let Ok(start) = from.parse::<u64>() else { return Ignore };
    let end = match to {
        "" => size.wrapping_sub(1),
        s => match s.parse::<u64>() {
            Ok(v) => v,
            Err(_) => return Ignore,
        },
    };
    if size == 0 || start >= size {
        return Unsatisfiable;
    }
    // RFC 9110 §14.1.2: 끝이 파일을 넘으면 파일 끝으로 자른다.
    let end = end.min(size - 1);
    if start > end {
        return Unsatisfiable;
    }
    Bytes(start, end)
}

#[cfg(test)]
mod tests {
    use super::parse_range;
    use super::RangeRequest::*;

    #[test]
    fn parses_what_hls_js_sends() {
        assert_eq!(
            parse_range("bytes=2025700-4056663", 202_986_608),
            Bytes(2_025_700, 4_056_663)
        );
    }

    #[test]
    fn open_ended_range_runs_to_last_byte() {
        assert_eq!(parse_range("bytes=100-", 1000), Bytes(100, 999));
    }

    #[test]
    fn suffix_range_takes_last_n_bytes() {
        assert_eq!(parse_range("bytes=-500", 1000), Bytes(500, 999));
        assert_eq!(parse_range("bytes=-5000", 1000), Bytes(0, 999), "파일보다 길면 전체");
    }

    /// RFC 9110 §14.1.2 — 끝이 파일을 넘으면 자른다. 416이 아니다.
    #[test]
    fn clamps_end_past_eof() {
        assert_eq!(parse_range("bytes=0-1000", 1000), Bytes(0, 999));
        assert_eq!(parse_range("bytes=999-99999", 1000), Bytes(999, 999));
    }

    /// RFC 9110 §14.2 — 이해 못 하는 Range는 무시하고 전체를 준다.
    #[test]
    fn ignores_ranges_we_cannot_serve() {
        assert_eq!(parse_range("bytes=0-0,5-6", 1000), Ignore, "다중 구간");
        assert_eq!(parse_range("items=0-1", 1000), Ignore, "바이트 단위가 아님");
        assert_eq!(parse_range("bytes=abc-1", 1000), Ignore);
        assert_eq!(parse_range("bytes=1-abc", 1000), Ignore);
        assert_eq!(parse_range("nonsense", 1000), Ignore);
    }

    /// 시작점이 파일 밖일 때만 416.
    #[test]
    fn unsatisfiable_only_when_start_is_past_eof() {
        assert_eq!(parse_range("bytes=1000-1000", 1000), Unsatisfiable);
        assert_eq!(parse_range("bytes=500-499", 1000), Unsatisfiable, "역순");
        assert_eq!(parse_range("bytes=0-0", 0), Unsatisfiable, "빈 파일");
        assert_eq!(parse_range("bytes=-0", 1000), Unsatisfiable, "마지막 0바이트");
    }
}
