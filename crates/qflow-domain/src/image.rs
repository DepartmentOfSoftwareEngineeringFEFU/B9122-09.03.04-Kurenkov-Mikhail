//! Образ — собранный контейнерный образ задачи (раздел 3.2.3).
//!
//! Идентичность образа — ссылка в реестре (`image_ref`), ключ переиспользования —
//! хеш сборочного контекста (`context_hash`). Жизненный цикл статусов — машина
//! переходов с отказом при недопустимом переходе.

use crate::ids::{ContextHash, ImageId, TaskId};
use crate::DomainError;
use std::time::SystemTime;

/// Статус сборки образа.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageStatus {
    Pending,
    Building,
    Ready,
    Failed,
}

impl ImageStatus {
    /// Строковое представление для хранения/контракта.
    pub fn as_str(self) -> &'static str {
        match self {
            ImageStatus::Pending => "pending",
            ImageStatus::Building => "building",
            ImageStatus::Ready => "ready",
            ImageStatus::Failed => "failed",
        }
    }

    /// Терминальный статус — дальнейшие отчёты узла по образу игнорируются.
    pub fn is_terminal(self) -> bool {
        matches!(self, ImageStatus::Ready | ImageStatus::Failed)
    }

    /// Проверяет допустимость перехода `self → to`.
    /// Допустимо: Pending→Building, Building→Ready, Building→Failed.
    /// Прочее — [`DomainError::InvalidImageTransition`].
    pub fn transition(self, to: ImageStatus) -> Result<ImageStatus, DomainError> {
        let ok = matches!(
            (self, to),
            (ImageStatus::Pending, ImageStatus::Building)
                | (ImageStatus::Building, ImageStatus::Ready)
                | (ImageStatus::Building, ImageStatus::Failed)
        );
        if ok {
            Ok(to)
        } else {
            Err(DomainError::InvalidImageTransition {
                from: self.as_str(),
                to: to.as_str(),
            })
        }
    }
}

/// Собранный (или собираемый) образ задачи для конкретного профиля.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub id: ImageId,
    /// Глобальный идентификатор образа (UUID v4) — устойчивая внешняя ссылка.
    pub uuid: String,
    pub task_id: TaskId,
    /// Порядковый номер образа в пределах задачи (1, 2, 3 …) — отображаемый номер.
    pub task_image_number: i64,
    pub profile_name: String,
    pub context_hash: ContextHash,
    pub image_ref: Option<String>,
    pub commit: String,
    pub status: ImageStatus,
    pub started_at: Option<SystemTime>,
    pub finished_at: Option<SystemTime>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_pending_to_building_to_ready() {
        assert_eq!(
            ImageStatus::Pending.transition(ImageStatus::Building),
            Ok(ImageStatus::Building)
        );
        assert_eq!(
            ImageStatus::Building.transition(ImageStatus::Ready),
            Ok(ImageStatus::Ready)
        );
    }

    #[test]
    fn allows_building_to_failed() {
        assert_eq!(
            ImageStatus::Building.transition(ImageStatus::Failed),
            Ok(ImageStatus::Failed)
        );
    }

    #[test]
    fn rejects_pending_to_ready() {
        assert!(matches!(
            ImageStatus::Pending.transition(ImageStatus::Ready),
            Err(DomainError::InvalidImageTransition { .. })
        ));
    }

    #[test]
    fn terminal_statuses_are_ready_and_failed() {
        assert!(ImageStatus::Ready.is_terminal());
        assert!(ImageStatus::Failed.is_terminal());
        assert!(!ImageStatus::Pending.is_terminal());
        assert!(!ImageStatus::Building.is_terminal());
    }

    #[test]
    fn rejects_ready_to_building() {
        assert!(matches!(
            ImageStatus::Ready.transition(ImageStatus::Building),
            Err(DomainError::InvalidImageTransition { .. })
        ));
    }
}
