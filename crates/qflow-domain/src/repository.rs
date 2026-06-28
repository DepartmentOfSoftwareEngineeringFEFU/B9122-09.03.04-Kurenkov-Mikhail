//! Подключённый репозиторий пользователя и его состояние.

use crate::ids::{RepoId, UserId};
use crate::DomainError;

/// Состояние постоянной сессии репозитория.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoStatus {
    Connected,
    Disconnected,
}

impl RepoStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RepoStatus::Connected => "connected",
            RepoStatus::Disconnected => "disconnected",
        }
    }
}

/// Подключённый репозиторий: владелец, имя, корневой путь, текущий коммит, статус.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub id: RepoId,
    pub owner: UserId,
    pub name: String,
    pub root_path: String,
    pub current_commit: String,
    pub status: RepoStatus,
}

/// Проверяет имя репозитория: непустое и не состоящее из одних пробелов.
pub fn validate_repo_name(name: &str) -> Result<(), DomainError> {
    if name.trim().is_empty() {
        return Err(DomainError::InvalidRepoName {
            reason: "имя не может быть пустым",
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_name() {
        assert!(validate_repo_name("strategies").is_ok());
    }

    #[test]
    fn rejects_empty_name() {
        assert!(matches!(
            validate_repo_name(""),
            Err(DomainError::InvalidRepoName { .. })
        ));
    }

    #[test]
    fn rejects_blank_name() {
        assert!(matches!(
            validate_repo_name("   "),
            Err(DomainError::InvalidRepoName { .. })
        ));
    }
}
