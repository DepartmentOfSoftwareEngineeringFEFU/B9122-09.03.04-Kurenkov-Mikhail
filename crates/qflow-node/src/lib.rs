//! Агент узла исполнения (data plane). Точка входа — [`run`].
//! Цикл: опрос заданий у управляющего слоя → сборка в контейнере (через
//! `ContainerRuntime`) → публикация в реестр (`ImageRegistry`) → отчёт о статусе.
//!
//! Это композиционный crate: конкретные адаптеры (`PodmanRuntime`, `OciRegistry`,
//! HTTP-клиент) встречаются с use-case'ом узла только здесь.

pub mod build_job;
pub mod reconcile;
pub mod run_job;

pub use build_job::{ExecuteBuildJob, ServerClient};
pub use reconcile::{reconcile_all, ActiveRuns};
pub use run_job::ExecuteRunJob;

use async_trait::async_trait;
use qflow_api_types::ClaimedJobDto;
use qflow_application::ports::{ContainerRuntime, ImageRegistry};
use qflow_client::Client;
use qflow_infrastructure::{OciRegistry, PodmanRuntime};
use std::sync::Arc;
use std::time::Duration;

/// Конфигурация агента узла.
#[derive(Debug, Clone)]
pub struct NodeConfig {
    /// Базовый URL управляющего слоя.
    pub server: String,
    /// Токен сессии (узел обращается к защищённым эндпоинтам).
    pub token: String,
    /// Имя узла (идентификатор для регистрации).
    pub node_name: String,
    /// Метки узла (какие задания он может исполнять).
    pub labels: Vec<String>,
    /// Период опроса при пустой очереди.
    pub poll_interval: Duration,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            server: "http://127.0.0.1:8080".to_string(),
            token: String::new(),
            node_name: "node".to_string(),
            labels: Vec::new(),
            poll_interval: Duration::from_secs(2),
        }
    }
}

/// HTTP-реализация [`ServerClient`] поверх `qflow-client`.
struct HttpServerClient {
    client: Client,
}

#[async_trait]
impl ServerClient for HttpServerClient {
    async fn register_node(&self, name: &str, labels: &[String]) -> anyhow::Result<i64> {
        self.client.register_node(name, labels).await
    }
    async fn heartbeat(&self, node_id: i64) -> anyhow::Result<()> {
        self.client.heartbeat(node_id).await
    }
    async fn claim_job(
        &self,
        node_id: i64,
        labels: &[String],
    ) -> anyhow::Result<Option<ClaimedJobDto>> {
        self.client.claim_job(node_id, labels).await
    }
    async fn report(
        &self,
        job_id: i64,
        status: &str,
        image_ref: Option<&str>,
        logs: &[String],
    ) -> anyhow::Result<()> {
        self.client
            .report_job_status(job_id, status, image_ref, logs)
            .await
    }
    async fn run_status(&self, run_id: i64) -> anyhow::Result<Option<String>> {
        Ok(Some(self.client.get_run(run_id).await?.status))
    }
}

/// Запуск агента узла: регистрация и бесконечный цикл опроса/сборки.
pub async fn run(config: NodeConfig) -> anyhow::Result<()> {
    let client = Client::new(&config.server).with_token(&config.token);
    let server: Arc<dyn ServerClient> = Arc::new(HttpServerClient { client });
    let runtime: Arc<dyn ContainerRuntime> = Arc::new(PodmanRuntime::new());
    let registry: Arc<dyn ImageRegistry> = Arc::new(OciRegistry::new());
    let build_executor = ExecuteBuildJob::new(runtime.clone(), registry.clone(), server.clone());
    let run_executor = Arc::new(ExecuteRunJob::new(
        runtime.clone(),
        registry,
        server.clone(),
        config.server.clone(),
    ));
    // Активные run-задания: claim-цикл периодически согласует их статус с сервером.
    let active = Arc::new(ActiveRuns::default());

    let node_id = server
        .register_node(&config.node_name, &config.labels)
        .await?;
    println!("Узел '{}' зарегистрирован (id={node_id})", config.node_name);

    loop {
        let _ = server.heartbeat(node_id).await;
        // Согласование активных запусков: cancelled→stop, paused→pause, running→resume.
        let _ = reconcile_all(&active, server.as_ref(), runtime.as_ref()).await;
        // Запрос задания не должен ронять агент: транзиентная ошибка сервера
        // (например, занятая БД под нагрузкой WAL) — логируем, ждём, повторяем.
        // Иначе мёртвый узел оставит задания в очереди навсегда.
        let claimed = match server.claim_job(node_id, &config.labels).await {
            Ok(c) => c,
            Err(e) => {
                eprintln!("запрос задания не удался (повтор): {e:#}");
                tokio::time::sleep(config.poll_interval).await;
                continue;
            }
        };
        match claimed {
            Some(job) => match job.job_type.as_str() {
                "run" => {
                    println!(
                        "Получено задание запуска {} → {}",
                        job.job_id, job.image_ref
                    );
                    // Run-задание исполняется в фоне — claim-цикл не блокируется
                    // выполнением контейнера и продолжает heartbeat/reconcile.
                    let run_id = job.run_id;
                    if let Some(rid) = run_id {
                        active.insert(rid);
                    }
                    let exec = run_executor.clone();
                    let active = active.clone();
                    tokio::spawn(async move {
                        if let Err(e) = exec.execute(job).await {
                            eprintln!("run-задание упало: {e:#}");
                        }
                        if let Some(rid) = run_id {
                            active.remove(rid);
                        }
                    });
                }
                _ => {
                    println!("Получено задание сборки {} → {}", job.job_id, job.image_ref);
                    if let Err(e) = build_executor.execute(job).await {
                        eprintln!("сборочное задание упало: {e:#}");
                    }
                }
            },
            None => tokio::time::sleep(config.poll_interval).await,
        }
    }
}
