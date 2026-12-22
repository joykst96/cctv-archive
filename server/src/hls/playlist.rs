//! 조각들을 모아 하루치 HLS 플레이리스트를 조립한다.
//!
//! 디스크의 조각은 600초/200MB지만, 플레이어에게는 `#EXT-X-BYTERANGE`로
//! 6초/2MB 프래그먼트를 보여준다. 저장 단위와 재생 단위를 분리한다.
//!
//! 길이는 `다음 키프레임 PCR − 현재 키프레임 PCR`이다. 조각 안의 `last − first`를 쓰면 안 된다.
//! 마지막 PCR 뒤에도 패킷이 이어져서 조각당 평균 0.04초(최대 0.55초)를 잃고,
//! 실측 하루 -8.9초가 누적된다.

use std::path::Path;

use super::{DayRecording, HlsOptions, MAX_PLAUSIBLE_TICKS};
use crate::media::ts::{
    segment_last_pcr, ticks_between, Keyframe, SegmentError, PCR_TICKS_PER_SEC,
};

/// 조각의 마지막 프래그먼트가 어디서 끝나는지. 다음 조각의 첫 키프레임 PCR이
/// 정답이지만, 재시작으로 PCR이 리셋됐거나 다음 조각이 없으면 조각 안에서 잰다.
fn tail_pcr(
    path: &Path,
    last_keyframe: &Keyframe,
    next_first_pcr: Option<u64>,
) -> Result<(u64, bool), SegmentError> {
    if let Some(next) = next_first_pcr {
        if ticks_between(last_keyframe.pcr, next) <= MAX_PLAUSIBLE_TICKS {
            return Ok((next, false));
        }
        // PCR이 뒤로 갔다. ffmpeg가 재시작했다 → 뒤에 불연속을 넣어야 한다.
        return Ok((segment_last_pcr(path)?, true));
    }
    // 하루의 마지막 조각. 다음이 없어서 물러서는 것이지 불연속이 아니다.
    Ok((segment_last_pcr(path)?, false))
}

pub fn build(opts: &HlsOptions, recording: &DayRecording) -> String {
    let DayRecording { dir, entries, skipped } = recording;
    let mut body = String::new();
    let mut max_ticks = 0u64;
    // 첫 프래그먼트와 불연속 직후에만 PDT를 박는다. 나머지는 플레이어가 EXTINF로 이어 계산한다.
    let mut need_pdt = true;

    for (i, e) in entries.iter().enumerate() {
        let last = e.keyframes.len() - 1;
        let next_first_pcr = entries.get(i + 1).and_then(|n| n.keyframes.first()).map(|k| k.pcr);

        // 녹화 중인 조각은 파일 끝을 쓰지 않으므로 끝 PCR도 필요 없다.
        let tail = (!e.growing)
            .then(|| tail_pcr(&dir.join(e.name.as_str()), &e.keyframes[last], next_first_pcr))
            .transpose();
        let tail = match tail {
            Ok(v) => v,
            Err(err) => {
                body.push_str(&format!("# SKIPPED {}: {err}\n", e.name));
                need_pdt = true;
                continue;
            }
        };

        if need_pdt {
            body.push_str(&format!(
                "#EXT-X-PROGRAM-DATE-TIME:{}\n",
                e.time().program_date_time(&opts.tz_offset)
            ));
            need_pdt = false;
        }

        let mut emit = |start: u64, end: u64, ticks: u64| {
            max_ticks = max_ticks.max(ticks);
            body.push_str(&format!(
                "#EXTINF:{:.6},\n#EXT-X-BYTERANGE:{}@{}\n{}\n",
                ticks as f64 / PCR_TICKS_PER_SEC as f64,
                end - start,
                start,
                e.name
            ));
        };

        // 프래그먼트 경계는 반드시 키프레임이다. P-프레임 중간부터 주면 복원할 그림이 없다.
        let mut a = 0;
        while a < last {
            let b = (a + opts.fragment_gops).min(last);
            emit(e.keyframes[a].offset, e.keyframes[b].offset,
                 ticks_between(e.keyframes[a].pcr, e.keyframes[b].pcr));
            a = b;
        }
        // 완성된 조각만 마지막 키프레임 이후의 꼬리 바이트까지 덮는다.
        if let Some((end_pcr, discontinuity_after)) = tail {
            emit(e.keyframes[last].offset, e.size,
                 ticks_between(e.keyframes[last].pcr, end_pcr));
            if discontinuity_after {
                body.push_str("#EXT-X-DISCONTINUITY\n");
                need_pdt = true;
            }
        }
    }

    let target = max_ticks.div_ceil(PCR_TICKS_PER_SEC);
    // BYTERANGE는 VERSION 4부터다.
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-PLAYLIST-TYPE:VOD\n");
    out.push_str(&format!("#EXT-X-TARGETDURATION:{target}\n"));
    out.push_str("#EXT-X-MEDIA-SEQUENCE:0\n");
    // `#EXT`로 시작하지 않는 `#` 줄은 규격상 플레이어가 무시한다(RFC 8216 §4.1).
    for s in skipped {
        out.push_str(&format!("# SKIPPED {s}\n"));
    }
    out.push_str(&body);
    out.push_str("#EXT-X-ENDLIST\n");
    out
}
