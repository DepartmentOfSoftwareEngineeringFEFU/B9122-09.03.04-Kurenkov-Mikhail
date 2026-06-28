//! Запуск задачи (раздел 3.2.4) — единица исполнения с зафиксированным контекстом
//! (образ, профиль, коммит, параметры) и жизненным циклом статусов.
//!
//! Идентичность запуска — `RunId`. Жизненный цикл — машина переходов с отказом при
//! недопустимом переходе (как у [`crate::image::ImageStatus`]).

use crate::ids::{ImageId, RunId, TaskId, UserId};
use crate::parameter::ParamValue;
use crate::DomainError;
use std::collections::BTreeMap;
use std::time::SystemTime;

/// Статус запуска.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    /// Запуск создан; образ может ещё собираться — задание в очередь не поставлено.
    Created,
    /// Run-задание поставлено в очередь (образ готов).
    Queued,
    /// Узел исполняет контейнер.
    Running,
    /// Исполнение приостановлено.
    Paused,
    /// Завершён успешно.
    Succeeded,
    /// Завершён с ошибкой.
    Failed,
    /// Отменён.
    Cancelled,
}

impl RunStatus {
    /// Строковое представление для хранения/контракта.
    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Created => "created",
            RunStatus::Queued => "queued",
            RunStatus::Running => "running",
            RunStatus::Paused => "paused",
            RunStatus::Succeeded => "succeeded",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
        }
    }

    /// Терминальный статус — дальнейшие отчёты узла по запуску игнорируются.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            RunStatus::Succeeded | RunStatus::Failed | RunStatus::Cancelled
        )
    }

    /// Проверяет допустимость перехода `self → to`.
    /// Допустимо:
    /// - `Created → Queued | Cancelled`
    /// - `Queued → Running | Cancelled`
    /// - `Running → Succeeded | Failed | Paused | Cancelled`
    /// - `Paused → Running | Cancelled`
    ///
    /// Прочее (в т.ч. любые переходы из терминальных) — [`DomainError::InvalidRunTransition`].
    pub fn transition(self, to: RunStatus) -> Result<RunStatus, DomainError> {
        use RunStatus::*;
        let ok = matches!(
            (self, to),
            (Created, Queued)
                | (Created, Cancelled)
                | (Queued, Running)
                | (Queued, Cancelled)
                | (Running, Succeeded)
                | (Running, Failed)
                | (Running, Paused)
                | (Running, Cancelled)
                | (Paused, Running)
                | (Paused, Cancelled)
        );
        if ok {
            Ok(to)
        } else {
            Err(DomainError::InvalidRunTransition {
                from: self.as_str(),
                to: to.as_str(),
            })
        }
    }
}

/// Инициатор запуска: кто его создал.
///
/// Взаимоисключающие случаи (глава3 §3.4.9):
/// - [`Initiator::User`] — пользователь создал запуск вручную (через API).
/// - [`Initiator::Run`] — родительский запуск конвейера инициировал вложенный
///   запуск из кода задачи (SDK). Только такие инициаторы образуют цепочку, в
///   которой проверяется отсутствие цикла ([`detect_initiation_cycle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Initiator {
    User(UserId),
    Run(RunId),
}

impl Initiator {
    /// Идентификатор инициатора-запуска, если инициатор — запуск; иначе `None`.
    /// Пользователь-инициатор обрывает цепочку инициации (цикл невозможен).
    pub fn run_id(self) -> Option<RunId> {
        match self {
            Initiator::Run(id) => Some(id),
            Initiator::User(_) => None,
        }
    }
}

/// Запуск задачи с зафиксированным контекстом исполнения.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub id: RunId,
    /// Глобальный идентификатор запуска (UUID v4) — устойчивая внешняя ссылка,
    /// не зависящая от внутреннего автоинкремента `id`.
    pub uuid: String,
    pub task_id: TaskId,
    /// Порядковый номер запуска в пределах задачи (1, 2, 3 …) — отображаемый номер.
    pub task_run_number: i64,
    /// Образ, на котором исполняется запуск (`None`, пока не обеспечен).
    pub image_id: Option<ImageId>,
    pub profile_name: String,
    pub commit: String,
    pub is_dirty: bool,
    pub is_reproducible: bool,
    /// Инициатор запуска: пользователь (ручное создание) или родительский запуск
    /// конвейера (вложенный запуск из кода задачи). `None` — инициатор неизвестен.
    pub initiator: Option<Initiator>,
    pub status: RunStatus,
    pub parameters: BTreeMap<String, ParamValue>,
    pub labels: Vec<String>,
    pub started_at: Option<SystemTime>,
    pub finished_at: Option<SystemTime>,
}

/// Проверяет ацикличность цепочки инициации запусков.
///
/// `chain` — это цепочка инициаторов от текущего запуска вверх по
/// `initiator_run_id` (например `[parent, parent.initiator, …]`). Повтор любого
/// `RunId` означает цикл и недопустим: запуск не может прямо или транзитивно
/// инициировать сам себя (глава3 §3.4.9).
pub fn detect_initiation_cycle(chain: &[RunId]) -> Result<(), DomainError> {
    let mut seen = std::collections::HashSet::new();
    for id in chain {
        if !seen.insert(*id) {
            return Err(DomainError::InitiationCycle);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initiator_run_id_extracts_run_only() {
        assert_eq!(Initiator::Run(RunId::new(7)).run_id(), Some(RunId::new(7)));
        // Пользователь-инициатор обрывает цепочку инициации.
        assert_eq!(Initiator::User(UserId::new(3)).run_id(), None);
    }

    #[test]
    fn empty_chain_has_no_cycle() {
        assert_eq!(detect_initiation_cycle(&[]), Ok(()));
    }

    #[test]
    fn acyclic_chain_is_ok() {
        let chain = [RunId::new(3), RunId::new(2), RunId::new(1)];
        assert_eq!(detect_initiation_cycle(&chain), Ok(()));
    }

    #[test]
    fn repeated_id_is_a_cycle() {
        let chain = [RunId::new(3), RunId::new(2), RunId::new(3)];
        assert_eq!(
            detect_initiation_cycle(&chain),
            Err(DomainError::InitiationCycle)
        );
    }

    #[test]
    fn terminal_statuses_are_succeeded_failed_cancelled() {
        assert!(RunStatus::Succeeded.is_terminal());
        assert!(RunStatus::Failed.is_terminal());
        assert!(RunStatus::Cancelled.is_terminal());
        assert!(!RunStatus::Created.is_terminal());
        assert!(!RunStatus::Queued.is_terminal());
        assert!(!RunStatus::Running.is_terminal());
        assert!(!RunStatus::Paused.is_terminal());
    }

    #[test]
    fn allows_created_queued_running_succeeded() {
        assert_eq!(
            RunStatus::Created.transition(RunStatus::Queued),
            Ok(RunStatus::Queued)
        );
        assert_eq!(
            RunStatus::Queued.transition(RunStatus::Running),
            Ok(RunStatus::Running)
        );
        assert_eq!(
            RunStatus::Running.transition(RunStatus::Succeeded),
            Ok(RunStatus::Succeeded)
        );
    }

    #[test]
    fn allows_pause_resume() {
        assert_eq!(
            RunStatus::Running.transition(RunStatus::Paused),
            Ok(RunStatus::Paused)
        );
        assert_eq!(
            RunStatus::Paused.transition(RunStatus::Running),
            Ok(RunStatus::Running)
        );
    }

    #[test]
    fn allows_cancel_from_any_nonterminal() {
        for from in [
            RunStatus::Created,
            RunStatus::Queued,
            RunStatus::Running,
            RunStatus::Paused,
        ] {
            assert_eq!(
                from.transition(RunStatus::Cancelled),
                Ok(RunStatus::Cancelled),
                "отмена из {} должна быть разрешена",
                from.as_str()
            );
        }
    }

    #[test]
    fn rejects_created_to_running() {
        assert!(matches!(
            RunStatus::Created.transition(RunStatus::Running),
            Err(DomainError::InvalidRunTransition { .. })
        ));
    }

    #[test]
    fn rejects_transitions_from_terminal() {
        for from in [
            RunStatus::Succeeded,
            RunStatus::Failed,
            RunStatus::Cancelled,
        ] {
            assert!(
                matches!(
                    from.transition(RunStatus::Running),
                    Err(DomainError::InvalidRunTransition { .. })
                ),
                "переход из терминального {} должен быть запрещён",
                from.as_str()
            );
        }
    }
}
