//! 하루치 조각을 플레이어가 읽을 모양으로 바꾼다.

pub mod playlist;
pub mod timeline;

use std::io;
use std::path::{Path, PathBuf};

use crate::library::{CamId, Day, Library, Segment, SegmentName, SegmentTime};
use crate::media::index;
use crate::media::ts::{Keyframe, SegmentError, PCR_TICKS_PER_SEC};

/// 조각 하나가 이보다 길 수는 없다(-segment_time 600). 두 PCR의 차이가 이를 넘으면
/// 같은 ffmpeg 실행에서 나온 값이 아니라는 뜻 — 재시작으로 PCR이 0으로 리셋됐다.
const MAX_PLAUSIBLE_TICKS: u64 = 3600 * PCR_TICKS_PER_SEC;

pub struct HlsOptions {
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
}

impl HlsOptions {
    /// 키프레임 간격이 이보다 벌어지면 영상이 안 들어온 것으로 본다.
    /// GOP 하나는 정상이므로 거기에 1초 여유를 둔다.
    /// (실측: 정상 간격의 99.3%가 GOP ±1%, 지터가 최대 GOP+0.75초)
    pub fn gap_min_seconds(&self) -> f64 {
        self.gop_seconds + 1.0
    }

    /// [`HlsOptions::tz_offset`]을 초로. 형식은 설정을 읽을 때 확인했다.
    pub fn utc_offset_seconds(&self) -> i32 {
        let (sign, hhmm) = self.tz_offset.split_at(1);
        let seconds = hhmm.split(':').zip([3600, 60]).filter_map(|(n, unit)| Some(n.parse::<i32>().ok()? * unit)).sum::<i32>();
        if sign == "-" { -seconds } else { seconds }
    }
}

/// 읽을 수 있는 조각 하나. `keyframes`는 비어 있지 않다([`index::update`]가 보장한다).
struct Entry {
    name: SegmentName,
    path: PathBuf,
    size: u64,
    keyframes: Vec<Keyframe>,
    /// ffmpeg가 지금 이 파일에 쓰고 있다. 마지막 키프레임 뒤의 GOP는 아직 미완성이고,
    /// EOF는 읽는 순간 이미 옛날 값이다. 마지막 키프레임에서 끊는다.
    growing: bool,
}

impl Entry {
    fn time(&self) -> &SegmentTime {
        self.name.time()
    }
    fn last_keyframe(&self) -> &Keyframe {
        self.keyframes.last().expect("인덱스는 비어 있지 않다")
    }
}

/// 하루치 조각과 각 조각의 키프레임 인덱스.
#[derive(Default)]
pub struct DayRecording {
    entries: Vec<Entry>,
    /// 읽지 못해 건너뛴 조각과 **그 이유.** 하나가 썩었다고 24시간을 버리지 않는다.
    pub skipped: Vec<String>,
}

fn read(path: &Path) -> Result<(u64, Vec<Keyframe>), SegmentError> {
    let size = std::fs::metadata(path)?.len();
    Ok((size, index::update(path)?.keyframes))
}

impl DayRecording {
    /// 조각을 모으고 인덱스를 최신으로 만든다.
    ///
    /// 완성된 조각은 사이드카를 읽고 곧장 돌아온다. 녹화 중인 조각만 늘어난 부분을 훑는다.
    pub fn load(library: &Library, cam: &CamId, day: &Day) -> io::Result<Self> {
        let mut day_recording = Self::default();
        for Segment { name, mut path, growing } in library.day_segments(cam, day)? {
            let mut result = read(&path);
            // 목록을 만든 뒤 이관자가 옮겼을 수 있다. 새 자리에서 한 번 더 찾는다.
            if matches!(&result, Err(SegmentError::Io(e)) if e.kind() == io::ErrorKind::NotFound) {
                if let Some(moved) = library.segment_path(cam, day, &name) {
                    result = read(&moved);
                    path = moved;
                }
            }
            match result {
                Ok((size, keyframes)) => {
                    day_recording.entries.push(Entry { name, path, size, keyframes, growing });
                }
                Err(e) => day_recording.skipped.push(format!("{name}: {e}")),
            }
        }
        Ok(day_recording)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
