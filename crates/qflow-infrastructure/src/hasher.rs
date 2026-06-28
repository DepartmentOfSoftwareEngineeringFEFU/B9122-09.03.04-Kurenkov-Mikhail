//! SHA-256 адаптер порта [`Hasher`] — контентная адресация и ключ
//! переиспользования образа.

use qflow_application::ports::Hasher;
use sha2::{Digest, Sha256};

/// Хеширование содержимого алгоритмом SHA-256 с hex-выводом.
#[derive(Debug, Default, Clone, Copy)]
pub struct Sha256Hasher;

impl Hasher for Sha256Hasher {
    fn hash(&self, bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        hex::encode(digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vector() {
        // sha256("") — известный вектор.
        assert_eq!(
            Sha256Hasher.hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn deterministic_and_content_addressed() {
        assert_eq!(Sha256Hasher.hash(b"abc"), Sha256Hasher.hash(b"abc"));
        assert_ne!(Sha256Hasher.hash(b"abc"), Sha256Hasher.hash(b"abd"));
    }
}
