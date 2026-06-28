//! Исполнитель задания сборки на узле (мини-use-case над портами).
//!
//! Последовательность: отчёт `running` → `ContainerRuntime::build` →
//! `ImageRegistry::push` → отчёт `done` (со ссылкой) либо `failed` при любой
//! ошибке. Зависит только от портов прикладного слоя и абстракции [`ServerClient`];
//! конкретные адаптеры (Podman, OCI, HTTP) подставляются в композиции (`run`).

use async_trait::async_trait;
use qflow_api_types::ClaimedJobDto;
use qflow_application::ports::{BuildRequest, ContainerRuntime, ImageRegistry, LogSink};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Канал связи узла с управляющим слоем (реализуется через `qflow-client`).
#[async_trait]
pub trait ServerClient: Send + Sync {
    /// Регистрирует узел, возвращает его идентификатор.
    async fn register_node(&self, name: &str, labels: &[String]) -> anyhow::Result<i64>;
    /// Отмечает активность узла.
    async fn heartbeat(&self, node_id: i64) -> anyhow::Result<()>;
    /// Запрашивает задание по меткам узла.
    async fn claim_job(
        &self,
        node_id: i64,
        labels: &[String],
    ) -> anyhow::Result<Option<ClaimedJobDto>>;
    /// Отчитывается о статусе задания (с журналом исполнения для run-заданий).
    async fn report(
        &self,
        job_id: i64,
        status: &str,
        image_ref: Option<&str>,
        logs: &[String],
    ) -> anyhow::Result<()>;
    /// Текущий статус запуска (для согласования: cancelled/paused/running).
    async fn run_status(&self, run_id: i64) -> anyhow::Result<Option<String>>;
}

/// Приёмник построчного журнала (порт [`LogSink`]): живой стрим в реальном
/// времени. `line()` (синхронный) кладёт строку в канал; фоновая задача
/// доставляет строки серверу `running`-отчётами по мере поступления (склеивая
/// лишь уже накопленные), не дожидаясь завершения контейнера. `flush()` досылает
/// остаток и завершает задачу.
pub struct ReportSink {
    tx: Mutex<Option<mpsc::UnboundedSender<String>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl ReportSink {
    pub fn new(job_id: i64, server: Arc<dyn ServerClient>) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let task = tokio::spawn(async move {
            while let Some(first) = rx.recv().await {
                // Склеиваем строки, уже стоящие в очереди, в один отчёт — без
                // задержки для самой первой (живой стрим без шторма запросов).
                let mut batch = vec![first];
                while let Ok(next) = rx.try_recv() {
                    batch.push(next);
                }
                let _ = server.report(job_id, "running", None, &batch).await;
            }
        });
        Self {
            tx: Mutex::new(Some(tx)),
            task: Mutex::new(Some(task)),
        }
    }

    /// Закрывает поток строк и ждёт доставки остатка фоновой задачей.
    pub async fn flush(&self) -> anyhow::Result<()> {
        // Роняем отправитель → `rx.recv()` вернёт `None` → задача завершится.
        drop(self.tx.lock().unwrap().take());
        let task = self.task.lock().unwrap().take();
        if let Some(task) = task {
            task.await.ok();
        }
        Ok(())
    }
}

impl LogSink for ReportSink {
    fn line(&self, line: &str) {
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(line.to_string());
        }
    }
}

/// Исполнитель build-задания.
pub struct ExecuteBuildJob {
    runtime: Arc<dyn ContainerRuntime>,
    registry: Arc<dyn ImageRegistry>,
    server: Arc<dyn ServerClient>,
}

impl ExecuteBuildJob {
    pub fn new(
        runtime: Arc<dyn ContainerRuntime>,
        registry: Arc<dyn ImageRegistry>,
        server: Arc<dyn ServerClient>,
    ) -> Self {
        Self {
            runtime,
            registry,
            server,
        }
    }

    /// Собирает образ задания и докладывает результат серверу.
    pub async fn execute(&self, job: ClaimedJobDto) -> anyhow::Result<()> {
        self.server.report(job.job_id, "running", None, &[]).await?;

        let req = BuildRequest {
            containerfile: job.containerfile.clone(),
            args: job.build_args.clone(),
            context_files: job.context_files.clone(),
            image_ref: job.image_ref.clone(),
        };

        // Журнал сборки стримится построчно в sink и батчем уходит на сервер;
        // терминальный отчёт логи не дублирует (они уже отправлены).
        let sink = ReportSink::new(job.job_id, self.server.clone());
        let built = self.runtime.build(req, &sink).await;
        sink.flush().await?;
        // Причина отказа дописывается в журнал терминальным отчётом, чтобы в UI
        // было видно, почему сборка упала.
        let reason = match built {
            Ok(_) => match self.registry.push(&job.image_ref).await {
                Ok(()) => None,
                Err(e) => Some(format!(
                    "ошибка: образ не отправлен в реестр {}: {e}",
                    job.image_ref
                )),
            },
            Err(e) => Some(format!("ошибка: сбой сборки образа: {e}")),
        };

        match reason {
            None => {
                self.server
                    .report(job.job_id, "done", Some(&job.image_ref), &[])
                    .await?;
            }
            Some(line) => {
                self.server
                    .report(job.job_id, "failed", None, &[line])
                    .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qflow_application::error::AppError;
    use qflow_application::ports::{BuildOutput, RunOutput, RunRequest};
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeRuntime {
        fail: bool,
        builds: Mutex<Vec<String>>,
        last_context: Mutex<Vec<(String, Vec<u8>)>>,
    }
    #[async_trait]
    impl ContainerRuntime for FakeRuntime {
        async fn build(
            &self,
            req: BuildRequest,
            sink: &dyn LogSink,
        ) -> Result<BuildOutput, AppError> {
            self.builds.lock().unwrap().push(req.image_ref.clone());
            *self.last_context.lock().unwrap() = req.context_files.clone();
            if self.fail {
                Err(AppError::Port("сборка упала".into()))
            } else {
                sink.line("STEP 1/2");
                sink.line("STEP 2/2");
                Ok(BuildOutput::default())
            }
        }
        async fn run(&self, _req: RunRequest, _sink: &dyn LogSink) -> Result<RunOutput, AppError> {
            Ok(RunOutput::default())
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
        pushes: Mutex<Vec<String>>,
    }
    #[async_trait]
    impl ImageRegistry for FakeRegistry {
        async fn push(&self, image_ref: &str) -> Result<(), AppError> {
            self.pushes.lock().unwrap().push(image_ref.to_string());
            Ok(())
        }
        async fn pull(&self, _image_ref: &str) -> Result<(), AppError> {
            Ok(())
        }
        async fn exists(&self, _image_ref: &str) -> Result<bool, AppError> {
            Ok(false)
        }
    }

    /// Запись отчёта: `(job_id, статус, image_ref, журнал)`.
    type Report = (i64, String, Option<String>, Vec<String>);

    #[derive(Default)]
    struct FakeServer {
        reports: Mutex<Vec<Report>>,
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
            job_id: i64,
            status: &str,
            image_ref: Option<&str>,
            logs: &[String],
        ) -> anyhow::Result<()> {
            self.reports.lock().unwrap().push((
                job_id,
                status.to_string(),
                image_ref.map(str::to_string),
                logs.to_vec(),
            ));
            Ok(())
        }
        async fn run_status(&self, _run_id: i64) -> anyhow::Result<Option<String>> {
            Ok(None)
        }
    }

    fn job() -> ClaimedJobDto {
        ClaimedJobDto {
            job_id: 42,
            job_type: "build".into(),
            image_id: Some(7),
            containerfile: "FROM x".into(),
            build_args: BTreeMap::new(),
            image_ref: "qflow/7/release:abc".into(),
            run_id: None,
            run_uuid: None,
            command: None,
            workdir: None,
            env: BTreeMap::new(),
            mounts: Vec::new(),
            run_token: None,
            context_files: vec![("train.py".into(), b"print(1)".to_vec())],
        }
    }

    #[tokio::test]
    async fn forwards_context_files_to_runtime() {
        let runtime = Arc::new(FakeRuntime::default());
        let registry = Arc::new(FakeRegistry::default());
        let server = Arc::new(FakeServer::default());
        let uc = ExecuteBuildJob::new(runtime.clone(), registry, server);

        uc.execute(job()).await.unwrap();

        assert_eq!(
            *runtime.last_context.lock().unwrap(),
            vec![("train.py".to_string(), b"print(1)".to_vec())]
        );
    }

    #[tokio::test]
    async fn successful_build_pushes_and_reports_done() {
        let runtime = Arc::new(FakeRuntime::default());
        let registry = Arc::new(FakeRegistry::default());
        let server = Arc::new(FakeServer::default());
        let uc = ExecuteBuildJob::new(runtime.clone(), registry.clone(), server.clone());

        uc.execute(job()).await.unwrap();

        assert_eq!(runtime.builds.lock().unwrap().len(), 1);
        assert_eq!(registry.pushes.lock().unwrap()[0], "qflow/7/release:abc");
        let reports = server.reports.lock().unwrap();
        assert_eq!(reports[0].1, "running");
        // Журнал сборки уходит инкрементальным running-отчётом.
        let streamed = reports
            .iter()
            .find(|r| r.1 == "running" && !r.3.is_empty())
            .expect("running-отчёт с логами");
        assert_eq!(streamed.3, vec!["STEP 1/2", "STEP 2/2"]);
        // Терминальный отчёт — done со ссылкой и без дублирования логов.
        let done = reports.last().unwrap();
        assert_eq!(done.1, "done");
        assert_eq!(done.2.as_deref(), Some("qflow/7/release:abc"));
        assert!(done.3.is_empty());
    }

    /// Строка должна уходить серверу `running`-отчётом сразу, не дожидаясь
    /// `flush()` — иначе журнал в UI не живой (приходит одним батчем в конце).
    #[tokio::test]
    async fn report_sink_streams_line_before_flush() {
        let server = Arc::new(FakeServer::default());
        let sink = ReportSink::new(99, server.clone());
        sink.line("первая");

        // Ждём доставки фоновой задачей — flush ещё не вызывался.
        let mut delivered = false;
        for _ in 0..200 {
            if !server.reports.lock().unwrap().is_empty() {
                delivered = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(delivered, "строка не доставлена до flush");
        let reports = server.reports.lock().unwrap();
        assert_eq!(reports[0].1, "running");
        assert!(reports[0].3.contains(&"первая".to_string()));
    }

    /// `flush()` досылает остаток и завершает фоновую задачу; весь журнал
    /// приходит `running`-отчётами в исходном порядке.
    #[tokio::test]
    async fn report_sink_delivers_all_lines_in_order() {
        let server = Arc::new(FakeServer::default());
        let sink = ReportSink::new(99, server.clone());
        sink.line("a");
        sink.line("b");
        sink.flush().await.unwrap();
        // Повторный flush после завершения безопасен и ничего не шлёт.
        sink.flush().await.unwrap();

        let reports = server.reports.lock().unwrap();
        let lines: Vec<String> = reports
            .iter()
            .flat_map(|r| {
                assert_eq!(r.1, "running");
                r.3.clone()
            })
            .collect();
        assert_eq!(lines, vec!["a", "b"]);
    }

    #[tokio::test]
    async fn failed_build_reports_failed_and_skips_push() {
        let runtime = Arc::new(FakeRuntime {
            fail: true,
            ..Default::default()
        });
        let registry = Arc::new(FakeRegistry::default());
        let server = Arc::new(FakeServer::default());
        let uc = ExecuteBuildJob::new(runtime, registry.clone(), server.clone());

        uc.execute(job()).await.unwrap();

        assert!(registry.pushes.lock().unwrap().is_empty());
        let reports = server.reports.lock().unwrap();
        let failed = reports.last().unwrap();
        assert_eq!(failed.1, "failed");
        // Причина (сбой сборки) уходит в журнал.
        assert!(failed.3.iter().any(|l| l.contains("сбой сборки образа")));
    }
}
