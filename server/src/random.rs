//! 운영체제가 주는 난수.

fn bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    // 실패하면 예측 가능한 토큰을 내주느니 멈춘다.
    getrandom::fill(&mut buf).expect("운영체제가 난수를 주지 않는다");
    buf
}

pub fn salt() -> [u8; 16] {
    bytes()
}

/// 추측할 수 없는 256비트 토큰.
pub fn token() -> String {
    hex(&bytes::<32>())
}

/// 겹치지 않을 이름.
pub fn suffix() -> String {
    hex(&bytes::<8>())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_256_bits_of_hex() {
        let t = token();
        assert_eq!(t.len(), 64);
        assert_ne!(t, token());
    }
}
