//! 타임라인에 그릴 하루치 공백 목록.

use super::{DayRecording, HlsOptions, MAX_PLAUSIBLE_TICKS};
use crate::library::{CamId, Day};
use crate::media::ts::{ticks_between, Keyframe, PCR_TICKS_PER_SEC};

/// 공백 하나.
struct Gap {
    /// 자정으로부터의 초
    from: f64,
    to: f64,
    /// `stall` = 카메라가 프레임을 안 보냈다. `restart` = ffmpeg가 죽었다 살아났다.
    kind: &'static str,
}

/// 하루치 공백 목록. m3u8은 41만 자라 클라이언트가 파싱하게 둘 수 없다.
///
/// 조각 안에서는 PCR로 재고(27MHz 정밀도), 조각을 넘을 때는 파일명을 기준으로 삼는다.
/// ffmpeg가 재시작하면 PCR이 0으로 돌아가 조각 사이를 이을 수 없기 때문이다.
pub fn build(opts: &HlsOptions, cam: &CamId, day: &Day, recording: &DayRecording) -> String {
    let entries = &recording.entries;
    let mut gaps: Vec<Gap> = Vec::new();
    let mut first = f64::MAX;
    let mut last = f64::MIN;

    for (i, e) in entries.iter().enumerate() {
        let anchor = e.time().seconds_of_day();
        let base = e.keyframes[0].pcr;
        let at = |k: &Keyframe| anchor + ticks_between(base, k.pcr) as f64 / PCR_TICKS_PER_SEC as f64;

        first = first.min(anchor);
        // 자정 경계는 00:00:00이 아니라 00:00:01이라(GOP 2초, clocktime 정렬),
        // 하루의 마지막 조각은 다음 날로 1~2초 넘어간다. 타임라인은 하루짜리다.
        last = last.max(at(e.last_keyframe()) + opts.gop_seconds).min(86_400.0);

        // 조각 안: 키프레임 간격이 벌어진 곳
        for (a, b) in e.keyframes.iter().zip(e.keyframes.iter().skip(1)) {
            let delta = ticks_between(a.pcr, b.pcr) as f64 / PCR_TICKS_PER_SEC as f64;
            if delta > opts.gap_min_seconds() {
                // 프레임이 어디서 끊겼는지는 알 수 없다. GOP 하나는 정상이므로 그 뒤부터 칠한다.
                gaps.push(Gap { from: at(a) + opts.gop_seconds, to: at(b), kind: "stall" });
            }
        }

        // 조각 사이
        let Some(next) = entries.get(i + 1) else { continue };
        let reset = ticks_between(e.last_keyframe().pcr, next.keyframes[0].pcr)
            > MAX_PLAUSIBLE_TICKS;
        let from = at(e.last_keyframe()) + opts.gop_seconds;
        let to = next.time().seconds_of_day();
        if reset {
            // 재시작은 공백 길이와 무관하게 표시한다. 파일명이 초 단위라 길이는 ±1초.
            gaps.push(Gap { from, to: to.max(from), kind: "restart" });
        } else if to - from > opts.gap_min_seconds() {
            gaps.push(Gap { from, to, kind: "stall" });
        }
    }

    let items: Vec<String> = gaps
        .iter()
        .map(|g| format!(r#"{{"from":{:.3},"to":{:.3},"kind":"{}"}}"#, g.from, g.to, g.kind))
        .collect();
    format!(
        r#"{{"cam":"{cam}","date":"{day}","utc_offset":{},"first":{:.3},"last":{:.3},"gaps":[{}]}}"#,
        opts.utc_offset_seconds(),
        first,
        last,
        items.join(",")
    )
}
