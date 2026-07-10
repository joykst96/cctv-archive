//! 조각들을 모아 하루치 HLS 플레이리스트를 조립한다.
//!
//! 디스크의 조각은 600초/200MB지만, 플레이어에게는 `#EXT-X-BYTERANGE`로
//! 6초/2MB 프래그먼트를 보여준다. 저장 단위와 재생 단위를 분리한다.

use std::io;
use std::path::Path;

use crate::config::Config;
use crate::index;
use crate::name::{parse_segment_name, SegmentTime};
use crate::ts::{segment_last_pcr, ticks_between, Keyframe, SegmentError, PCR_TICKS_PER_SEC};

/// 조각 하나가 이보다 길 수는 없다(-segment_time 600). 두 PCR의 차이가 이를 넘으면
/// 같은 ffmpeg 실행에서 나온 값이 아니라는 뜻 — 재시작으로 PCR이 0으로 리셋됐다.
const MAX_PLAUSIBLE_TICKS: u64 = 3600 * PCR_TICKS_PER_SEC;

pub struct Entry {
    name: String,
    time: SegmentTime,
    size: u64,
    keyframes: Vec<Keyframe>,
    /// ffmpeg가 지금 이 파일에 쓰고 있다. 마지막 키프레임 뒤의 GOP는 아직 미완성이고,
    /// EOF는 읽는 순간 이미 옛날 값이다. 마지막 키프레임에서 끊는다.
    growing: bool,
}

/// 하루치 조각을 모으고 각 조각의 키프레임 인덱스를 최신으로 만든다.
///
/// 완성된 조각은 사이드카를 읽고 곧장 돌아온다. 녹화 중인 조각만 늘어난 부분을 훑는다.
/// 읽지 못한 조각은 건너뛰되 **이유를 남긴다.** 하나가 썩었다고 24시간을 버리지 않는다.
/// `live`는 이 디렉터리에 ffmpeg가 지금 쓰고 있다는 뜻이다.
/// 이관된 날짜 폴더에는 녹화 중인 조각이 없으므로 `false`를 넘긴다 —
/// 그러지 않으면 그 날의 마지막 조각을 "자라는 중"으로 오해해 꼬리를 잘라낸다.
pub fn collect_day(dir: &Path, date: &str, live: bool) -> io::Result<(Vec<Entry>, Vec<String>)> {
    let mut names = Vec::new();
    for dirent in std::fs::read_dir(dir)? {
        let name = dirent?.file_name().to_string_lossy().into_owned();
        if parse_segment_name(&name).is_some() {
            names.push(name); // .idx 디렉터리와 남의 파일은 여기서 걸러진다
        }
    }
    // 파일명이 `seg_YYYYMMDD_HHMMSS.ts`라 사전순 = 시간순.
    // 디렉터리 전체에서 가장 나중 조각이 지금 녹화 중인 조각이다.
    names.sort();
    let newest = if live { names.last().cloned() } else { None };

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    for name in names.into_iter().filter(|n| &n[4..12] == date) {
        let path = dir.join(&name);
        let size = match std::fs::metadata(&path) {
            Ok(m) => m.len(),
            Err(e) => {
                skipped.push(format!("{name}: {e}"));
                continue;
            }
        };
        match index::update(&path) {
            Ok(idx) => entries.push(Entry {
                time: parse_segment_name(&name).expect("위에서 이미 통과했다"),
                growing: newest.as_deref() == Some(name.as_str()),
                name,
                size,
                keyframes: idx.keyframes,
            }),
            Err(e) => skipped.push(format!("{name}: {e}")),
        }
    }
    Ok((entries, skipped))
}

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

/// 타임라인에 그릴 공백 하나.
struct Gap {
    /// 자정으로부터의 초
    from: f64,
    to: f64,
    /// `stall` = 카메라가 프레임을 안 보냈다. `restart` = ffmpeg가 죽었다 살아났다.
    kind: &'static str,
}

impl SegmentTime {
    /// 자정으로부터의 초. 파일명이 초 단위라 오차 최대 1초.
    fn seconds_of_day(&self) -> f64 {
        self.hour as f64 * 3600.0 + self.minute as f64 * 60.0 + self.second as f64
    }
}

/// 하루치 공백 목록. m3u8은 41만 자라 클라이언트가 파싱하게 둘 수 없다.
///
/// 조각 안에서는 PCR로 재고(27MHz 정밀도), 조각을 넘을 때는 파일명을 기준으로 삼는다.
/// ffmpeg가 재시작하면 PCR이 0으로 돌아가 조각 사이를 이을 수 없기 때문이다.
pub fn build_timeline(cfg: &Config, cam: &str, date: &str, entries: &[Entry]) -> String {
    let mut gaps: Vec<Gap> = Vec::new();
    let mut first = f64::MAX;
    let mut last = f64::MIN;

    for (i, e) in entries.iter().enumerate() {
        let anchor = e.time.seconds_of_day();
        let base = e.keyframes[0].pcr;
        let at = |k: &Keyframe| anchor + ticks_between(base, k.pcr) as f64 / PCR_TICKS_PER_SEC as f64;

        first = first.min(anchor);
        // 자정 경계는 00:00:00이 아니라 00:00:01이라(GOP 2초, clocktime 정렬),
        // 하루의 마지막 조각은 다음 날로 1~2초 넘어간다. 타임라인은 하루짜리다.
        last = last.max(at(e.keyframes.last().unwrap()) + cfg.gop_seconds).min(86_400.0);

        // 조각 안: 키프레임 간격이 벌어진 곳
        for (a, b) in e.keyframes.iter().zip(e.keyframes.iter().skip(1)) {
            let delta = ticks_between(a.pcr, b.pcr) as f64 / PCR_TICKS_PER_SEC as f64;
            if delta > cfg.gap_min_seconds() {
                // 프레임이 어디서 끊겼는지는 알 수 없다. GOP 하나는 정상이므로 그 뒤부터 칠한다.
                gaps.push(Gap { from: at(a) + cfg.gop_seconds, to: at(b), kind: "stall" });
            }
        }

        // 조각 사이
        let Some(next) = entries.get(i + 1) else { continue };
        let reset = ticks_between(e.keyframes.last().unwrap().pcr, next.keyframes[0].pcr)
            > MAX_PLAUSIBLE_TICKS;
        let from = at(e.keyframes.last().unwrap()) + cfg.gop_seconds;
        let to = next.time.seconds_of_day();
        if reset {
            // 재시작은 공백 길이와 무관하게 표시한다. 파일명이 초 단위라 길이는 ±1초.
            gaps.push(Gap { from, to: to.max(from), kind: "restart" });
        } else if to - from > cfg.gap_min_seconds() {
            gaps.push(Gap { from, to, kind: "stall" });
        }
    }

    let items: Vec<String> = gaps
        .iter()
        .map(|g| format!(r#"{{"from":{:.3},"to":{:.3},"kind":"{}"}}"#, g.from, g.to, g.kind))
        .collect();
    format!(
        r#"{{"cam":"{cam}","date":"{date}","first":{:.3},"last":{:.3},"gaps":[{}]}}"#,
        first,
        last,
        items.join(",")
    )
}

pub fn build_playlist(cfg: &Config, dir: &Path, entries: &[Entry], skipped: &[String]) -> String {
    let mut body = String::new();
    let mut max_ticks = 0u64;
    // 첫 프래그먼트와 불연속 직후에만 PDT를 박는다. 나머지는 플레이어가 EXTINF로 이어 계산한다.
    let mut need_pdt = true;

    for (i, e) in entries.iter().enumerate() {
        let last = e.keyframes.len() - 1;
        let next_first_pcr = entries.get(i + 1).and_then(|n| n.keyframes.first()).map(|k| k.pcr);

        // 녹화 중인 조각은 파일 끝을 쓰지 않으므로 끝 PCR도 필요 없다.
        let tail = (!e.growing)
            .then(|| tail_pcr(&dir.join(&e.name), &e.keyframes[last], next_first_pcr))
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
                e.time.program_date_time(&cfg.tz_offset)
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
            let b = (a + cfg.fragment_gops).min(last);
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
