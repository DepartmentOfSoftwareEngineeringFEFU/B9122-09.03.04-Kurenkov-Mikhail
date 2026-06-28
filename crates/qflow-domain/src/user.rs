//! Пользователь платформы и валидация его имени.

use crate::ids::UserId;
use crate::DomainError;

/// Пользователь: идентификатор, уникальное имя и хэш пароля.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub password_hash: String,
}

/// Проверяет имя пользователя: непустое и без пробельных символов.
pub fn validate_username(username: &str) -> Result<(), DomainError> {
    if username.is_empty() {
        return Err(DomainError::InvalidUsername {
            reason: "имя не может быть пустым",
        });
    }
    if username.chars().any(char::is_whitespace) {
        return Err(DomainError::InvalidUsername {
            reason: "имя не может содержать пробельные символы",
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_username() {
        assert!(validate_username("alice").is_ok());
    }

    #[test]
    fn rejects_empty_username() {
        assert!(matches!(
            validate_username(""),
            Err(DomainError::InvalidUsername { .. })
        ));
    }

    #[test]
    fn rejects_username_with_whitespace() {
        assert!(matches!(
            validate_username("al ice"),
            Err(DomainError::InvalidUsername { .. })
        ));
    }
}
