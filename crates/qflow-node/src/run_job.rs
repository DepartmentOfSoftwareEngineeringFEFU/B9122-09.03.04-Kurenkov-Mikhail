//! Исполнитель задания запуска на узле (мини-use-case над портами).
//!
//! Последовательность: отчёт `running` → `ImageRegistry::pull` →
//! `ContainerRuntime::run` (из зафиксированного контекста запуска) → отчёт
//! `done`/`failed` с журналом исполнения. Конкретные адаптеры (Podman, OCI, HTTP)
//! подставляются в композиции (`run`).

use crate::build_job::{ReportSink, ServerClient};
use qflow_api_types::ClaimedJobDto;
use qflow_application::ports::{ContainerRuntime, ImageRegistry, RunRequest};
use std::sync::Arc;

/// Исполнитель run-задания.
pub struct ExecuteRunJob {
    runtime: Arc<dyn ContainerRuntime>,
    registry: Arc<dyn ImageRegistry>,
    server: Arc<dyn ServerClient>,
    /// Базовый адрес управляющего слоя — прокидывается в контейнер (`QFLOW_API`),
    /// чтобы код задачи мог обращаться к SDK.
    api_base: String,
}

impl ExecuteRunJob {
    pub fn new(
        runtime: Arc<dyn ContainerRuntime>,
        registry: Arc<dyn ImageRegistry>,
        server: Arc<dyn ServerClient>,
        api_base: impl Into<String>,
    ) -> Self {
        Self {
            runtime,
            registry,
            server,
            api_base: api_base.into(),
        }
    }

    /// Исполняет контейнер задания и докладывает результат серверу.
    pub async fn execute(&self, job: ClaimedJobDto) -> anyhow::Result<()> {
        self.server.report(job.job_id, "running", None, &[]).await?;

        // Образ обеспечен заранее (reuse|build); узел лишь забирает его из реестра.
        if let Err(e) = self.registry.pull(&job.image_ref).await {
            let reason = format!("ошибка: образ не получен из реестра {}: {e}", job.image_ref);
            self.server
                .report(job.job_id, "failed", None, &[reason])
                .await?;
            return Ok(());
        }

        // Имя контейнера и идентификатор запуска для SDK — глобальный uuid запуска
        // (стабилен, не зависит от внутреннего id); у build-задания uuid нет —
        // откатываемся на внутренний id/номер задания.
        let container_name = match &job.run_uuid {
            Some(uuid) => format!("qflow-run-{uuid}"),
            None => format!("qflow-run-{}", job.run_id.unwrap_or(job.job_id)),
        };
        // Прокидываем контекст SDK в контейнер: run-scoped токен, uuid запуска, адрес API.
        let mut env = job.env.clone();
        if let Some(token) = &job.run_token {
            env.insert("QFLOW_RUN_TOKEN".to_string(), token.clone());
        }
        if let Some(run_uuid) = &job.run_uuid {
            env.insert("QFLOW_RUN_ID".to_string(), run_uuid.clone());
        } else if let Some(run_id) = job.run_id {
            env.insert("QFLOW_RUN_ID".to_string(), run_id.to_string());
        }
        env.insert("QFLOW_API".to_string(), self.api_base.clone());
        // Источник bind-монтирования должен существовать на хосте до запуска
        // контейнера. Узел владеет исполнением на хосте — создаёт каталоги сам
        // (в т.ч. каталог вывода запуска `{run_files_dir}/{run_uuid}`, который
        // сервер раздаёт по `GET /runs/{id}/file/{path}`).
        for (source, _target) in &job.mounts {
            if let Err(e) = std::fs::create_dir_all(source) {
                eprintln!("предупреждение: не удалось создать каталог монтирования {source}: {e}");
            }
        }
        let req = RunRequest {
            image_ref: job.image_ref.clone(),
            command: job.command.clone(),
            workdir: job.workdir.clone(),
            env,
            mounts: job.mounts.clone(),
            container_name,
        };

        // Журнал исполнения стримится построчно в sink и батчем уходит на сервер;
        // терминальный отчёт логи не дублирует.
        let sink = ReportSink::new(job.job_id, self.server.clone());
        let result = self.runtime.run(req, &sink).await;
        sink.flush().await?;
        match result {
            Ok(out) if out.success => {
                self.server.report(job.job_id, "done", None, &[]).await?;
            }
            // Причина отказа дописывается в журнал терминальным отчётом, чтобы в UI
            // было видно, почему запуск упал (для ненулевого кода детали — уже выше
            // в построчном журнале контейнера).
            Ok(_) => {
                let reason = "ошибка: контейнер завершился с ненулевым кодом".to_string();
                self.server
                    .report(job.job_id, "failed", None, &[reason])
                    .await?;
            }
            Err(e) => {
                let reason = format!("ошибка: сбой исполнения контейнера: {e}");
                self.server
                    .report(job.job_id, "failed", None, &[reason])
                    .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use qflow_application::error::AppError;
    use qflow_application::ports::{BuildOutput, BuildRequest, LogSink, RunOutput};
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeRuntime {
        success: bool,
        last_env: Mutex<BTreeMap<String, String>>,
    }
    impl FakeRuntime {
        fn ok() -> Self {
            Self {
                success: true,
                ..Default::default()
            }
        }
        fn fail() -> Self {
            Self {
                success: false,
                ..Default::default()
            }
        }
    }
    #[async_trait]
    impl ContainerRuntime for FakeRuntime {
        async fn build(
            &self,
            _req: BuildRequest,
            _sink: &dyn LogSink,
        ) -> Result<BuildOutput, AppError> {
            unimplemented!()
        }
        async fn run(&self, req: RunRequest, sink: &dyn LogSink) -> Result<RunOutput, AppError> {
            *self.last_env.lock().unwrap() = req.env.clone();
            sink.line("обучение завершено");
            Ok(RunOutput {
                success: self.success,
                logs: vec!["обучение завершено".to_string()],
            })
        }
        async fn stop(&self, _c: &str) -> Result<(), AppError> {
            Ok(())
        }
        async fn pause(&self, _c: &str) -> Result<(), AppError> {
            Ok(())
        }
        async fn resume(&self, _c: &str) -> Result<(), AppError> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeRegistry {
        fail_pull: bool,
    }
    #[async_trait]
    impl ImageRegistry for FakeRegistry {
        async fn push(&self, _r: &str) -> Result<(), AppError> {
            Ok(())
        }
        async fn pull(&self, _r: &str) -> Result<(), AppError> {
            if self.fail_pull {
                Err(AppError::Port("pull упал".into()))
            } else {
                Ok(())
            }
        }
        async fn exists(&self, _r: &str) -> Result<bool, AppError> {
            Ok(true)
        }
    }

    #[derive(Default)]
    struct FakeServer {
        reports: Mutex<Vec<(String, Vec<String>)>>,
    }
    #[async_trait]
    impl ServerClient for FakeServer {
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
            _job_id: i64,
            status: &str,
            _image_ref: Option<&str>,
            logs: &[String],
        ) -> anyhow::Result<()> {
            self.reports
                .lock()
                .unwrap()
                .push((status.to_string(), logs.to_vec()));
            Ok(())
        }
        async fn run_status(&self, _run_id: i64) -> anyhow::Result<Option<String>> {
            Ok(None)
        }
    }

    fn run_job() -> ClaimedJobDto {
        ClaimedJobDto {
            job_id: 5,
            job_type: "run".into(),
            image_id: None,
            containerfile: String::new(),
            build_args: BTreeMap::new(),
            image_ref: "qflow/1/release:abc".into(),
            run_id: Some(9),
            run_uuid: Some("run-uuid-9".into()),
            command: Some(vec!["python".into(), "train.py".into()]),
            workdir: Some("/app".into()),
            env: BTreeMap::new(),
            mounts: Vec::new(),
            run_token: Some("run-tok".into()),
            context_files: Vec::new(),
        }
    }

    #[tokio::test]
    async fn successful_run_reports_done_with_logs() {
        let server = Arc::new(FakeServer::default());
        let uc = ExecuteRunJob::new(
            Arc::new(FakeRuntime::ok()),
            Arc::new(FakeRegistry::default()),
            server.clone(),
            "http://srv",
        );
        uc.execute(run_job()).await.unwrap();

        let reports = server.reports.lock().unwrap();
        assert_eq!(reports[0].0, "running");
        // Журнал исполнения приходит инкрементальным running-отчётом.
        let streamed = reports
            .iter()
            .find(|(s, l)| s == "running" && !l.is_empty())
            .expect("running-отчёт с логами");
        assert_eq!(streamed.1, vec!["обучение завершено"]);
        // Терминальный отчёт — done без дублирования логов.
        let done = reports.last().unwrap();
        assert_eq!(done.0, "done");
        assert!(done.1.is_empty());
    }

    #[tokio::test]
    async fn injects_sdk_context_into_container_env() {
        let server = Arc::new(FakeServer::default());
        let runtime = Arc::new(FakeRuntime::ok());
        let uc = ExecuteRunJob::new(
            runtime.clone(),
            Arc::new(FakeRegistry::default()),
            server.clone(),
            "http://srv",
        );
        uc.execute(run_job()).await.unwrap();
        let env = runtime.last_env.lock().unwrap();
        assert_eq!(
            env.get("QFLOW_RUN_TOKEN").map(String::as_str),
            Some("run-tok")
        );
        assert_eq!(
            env.get("QFLOW_RUN_ID").map(String::as_str),
            Some("run-uuid-9")
        );
        assert_eq!(env.get("QFLOW_API").map(String::as_str), Some("http://srv"));
    }

    #[tokio::test]
    async fn nonzero_exit_reports_failed() {
        let server = Arc::new(FakeServer::default());
        let uc = ExecuteRunJob::new(
            Arc::new(FakeRuntime::fail()),
            Arc::new(FakeRegistry::default()),
            server.clone(),
            "http://srv",
        );
        uc.execute(run_job()).await.unwrap();
        let reports = server.reports.lock().unwrap();
        let failed = reports.last().unwrap();
        assert_eq!(failed.0, "failed");
        // Причина отказа уходит в журнал.
        assert!(failed.1.iter().any(|l| l.contains("ненулевым кодом")));
    }

    #[tokio::test]
    async fn pull_failure_reports_failed_and_skips_run() {
        let server = Arc::new(FakeServer::default());
        let uc = ExecuteRunJob::new(
            Arc::new(FakeRuntime::ok()),
            Arc::new(FakeRegistry { fail_pull: true }),
            server.clone(),
            "http://srv",
        );
        uc.execute(run_job()).await.unwrap();
        let reports = server.reports.lock().unwrap();
        let failed = reports.last().unwrap();
        assert_eq!(failed.0, "failed");
        // Причина (образ не получен из реестра) уходит в журнал.
        assert!(failed.1.iter().any(|l| l.contains("не получен из реестра")));
    }
}
