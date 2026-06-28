//! Артефакт — именованный результат с историей неизменяемых версий —
//! и сопутствующие доменные типы (версия, алиас, объект CAS).

use crate::ids::{ArtifactId, ContentHash, ProjectId, VersionId};
use crate::manifest::Manifest;
use crate::DomainError;
use std::collections::BTreeMap;

/// Артефакт: идентификатор, проект-владелец и уникальное в проекте имя.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub id: ArtifactId,
    pub project_id: ProjectId,
    pub name: String,
}

/// Неизменяемая версия артефакта: непрерывный номер, манифест и метаданные.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactVersion {
    pub id: VersionId,
    pub artifact_id: ArtifactId,
    pub number: i64,
    pub manifest: Manifest,
    pub metadata: BTreeMap<String, String>,
}

/// Алиас версии: системный (`latest`) или пользовательский.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionAlias {
    pub name: String,
    pub number: i64,
    pub is_system: bool,
}

/// Объект контентно-адресуемого хранилища: хеш содержимого и его размер.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub hash: ContentHash,
    pub size: i64,
}

/// Системный алиас, указывающий на свежую версию артефакта.
pub const LATEST_ALIAS: &str = "latest";

/// Проверяет имя артефакта: непустое и не из одних пробелов.
/// Символ `/` допустим — он задаёт пространство имён.
pub fn validate_artifact_name(name: &str) -> Result<(), DomainError> {
    if name.trim().is_empty() {
        return Err(DomainError::InvalidArtifactName {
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
        assert!(validate_artifact_name("model").is_ok());
    }

    #[test]
    fn accepts_namespaced_name() {
        assert!(validate_artifact_name("models/trend/weights").is_ok());
    }

    #[test]
    fn rejects_empty_name() {
        assert!(matches!(
            validate_artifact_name(""),
            Err(DomainError::InvalidArtifactName { .. })
        ));
    }

    #[test]
    fn rejects_blank_name() {
        assert!(matches!(
            validate_artifact_name("   "),
            Err(DomainError::InvalidArtifactName { .. })
        ));
    }
}
