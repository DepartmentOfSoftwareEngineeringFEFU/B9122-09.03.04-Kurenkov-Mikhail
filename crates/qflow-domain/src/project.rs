//! Проект — пространство имён, объединяющее задачи и артефакты.

use crate::ids::ProjectId;
use crate::DomainError;

/// Проект: идентификатор и глобально уникальное имя.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
}

/// Проверяет имя проекта: непустое и не состоящее из одних пробелов.
/// Символ `/` допустим — он задаёт пространство имён.
pub fn validate_project_name(name: &str) -> Result<(), DomainError> {
    if name.trim().is_empty() {
        return Err(DomainError::InvalidProjectName {
            reason: "имя не может быть пустым",
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_plain_name() {
        assert!(validate_project_name("alpha").is_ok());
    }

    #[test]
    fn accepts_namespaced_name() {
        assert!(validate_project_name("strategies/trend").is_ok());
    }

    #[test]
    fn rejects_empty_name() {
        assert!(matches!(
            validate_project_name(""),
            Err(DomainError::InvalidProjectName { .. })
        ));
    }

    #[test]
    fn rejects_blank_name() {
        assert!(matches!(
            validate_project_name("   "),
            Err(DomainError::InvalidProjectName { .. })
        ));
    }
}
