//! 조각별 키프레임 인덱스 사이드카.
//!
//! 600초 조각을 통째로 받으면 재생이 불가능하다(200MB). 대신 조각 안의 키프레임
//! 위치를 미리 알아두고, m3u8에서 `#EXT-X-BYTERANGE`로 6초짜리 구간을 가리킨다.
//!
//! 조각은 append만 된다. 그래서 인덱스도 append만 되고, 녹화 중인 조각은
//! 지난번 멈춘 곳부터 이어 훑는다.

use std::path::{Path, PathBuf};

use crate::files::write_atomic;

use super::ts::{scan_keyframes_from, Keyframe, SegmentError};

const MAGIC: &str = "#idx1";

pub struct Index {
    /// 이 바이트 위치까지 훑었다. 파일이 더 자랐으면 여기서부터 이어 훑는다.
    pub scanned_bytes: u64,
    pub keyframes: Vec<Keyframe>,
}

/// `record/cam1/seg_x.ts` → `record/cam1/.idx/seg_x.ts.idx`
///
/// 숨김 디렉터리라 조각과 함께 이관된다. `parse_segment_name`이 디렉터리를 거절하므로
/// 플레이리스트 스캔에 섞이지 않는다.
pub fn index_path(segment: &Path) -> PathBuf {
    let dir = segment.parent().unwrap_or(Path::new("."));
    let name = segment.file_name().unwrap_or_default();
    dir.join(".idx").join(format!("{}.idx", name.to_string_lossy()))
}

fn parse(text: &str) -> Option<Index> {
    let mut lines = text.lines();
    let header = lines.next()?;
    let scanned_bytes = header.strip_prefix(MAGIC)?.trim().strip_prefix("bytes=")?.parse().ok()?;
    let mut keyframes = Vec::new();
    for line in lines {
        let (o, p) = line.split_once(' ')?;
        keyframes.push(Keyframe { offset: o.parse().ok()?, pcr: p.parse().ok()? });
    }
    Some(Index { scanned_bytes, keyframes })
}

fn serialize(index: &Index) -> String {
    let mut s = format!("{MAGIC} bytes={}\n", index.scanned_bytes);
    for k in &index.keyframes {
        s.push_str(&format!("{} {}\n", k.offset, k.pcr));
    }
    s
}

/// 인덱스를 최신 상태로 만든다. 없으면 처음부터, 있으면 이어서 훑는다.
///
/// 조각이 줄어들었으면(있을 수 없지만) 인덱스를 버리고 처음부터 다시 만든다 —
/// 조용히 어긋난 인덱스로 엉뚱한 바이트 구간을 내주는 것보다 낫다.
///
/// 저장하지 못해도 결과는 돌려준다. 사이드카는 다시 만들 수 있는 사본일 뿐이고,
/// 그것 때문에 멀쩡한 조각이 재생목록에서 빠지면 안 된다.
pub fn update(segment: &Path) -> Result<Index, SegmentError> {
    let idx_path = index_path(segment);

    // 인덱스를 먼저 읽는다. 크기를 먼저 재면 그사이 다른 요청이 더 자란 인덱스를 써 놓아
    // 멀쩡한 것을 "조각보다 앞서 있다"며 버리게 된다.
    let mut existing = std::fs::read_to_string(&idx_path).ok().and_then(|t| parse(&t));
    let size = std::fs::metadata(segment)?.len();
    if let Some(idx) = &existing {
        if idx.scanned_bytes > size {
            existing = None;
        } else if idx.scanned_bytes == size {
            return Ok(existing.unwrap());
        }
    }

    let (mut keyframes, resume_from) = match existing {
        Some(idx) => (idx.keyframes, idx.scanned_bytes),
        None => (Vec::new(), 0),
    };
    let (fresh, scanned_bytes) = scan_keyframes_from(segment, resume_from)?;

    // 되짚기 여유 때문에 앞부분이 겹친다. 오프셋으로 거른다.
    let last = keyframes.last().map(|k| k.offset);
    keyframes.extend(fresh.into_iter().filter(|k| last.is_none_or(|l| k.offset > l)));

    if keyframes.is_empty() {
        return Err(SegmentError::NoPcr);
    }
    let index = Index { scanned_bytes, keyframes };
    if let Err(e) = write_atomic(&idx_path, serialize(&index).as_bytes()) {
        eprintln!("인덱스를 저장하지 못했다 {}: {e}", idx_path.display());
    }
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let idx = Index {
            scanned_bytes: 202_986_608,
            keyframes: vec![
                Keyframe { offset: 0, pcr: 1_040_806_722_000 },
                Keyframe { offset: 2_025_700, pcr: 1_040_968_744_800 },
            ],
        };
        let back = parse(&serialize(&idx)).unwrap();
        assert_eq!(back.scanned_bytes, idx.scanned_bytes);
        assert_eq!(back.keyframes, idx.keyframes);
    }

    #[test]
    fn rejects_foreign_or_damaged_files() {
        for text in [
            "",
            "hello\n",
            "#idx2 bytes=1\n",
            "#idx1 bytes=abc\n",
            "#idx1 bytes=1\n0\n",        // pcr 없음
            "#idx1 bytes=1\nx y\n",      // 숫자 아님
        ] {
            assert!(parse(text).is_none(), "{text:?} 를 받아들였다");
        }
    }

    #[test]
    fn index_path_is_hidden_sidecar() {
        assert_eq!(
            index_path(Path::new("record/cam1/seg_20260710_030001.ts")),
            PathBuf::from("record/cam1/.idx/seg_20260710_030001.ts.idx")
        );
    }
}
