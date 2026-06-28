//! Ошибки прикладного слоя (use-case'ов).

use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("нарушение доменного инварианта: {0}")]
    Domain(#[from] qflow_domain::DomainError),

    #[error("не найдено: {0}")]
    NotFound(String),

    #[error("конфликт: {0}")]
    Conflict(String),

    #[error("отказано в доступе")]
    Unauthorized,

    /// Некорректная конфигурация задачи (`qflow.yaml`): ошибка парсинга или валидации.
    #[error("некорректная конфигурация: {0}")]
    InvalidConfig(String),

    /// Ошибка нижележащего адаптера (БД, ФС, среда выполнения, сеть).
    #[error("ошибка адаптера: {0}")]
    Port(String),
}
