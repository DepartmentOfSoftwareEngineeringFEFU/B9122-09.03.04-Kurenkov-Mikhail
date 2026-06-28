//! Согласование (reconciliation) активных run-заданий узла с управляющим слоем.
//!
//! Узел исполняет контейнер запуска в фоне (`tokio::spawn`), а claim-цикл
//! периодически опрашивает статус каждого активного запуска (`GET /runs/{id}`).
//! По расхождению статуса применяется управляющее действие к контейнеру:
//! `cancelled` → `stop`, `paused` → `pause`, `running` (после паузы) → `resume`.
//! Решение вынесено в чистую [`decide`] ради тестируемости в изоляции.

use crate::build_job::ServerClient;
use qflow_application::ports::ContainerRuntime;
use std::collections::HashMap;
use std::sync::Mutex;

/// Управляющее действие над контейнером запуска.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileAction {
    /// Действие не требуется (статус совпадает с применённым).
    None,
    /// Остановить контейнер.
    Stop,
    /// Приостановить контейнер.
    Pause,
    /// Возобновить приостановленный контейнер.
    Resume,
}

/// Чистое решение: по статусу запуска с сервера и ранее применённому действию
/// узла определяет, что сделать с контейнером. Гарантирует ровно одно действие
/// на переход (повторный `cancelled` после `stop` уже не действует).
pub fn decide(status: &str, last_applied: &str) -> ReconcileAction {
    match status {
        "cancelled" if last_applied != "cancelled" => ReconcileAction::Stop,
        "paused" if last_applied != "paused" => ReconcileAction::Pause,
        "running" if last_applied == "paused" => ReconcileAction::Resume,
        _ => ReconcileAction::None,
    }
}

/// Реестр активных run-заданий узла: `run_id → последнее применённое действие`.
/// Контейнер всегда стартует в состоянии `running`.
#[derive(Default)]
pub struct ActiveRuns {
    inner: Mutex<HashMap<i64, String>>,
}

impl ActiveRuns {
    /// Регистрирует начатый запуск (исходное состояние — `running`).
    pub fn insert(&self, run_id: i64) {
        self.inner
            .lock()
            .unwrap()
            .insert(run_id, "running".to_string());
    }

    /// Снимает запуск с учёта (контейнер завершился).
    pub fn remove(&self, run_id: i64) {
        self.inner.lock().unwrap().remove(&run_id);
    }

    fn ids(&self) -> Vec<i64> {
        self.inner.lock().unwrap().keys().copied().collect()
    }

    fn last_applied(&self, run_id: i64) -> String {
        self.inner
            .lock()
            .unwrap()
            .get(&run_id)
            .cloned()
            .unwrap_or_default()
    }

    fn set_applied(&self, run_id: i64, applied: &str) {
        if let Some(slot) = self.inner.lock().unwrap().get_mut(&run_id) {
            *slot = applied.to_string();
        }
    }
}

/// Опрашивает статус каждого активного запуска и применяет управляющее действие
/// к его контейнеру. Сбои опроса/управления не валят узел (мягко игнорируются).
pub async fn reconcile_all(
    active: &ActiveRuns,
    server: &dyn ServerClient,
    runtime: &dyn ContainerRuntime,
) -> anyhow::Result<()> {
    for run_id in active.ids() {
        let status = match server.run_status(run_id).await {
            Ok(Some(s)) => s,
            _ => continue,
        };
        let container = format!("qflow-run-{run_id}");
        match decide(&status, &active.last_applied(run_id)) {
            ReconcileAction::Stop => {
                let _ = runtime.stop(&container).await;
                active.set_applied(run_id, "cancelled");
            }
            ReconcileAction::Pause => {
                let _ = runtime.pause(&container).await;
                active.set_applied(run_id, "paused");
            }
            ReconcileAction::Resume => {
                let _ = runtime.resume(&container).await;
                active.set_applied(run_id, "running");
            }
            ReconcileAction::None => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use qflow_api_types::ClaimedJobDto;
    use qflow_application::error::AppError;
    use qflow_application::ports::{BuildOutput, BuildRequest, LogSink, RunOutput, RunRequest};
    use std::sync::Arc;

    #[test]
    fn decide_maps_status_transitions() {
        assert_eq!(decide("cancelled", "running"), ReconcileAction::Stop);
        assert_eq!(decide("paused", "running"), ReconcileAction::Pause);
        assert_eq!(decide("running", "paused"), ReconcileAction::Resume);
        // Уже применённые — без повторного действия.
        assert_eq!(decide("cancelled", "cancelled"), ReconcileAction::None);
        assert_eq!(decide("paused", "paused"), ReconcileAction::None);
        assert_eq!(decide("running", "running"), ReconcileAction::None);
    }

    #[derive(Default)]
    struct FakeRuntime {
        stops: Mutex<usize>,
    }
    #[async_trait]
    impl ContainerRuntime for FakeRuntime {
        async fn build(&self, _r: BuildRequest, _s: &dyn LogSink) -> Result<BuildOutput, AppError> {
            unimplemented!()
        }
        async fn run(&self, _r: RunRequest, _s: &dyn LogSink) -> Result<RunOutput, AppError> {
            unimplemented!()
        }
        async fn stop(&self, _c: &str) -> Result<(), AppError> {
            *self.stops.lock().unwrap() += 1;
            Ok(())
        }
        async fn pause(&self, _c: &str) -> Result<(), AppError> {
            Ok(())
        }
        async fn resume(&self, _c: &str) -> Result<(), AppError> {
            Ok(())
        }
    }

    struct CancellingServer;
    #[async_trait]
    impl ServerClient for CancellingServer {
        async fn register_node(&self, _n: &str, _l: &[String]) -> anyhow::Result<i64> {
            Ok(1)
        }
        async fn heartbeat(&self, _id: i64) -> anyhow::Result<()> {
            Ok(())
        }
        async fn claim_job(
            &self,
            _id: i64,
            _l: &[String],
        ) -> anyhow::Result<Option<ClaimedJobDto>> {
            Ok(None)
        }
        async fn report(
            &self,
            _j: i64,
            _s: &str,
            _i: Option<&str>,
            _l: &[String],
        ) -> anyhow::Result<()> {
            Ok(())
        }
        async fn run_status(&self, _run_id: i64) -> anyhow::Result<Option<String>> {
            Ok(Some("cancelled".to_string()))
        }
    }

    #[tokio::test]
    async fn cancelled_run_is_stopped_exactly_once() {
        let active = ActiveRuns::default();
        active.insert(9);
        let server = CancellingServer;
        let runtime = Arc::new(FakeRuntime::default());

        // Два прохода согласования — stop должен сработать ровно один раз.
        reconcile_all(&active, &server, runtime.as_ref())
            .await
            .unwrap();
        reconcile_all(&active, &server, runtime.as_ref())
            .await
            .unwrap();

        assert_eq!(*runtime.stops.lock().unwrap(), 1);
    }
}
