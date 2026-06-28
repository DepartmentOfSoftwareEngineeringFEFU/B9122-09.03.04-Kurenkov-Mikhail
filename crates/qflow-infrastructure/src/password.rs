//! Адаптер хеширования паролей на Argon2 (порт [`PasswordHasher`]).

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher as _, PasswordVerifier as _, SaltString};
use argon2::Argon2;
use qflow_application::error::AppError;
use qflow_application::ports::PasswordHasher;

/// Хеширование паролей Argon2 со случайной солью.
#[derive(Debug, Default, Clone, Copy)]
pub struct Argon2PasswordHasher;

impl PasswordHasher for Argon2PasswordHasher {
    fn hash(&self, password: &str) -> Result<String, AppError> {
        let salt = SaltString::generate(&mut OsRng);
        let hash = Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(hash.to_string())
    }

    fn verify(&self, password: &str, hash: &str) -> Result<bool, AppError> {
        let parsed = PasswordHash::new(hash).map_err(|e| AppError::Port(e.to_string()))?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_correct_password() {
        let h = Argon2PasswordHasher;
        let hash = h.hash("secret").unwrap();
        assert!(h.verify("secret", &hash).unwrap());
    }

    #[test]
    fn rejects_wrong_password() {
        let h = Argon2PasswordHasher;
        let hash = h.hash("secret").unwrap();
        assert!(!h.verify("wrong", &hash).unwrap());
    }

    #[test]
    fn salts_make_hashes_differ() {
        let h = Argon2PasswordHasher;
        assert_ne!(h.hash("secret").unwrap(), h.hash("secret").unwrap());
    }
}
