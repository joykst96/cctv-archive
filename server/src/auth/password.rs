//! 비밀번호 해시.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;

use crate::random;

pub fn hash(password: &str) -> Result<String, String> {
    let salt = SaltString::encode_b64(&random::salt()).map_err(|e| e.to_string())?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

pub fn verify(hash: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false; // 해시가 깨졌으면 아무도 못 들어온다. 조용히 통과시키지 않는다.
    };
    Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_then_verify() {
        let h = hash("올바른 말 네 개").unwrap();
        assert!(h.starts_with("$argon2"));
        assert!(verify(&h, "올바른 말 네 개"));
        assert!(!verify(&h, "틀린 비밀번호"));
    }

    /// 같은 비밀번호라도 소금이 달라 해시가 다르다. 아니면 레인보우 테이블이 통한다.
    #[test]
    fn salt_is_random() {
        assert_ne!(hash("같은 것").unwrap(), hash("같은 것").unwrap());
    }

    /// 해시가 깨졌을 때 **아무나 통과시키면** 안 된다.
    #[test]
    fn broken_hash_rejects_everyone() {
        for bad in ["", "not-a-hash", "$argon2id$v=19$garbage"] {
            assert!(!verify(bad, "anything"), "{bad}");
            assert!(!verify(bad, ""), "{bad}");
        }
    }
}
