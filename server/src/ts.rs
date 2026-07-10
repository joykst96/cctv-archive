//! MPEG-TS 조각에서 PCR(Program Clock Reference)을 읽는다.
//!
//! 여기서는 payload를 열지 않는다. I-프레임/P-프레임 구분은 H.264 엘리멘터리
//! 스트림의 개념이고, PCR은 그보다 아래 컨테이너 층인 adaptation field에 있다.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// MPEG-TS 패킷 크기. 규격상 고정.
const TS_PACKET_SIZE: usize = 188;
const SYNC_BYTE: u8 = 0x47;

/// PCR base는 33비트 90kHz 카운터다. extension까지 합친 27MHz 틱으로는
/// 2^33 × 300 마다 0으로 돌아간다 = 95,443초 = 26.5시간.
const PCR_WRAP_TICKS: u64 = (1 << 33) * 300;
pub const PCR_TICKS_PER_SEC: u64 = 27_000_000;

/// 첫 PCR은 첫 키프레임 패킷에 실린다. 실측 190/190 조각에서 파일 시작 564바이트다.
const HEAD_WINDOW: usize = 64 * 1024;

/// 마지막 PCR 앞에는 I-프레임 본체가 payload-only로 이어진다.
/// 실측 최대 508.9KB. 부족하면 배로 넓히되 상한을 둔다 —
/// 상한이 없으면 손상된 조각 하나가 파일 전체(203MB)를 읽는다.
const TAIL_WINDOW_START: usize = 512 * 1024;
const TAIL_WINDOW_MAX: usize = 8 * 1024 * 1024;

/// find_sync이 후보를 인정하기 위해 최소로 요구하는 온전한 패킷 수.
const MIN_PACKETS_FOR_SYNC: usize = 4;

/// find_sync이 검사하는 패킷 수의 상한.
///
/// 오탐 확률은 187 × (1/256)^16 ≈ 1e-36. 창 전체를 검사해도 더 나아지지 않는다.
/// 반면 상한이 없으면 창 안의 sync 바이트 **하나만 손상돼도** 조각 전체를 잃는다
/// (실측: 1바이트를 뒤집자 tail 창을 파일 크기까지 넓히며 203MB를 읽고 실패했다).
const VALIDATE_PACKETS: usize = 16;

/// TS 패킷 하나에서 PCR을 27MHz 틱으로 꺼낸다. 없으면 None.
///
/// PCR은 adaptation field 안에 48비트로 들어 있다:
/// 33비트 base(90kHz) + 6비트 reserved + 9비트 extension(27MHz).
/// 값 = base * 300 + extension.
fn pcr_of_packet(pkt: &[u8]) -> Option<u64> {
    if pkt.len() != TS_PACKET_SIZE || pkt[0] != SYNC_BYTE {
        return None;
    }
    // transport_error_indicator. 서 있으면 이 패킷은 손상됐다.
    if pkt[1] & 0x80 != 0 {
        return None;
    }

    let adaptation_field_control = (pkt[3] >> 4) & 0b11;
    if adaptation_field_control & 0b10 == 0 {
        return None; // adaptation field 없음 (payload만)
    }

    // af_len은 자기 뒤에 오는 바이트 수다. flags(1) + PCR(6) = 최소 7.
    // af_len == 0이면 pkt[5]는 이미 payload다. 실측 조각에 그런 패킷이 있고
    // 하필 그 바이트가 0xb9라 아래 PCR 플래그 검사를 통과해버린다.
    let af_len = pkt[4];
    if af_len < 7 {
        return None;
    }
    if pkt[5] & 0x10 == 0 {
        return None; // PCR_flag 없음
    }

    let base = (pkt[6] as u64) << 25
        | (pkt[7] as u64) << 17
        | (pkt[8] as u64) << 9
        | (pkt[9] as u64) << 1
        | (pkt[10] as u64) >> 7;
    let ext = ((pkt[10] as u64 & 1) << 8) | pkt[11] as u64;

    Some(base * 300 + ext)
}

/// 버퍼 안에서 TS 패킷 경계의 오프셋을 찾는다. 없으면 None.
///
/// 파일 뒤쪽 창을 읽으면 시작점이 188의 배수가 아니다. 0x47은 payload에도
/// 우연히 나타나므로 여러 패킷을 이어서 확인한다. 두세 개로는 부족하다 —
/// 실측 조각에 2개까지 통과하는 미끼가 실제로 있다(tail_decoy.bin).
fn find_sync(buf: &[u8]) -> Option<usize> {
    (0..TS_PACKET_SIZE).find(|&start| {
        let packets = buf.len().saturating_sub(start) / TS_PACKET_SIZE;
        packets >= MIN_PACKETS_FOR_SYNC
            && (0..packets.min(VALIDATE_PACKETS))
                .all(|i| buf[start + i * TS_PACKET_SIZE] == SYNC_BYTE)
    })
}

/// 조각을 읽지 못한 이유. `TooSmall`과 나머지는 대응이 정반대라 구분해야 한다:
/// 가장 최근 조각의 `TooSmall`은 10분마다 정상 발생하고, 나머지는 전부 사고다.
#[derive(Debug)]
pub enum SegmentError {
    /// 4패킷 미만. 방금 ffmpeg가 만든 파일.
    TooSmall,
    /// 패킷 경계를 못 찾았다. 손상.
    NoSync,
    /// 창을 상한까지 넓혔는데도 PCR이 없다.
    NoPcr,
    Io(io::Error),
}

impl From<io::Error> for SegmentError {
    fn from(e: io::Error) -> Self {
        SegmentError::Io(e)
    }
}

impl std::fmt::Display for SegmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            SegmentError::TooSmall => write!(f, "4패킷 미만 (방금 생성된 조각)"),
            SegmentError::NoSync => write!(f, "패킷 경계를 찾지 못함 (손상)"),
            SegmentError::NoPcr => write!(f, "창을 상한까지 넓혔으나 PCR 없음"),
            SegmentError::Io(e) => write!(f, "읽기 실패: {e}"),
        }
    }
}

/// 랩어라운드를 감안한 두 PCR 사이의 틱 수.
pub fn ticks_between(first: u64, last: u64) -> u64 {
    if last < first {
        last + PCR_WRAP_TICKS - first
    } else {
        last - first
    }
}

/// 버퍼에서 첫 PCR과 마지막 PCR을 찾는다.
fn scan_pcrs(buf: &[u8]) -> Result<(u64, u64), SegmentError> {
    let start = find_sync(buf).ok_or(SegmentError::NoSync)?;
    let mut first = None;
    let mut last = None;
    let mut at = start;
    while at + TS_PACKET_SIZE <= buf.len() {
        if let Some(pcr) = pcr_of_packet(&buf[at..at + TS_PACKET_SIZE]) {
            first.get_or_insert(pcr);
            last = Some(pcr);
        }
        at += TS_PACKET_SIZE;
    }
    match (first, last) {
        (Some(f), Some(l)) => Ok((f, l)),
        _ => Err(SegmentError::NoPcr),
    }
}

fn read_window(file: &mut File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    let mut filled = 0;
    while filled < len {
        match file.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    buf.truncate(filled);
    Ok(buf)
}

fn open_checked(path: &Path) -> Result<(File, u64), SegmentError> {
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    if size < (MIN_PACKETS_FOR_SYNC * TS_PACKET_SIZE) as u64 {
        return Err(SegmentError::TooSmall);
    }
    Ok((file, size))
}

/// 조각의 첫 PCR. 실측 190/190 조각에서 파일 시작 564바이트(패킷 #3)에 있다.
///
/// 조각의 EXTINF는 이 값들의 차이로 구한다 — `first_pcr(다음) - first_pcr(현재)`.
/// 조각 안의 `last - first`를 쓰면 안 된다. 마지막 PCR 뒤에도 패킷이 이어져서
/// 조각당 평균 0.04초(최대 0.55초)를 잃고, 실측 하루 -8.9초가 누적된다.
pub fn segment_first_pcr(path: &Path) -> Result<u64, SegmentError> {
    let (mut file, size) = open_checked(path)?;
    let head = read_window(&mut file, 0, HEAD_WINDOW.min(size as usize))?;
    let (first, _) = scan_pcrs(&head)?;
    Ok(first)
}

/// 프래그먼트의 시작점. 바이트 오프셋은 키프레임이 아니라 그 앞의 PAT을 가리킨다.
///
/// TS 디코더는 PAT/PMT를 봐야 어느 PID가 영상인지 안다. 키프레임 바이트부터 잘라 주면
/// hls.js의 트랜스먹서는 PMT를 만날 때까지 패킷을 버린다(스트림을 앞에서 한 번만 훑기 때문).
/// 실측 1800개 키프레임 전부 `PAT(2패킷 전) < PMT(1패킷 전) < 키프레임` 순서였다.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Keyframe {
    /// 파일 안의 바이트 오프셋 (PAT 패킷의 시작)
    pub offset: u64,
    /// 그 키프레임의 PCR (27MHz 틱)
    pub pcr: u64,
}

/// 키프레임 앞에서 PAT을 이만큼까지만 되짚는다. 실측은 항상 2패킷이었다.
/// 더 멀면 그 PAT은 다른 키프레임의 것이므로 붙이지 않는다.
const MAX_PAT_LOOKBACK_PACKETS: u64 = 8;

fn packet_pid(pkt: &[u8]) -> u16 {
    ((pkt[1] as u16 & 0x1f) << 8) | pkt[2] as u16
}

/// adaptation field의 random_access_indicator.
fn has_random_access(pkt: &[u8]) -> bool {
    (pkt[3] >> 4) & 0b10 != 0 && pkt[4] >= 1 && pkt[5] & 0x40 != 0
}

/// 조각을 순차로 훑으며 키프레임을 모은다. 청크 경계를 넘어 PAT을 기억해야 하므로
/// 상태를 들고 있다.
#[derive(Default)]
struct KeyframeScanner {
    last_pat: Option<u64>,
    keyframes: Vec<Keyframe>,
}

impl KeyframeScanner {
    /// `buf`는 패킷 경계에서 시작해야 한다. `base`는 그 지점의 파일 오프셋.
    fn feed(&mut self, buf: &[u8], base: u64) {
        let mut at = 0;
        while at + TS_PACKET_SIZE <= buf.len() {
            let pkt = &buf[at..at + TS_PACKET_SIZE];
            let offset = base + at as u64;
            if pkt[0] == SYNC_BYTE {
                if packet_pid(pkt) == 0 {
                    self.last_pat = Some(offset);
                }
                // 키프레임은 RAI와 PCR을 함께 든 패킷이다. 실측상 조각당 정확히 300개
                // (600초 ÷ GOP 2초)로, 오디오 PID의 RAI와 섞이지 않는다.
                if has_random_access(pkt) {
                    if let Some(pcr) = pcr_of_packet(pkt) {
                        let start = match self.last_pat {
                            Some(pat)
                                if offset - pat
                                    <= MAX_PAT_LOOKBACK_PACKETS * TS_PACKET_SIZE as u64 =>
                            {
                                pat
                            }
                            _ => offset,
                        };
                        self.keyframes.push(Keyframe { offset: start, pcr });
                    }
                }
            }
            at += TS_PACKET_SIZE;
        }
    }
}

/// 한 번에 읽는 양. 188의 배수여야 청크 경계가 패킷을 자르지 않는다.
const SCAN_CHUNK: usize = TS_PACKET_SIZE * 8192; // 약 1.5MB

/// 조각을 `from` 바이트부터 훑어 키프레임을 모으고, 온전한 패킷까지 읽은 위치를 함께 돌려준다.
///
/// 실측 496MB/s에서 203MB 조각당 0.41초. 조각은 append만 되므로, 녹화 중인 조각은
/// 지난번에 멈춘 곳부터 이어 훑으면 된다. 단 키프레임의 PAT은 그 앞에 있으므로
/// **되짚기 여유만큼 앞에서 다시 시작한다.** 중복은 호출자가 오프셋으로 거른다.
pub fn scan_keyframes_from(path: &Path, from: u64) -> Result<(Vec<Keyframe>, u64), SegmentError> {
    let (mut file, size) = open_checked(path)?;
    let head = read_window(&mut file, 0, HEAD_WINDOW.min(size as usize))?;
    let origin = find_sync(&head).ok_or(SegmentError::NoSync)? as u64;

    let lookback = MAX_PAT_LOOKBACK_PACKETS * TS_PACKET_SIZE as u64;
    let mut at = from.saturating_sub(lookback).max(origin);
    // 패킷 경계로 되돌린다.
    at -= (at - origin) % TS_PACKET_SIZE as u64;

    let mut scanner = KeyframeScanner::default();
    let mut scanned_to = at;
    while at < size {
        let want = SCAN_CHUNK.min((size - at) as usize);
        let buf = read_window(&mut file, at, want)?;
        if buf.len() < TS_PACKET_SIZE {
            break;
        }
        scanner.feed(&buf, at);
        // 마지막 자투리 바이트(찢어진 패킷)는 세지 않는다.
        let whole = (buf.len() / TS_PACKET_SIZE * TS_PACKET_SIZE) as u64;
        at += whole;
        scanned_to = at;
    }
    Ok((scanner.keyframes, scanned_to))
}

/// 조각의 마지막 PCR. **하루의 마지막 조각에만** 쓴다 —
/// 뒤에 이어질 조각이 없어 `first_pcr(다음)`을 구할 수 없기 때문이다.
/// I-프레임이 tail 창을 덮을 수 있어 창을 배로 넓혀가며 찾는다.
pub fn segment_last_pcr(path: &Path) -> Result<u64, SegmentError> {
    let (mut file, size) = open_checked(path)?;
    let mut window = TAIL_WINDOW_START;
    loop {
        let take = (window as u64).min(size);
        let buf = read_window(&mut file, size - take, take as usize)?;
        match scan_pcrs(&buf) {
            Ok((_, last)) => return Ok(last),
            Err(e) => {
                // 파일 전체를 읽었거나 상한에 닿았으면 더 넓힐 곳이 없다.
                if take == size || window >= TAIL_WINDOW_MAX {
                    return Err(e);
                }
                window *= 2;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실측 패킷은 앞 12바이트만 옮겨 적었다. pcr_of_packet은 0..12만 읽지만
    /// 길이 검사가 있으므로 188바이트로 채운다.
    fn packet(prefix: &[u8]) -> [u8; TS_PACKET_SIZE] {
        let mut p = [0xff; TS_PACKET_SIZE];
        p[..prefix.len()].copy_from_slice(prefix);
        p
    }

    /// record/cam1/seg_20260710_030001.ts packet #3.
    /// pid=256, afc=3, af_len=7, PCR 있음. base=3469355740, ext=0 → 38548.397111초
    const REAL_PCR_PACKET: [u8; 12] = [
        0x47, 0x41, 0x00, 0x30, 0x07, 0x50, 0x67, 0x65, 0x15, 0x6e, 0x7e, 0x00,
    ];

    #[test]
    fn reads_pcr_from_real_packet() {
        assert_eq!(pcr_of_packet(&packet(&REAL_PCR_PACKET)), Some(1_040_806_722_000));
    }

    /// 같은 조각 packet #3048. afc=3 이지만 af_len=0이라 pkt[5]=0xb9는 payload다.
    /// 0xb9 & 0x10 != 0 이므로 af_len 검사가 없으면 PCR로 오독된다.
    #[test]
    fn rejects_adaptation_field_of_length_zero() {
        let p = packet(&[
            0x47, 0x01, 0x00, 0x32, 0x00, 0xb9, 0x3c, 0xf0, 0x44, 0x16, 0x57, 0x35,
        ]);
        assert!(p[5] & 0x10 != 0, "이 패킷이 함정인 이유가 사라졌다");
        assert_eq!(pcr_of_packet(&p), None);
    }

    /// 같은 조각 packet #1886. afc=3, af_len=76, flags=0x00 → PCR 플래그 없음
    #[test]
    fn rejects_adaptation_field_without_pcr() {
        let p = packet(&[
            0x47, 0x01, 0x00, 0x3b, 0x4c, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        ]);
        assert_eq!(pcr_of_packet(&p), None);
    }

    /// 같은 조각 packet #0. pid=17, afc=1 → adaptation field 자체가 없다
    #[test]
    fn rejects_payload_only_packet() {
        let p = packet(&[
            0x47, 0x40, 0x11, 0x10, 0x00, 0x42, 0xf0, 0x28, 0x00, 0x01, 0xc1, 0x00,
        ]);
        assert_eq!(pcr_of_packet(&p), None);
    }

    #[test]
    fn rejects_bad_sync_byte() {
        let mut p = packet(&REAL_PCR_PACKET);
        p[0] = 0x48;
        assert_eq!(pcr_of_packet(&p), None);
    }

    /// 실측 조각엔 손상 패킷이 없어서 정상 패킷의 TEI 비트를 세워 만들었다.
    #[test]
    fn rejects_transport_error_indicator() {
        let mut p = packet(&REAL_PCR_PACKET);
        p[1] |= 0x80;
        assert_eq!(pcr_of_packet(&p), None);
    }

    /// 진행 중인 조각의 마지막 패킷은 찢어져 있다 (size % 188 != 0)
    #[test]
    fn rejects_truncated_packet() {
        let p = packet(&REAL_PCR_PACKET);
        assert_eq!(pcr_of_packet(&p[..100]), None);
    }

    // ── find_sync ──
    // 픽스처는 셋 다 record/cam1/seg_20260710_030001.ts 를 패킷 경계가 아닌
    // 지점에서 잘라낸 실제 바이트다.

    /// 파일 오프셋 1_000_003 에서 8패킷+37B. (-1000003) % 188 == 157
    const TAIL_UNALIGNED: &[u8] = include_bytes!("../tests/fixtures/tail_unaligned.bin");

    /// 파일 오프셋 1_013_133 에서 8패킷+37B. 진짜 경계는 187인데
    /// 오프셋 67에도 0x47이 있고 그 다음 패킷(255)까지 0x47이라 2개를 통과한다.
    const TAIL_DECOY: &[u8] = include_bytes!("../tests/fixtures/tail_decoy.bin");

    /// 오프셋 1_000_003 에서 40패킷+37B. 검증 창(16패킷) **밖**인 패킷 #20의
    /// sync 바이트를 0x46으로 뒤집었다. 창 전체를 검사하면 None이 되어
    /// 조각 하나를 통째로 잃는다. NAS의 비트 부패 한 번이 그 값이면 안 된다.
    const TAIL_CORRUPT: &[u8] = include_bytes!("../tests/fixtures/tail_corrupt_packet20.bin");

    #[test]
    fn finds_sync_in_unaligned_window() {
        assert_eq!(find_sync(TAIL_UNALIGNED), Some(157));
    }

    #[test]
    fn rejects_decoy_that_survives_two_packets() {
        assert_eq!(TAIL_DECOY[67], SYNC_BYTE);
        assert_eq!(TAIL_DECOY[67 + TS_PACKET_SIZE], SYNC_BYTE);
        assert_ne!(
            TAIL_DECOY[67 + 2 * TS_PACKET_SIZE],
            SYNC_BYTE,
            "미끼가 사라졌다. 이 픽스처는 더 이상 k=2의 부족함을 증명하지 못한다"
        );
        assert_eq!(find_sync(TAIL_DECOY), Some(187));
    }

    #[test]
    fn finds_sync_at_zero_when_aligned() {
        let aligned = &TAIL_UNALIGNED[157..];
        assert_eq!(find_sync(aligned), Some(0));
    }

    #[test]
    fn rejects_window_with_too_few_packets() {
        assert_eq!(find_sync(&TAIL_UNALIGNED[157..157 + 3 * TS_PACKET_SIZE]), None);
    }

    #[test]
    fn returns_none_when_no_sync_anywhere() {
        assert_eq!(find_sync(&[0u8; 4 * TS_PACKET_SIZE]), None);
    }

    #[test]
    fn tolerates_corruption_beyond_validation_window() {
        assert_ne!(
            TAIL_CORRUPT[157 + 20 * TS_PACKET_SIZE],
            SYNC_BYTE,
            "손상이 사라졌다. 이 픽스처는 더 이상 아무것도 증명하지 못한다"
        );
        assert!(VALIDATE_PACKETS <= 20, "손상이 검증 창 안으로 들어왔다");
        assert_eq!(find_sync(TAIL_CORRUPT), Some(157));
    }

    // ── 키프레임 스캐너 ──

    /// seg_20260710_030001.ts 의 바이트 2_025_700 부터 20패킷.
    /// #0 PAT, #1 PMT, #2 키프레임(RAI+PCR). 나머지는 I-프레임 본체.
    const KEYFRAME_WINDOW: &[u8] = include_bytes!("../tests/fixtures/keyframe_window.bin");

    fn scan(buf: &[u8], base: u64) -> Vec<Keyframe> {
        let mut s = KeyframeScanner::default();
        s.feed(buf, base);
        s.keyframes
    }

    /// 프래그먼트 시작은 키프레임(376)이 아니라 그 앞 PAT(0)이어야 한다.
    #[test]
    fn keyframe_offset_points_at_preceding_pat() {
        let kf = scan(KEYFRAME_WINDOW, 0);
        assert_eq!(kf, vec![Keyframe { offset: 0, pcr: 1_040_968_744_800 }]);
    }

    #[test]
    fn keyframe_offset_is_absolute_in_file() {
        let kf = scan(KEYFRAME_WINDOW, 2_025_700);
        assert_eq!(kf[0].offset, 2_025_700);
    }

    /// PAT이 너무 멀면(다른 키프레임의 것이면) 붙이지 않고 키프레임 자신을 쓴다.
    #[test]
    fn falls_back_to_keyframe_when_pat_is_far() {
        let mut buf = vec![0u8; TS_PACKET_SIZE * 12];
        // 앞에 PAT 하나, 그 뒤 멀리 떨어진 키프레임
        buf[..TS_PACKET_SIZE].copy_from_slice(&packet(&[0x47, 0x40, 0x00, 0x10]));
        let kf_at = TS_PACKET_SIZE * 10;
        buf[kf_at..kf_at + TS_PACKET_SIZE].copy_from_slice(&packet(&[
            0x47, 0x41, 0x00, 0x30, 0x07, 0x50, 0x67, 0x65, 0x15, 0x6e, 0x7e, 0x00,
        ]));
        assert!(has_random_access(&buf[kf_at..kf_at + TS_PACKET_SIZE]));
        let kf = scan(&buf, 0);
        assert_eq!(kf.len(), 1);
        assert_eq!(kf[0].offset, kf_at as u64, "10패킷 떨어진 PAT을 끌어다 붙였다");
    }

    /// PCR 없이 RAI만 선 패킷(오디오 PES 시작 등)은 키프레임이 아니다.
    #[test]
    fn ignores_random_access_without_pcr() {
        // afc=3, af_len=1, flags=0x40 → RAI만 있고 PCR 없음
        let p = packet(&[0x47, 0x01, 0x01, 0x30, 0x01, 0x40]);
        assert!(has_random_access(&p));
        assert_eq!(pcr_of_packet(&p), None);
        assert_eq!(scan(&p, 0), vec![]);
    }

    // ── ticks_between (랩어라운드) ──

    #[test]
    fn plain_difference_when_no_wrap() {
        assert_eq!(ticks_between(1_000, 1_600), 600);
    }

    /// PCR은 26.5시간마다 0으로 돌아간다.
    /// 랩 직전 10초에서 시작해 랩 뒤 590초에서 끝난 600초짜리 조각.
    #[test]
    fn adds_one_period_when_pcr_wrapped() {
        let first = PCR_WRAP_TICKS - 10 * PCR_TICKS_PER_SEC;
        let last = 590 * PCR_TICKS_PER_SEC;
        assert_eq!(ticks_between(first, last), 600 * PCR_TICKS_PER_SEC);
    }

    #[test]
    fn wrap_period_is_26_5_hours() {
        let secs = PCR_WRAP_TICKS as f64 / PCR_TICKS_PER_SEC as f64;
        assert!((secs - 95_443.7).abs() < 0.1, "실제 {secs}초");
    }
}
