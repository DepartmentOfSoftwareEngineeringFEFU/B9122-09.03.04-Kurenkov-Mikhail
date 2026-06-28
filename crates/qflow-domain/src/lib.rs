//! Доменный слой платформы qflow.
//!
//! Здесь — чистые бизнес-типы и инварианты. ЗАПРЕЩЕНО: `async`, `tokio`, `sqlx`,
//! `reqwest`, `axum`, сериализация в JSON/YAML. Только `std` + `thiserror`.
//! Подробнее о правиле зависимостей — в skill `clean-arch`.

pub mod artifact;
pub mod build;
pub mod ids;
pub mod image;
pub mod job;
pub mod manifest;
pub mod node;
pub mod parameter;
pub mod paths;
pub mod profile;
pub mod project;
pub mod repository;
pub mod run;
pub mod task;
pub mod user;

use thiserror::Error;

/// Ошибки доменного слоя.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DomainError {
    #[error("параметр '{name}': ожидался тип {expected}")]
    ParameterType {
        name: String,
        expected: &'static str,
    },

    #[error("параметр '{name}': значение вне границ [{min}, {max}]")]
    ParameterOutOfRange {
        name: String,
        min: String,
        max: String,
    },

    #[error("обязательный параметр '{name}' не задан и не имеет значения по умолчанию")]
    ParameterMissing { name: String },

    #[error("неизвестный параметр '{name}'")]
    ParameterUnknown { name: String },

    #[error("дублирование параметра '{name}'")]
    DuplicateParameter { name: String },

    #[error("дублирование профиля '{name}'")]
    DuplicateProfile { name: String },

    #[error("параметр '{name}': значение по умолчанию вне границ")]
    DefaultOutOfRange { name: String },

    #[error("параметр '{name}': некорректные границы (min > max)")]
    InvalidParameterBounds { name: String },

    #[error("неизвестный профиль '{name}'")]
    UnknownProfile { name: String },

    #[error("недопустимое имя пользователя: {reason}")]
    InvalidUsername { reason: &'static str },

    #[error("недопустимое имя проекта: {reason}")]
    InvalidProjectName { reason: &'static str },

    #[error("недопустимое имя репозитория: {reason}")]
    InvalidRepoName { reason: &'static str },

    #[error("недопустимое имя артефакта: {reason}")]
    InvalidArtifactName { reason: &'static str },

    #[error("недопустимый переход статуса образа: {from} → {to}")]
    InvalidImageTransition {
        from: &'static str,
        to: &'static str,
    },

    #[error("недопустимый переход статуса запуска: {from} → {to}")]
    InvalidRunTransition {
        from: &'static str,
        to: &'static str,
    },

    #[error("цикл инициации запусков")]
    InitiationCycle,
}
