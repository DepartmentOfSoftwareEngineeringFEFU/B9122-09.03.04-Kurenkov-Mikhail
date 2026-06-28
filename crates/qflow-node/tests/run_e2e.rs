//! Сквозной тест (fake-runtime, in-process): сборка образа → создание
//! запуска → run-задание → узел (`ExecuteRunJob` поверх реального HTTP-клиента)
//! исполнил через fake-`ContainerRuntime` → запуск `succeeded` + журнал.
//!
//! Дополнительно проверяется авто-цепочка build→run: запуск, созданный до готовности
//! образа, после завершения сборки сам переходит в `queued`.
//!
//! Podman не задействован: среда выполнения и реестр — fake-адаптеры.

use async_trait::async_trait;
use qflow_api_types::{ClaimedJobDto, GatewayOp, GatewayResult, SessionServerMsg};
use qflow_application::error::AppError;
use qflow_application::ports::{
    BuildOutput, BuildRequest, ContainerRuntime, ImageRegistry, LogSink, RunOutput, RunRequest,
};
use qflow_client::Client;
use qflow_infrastructure::session::SessionHandle;
use qflow_infrastructure::{
    db, Argon2PasswordHasher, BroadcastPublisher, BusRegistry, CliRepoGateway, FsBlobStore,
    JwtTokenService, SessionRegistry, Sha256Hasher, SqliteArtifactRepository,
    SqliteImageRepository, SqliteJobQueue, SqliteNodeRegistry, SqliteProjectRepository,
    SqliteRepoRepository, SqliteRunRepository, SqliteTaskRepository, SqliteTokenDenylist,
    SqliteUserRepository, SystemClock,
};
use qflow_node::{ExecuteBuildJob, ExecuteRunJob, ServerClient};
use qflow_server::{router, AppState};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const YAML: &str = r#"
name: strategies/train
build:
  containerfile: ./Containerfile
run:
  command: ["python", "train.py"]
parameters:
  - name: epochs
    type: int
    min: 1
    max: 100
    default: 10
profiles:
  - name: release
"#;

async fn spawn_server() -> (String, Arc<SessionRegistry>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}/test.db", dir.path().display());
    let pool = db::connect(&url).await.unwrap();

    let users = Arc::new(SqliteUserRepository::new(pool.clone()));
    let denylist = Arc::new(SqliteTokenDenylist::new(pool.clone()));
    let projects = Arc::new(SqliteProjectRepository::new(pool.clone()));
    let repos = Arc::new(SqliteRepoRepository::new(pool.clone()));
    let tasks = Arc::new(SqliteTaskRepository::new(pool.clone()));
    let artifacts = Arc::new(SqliteArtifactRepository::new(pool.clone()));
    let images = Arc::new(SqliteImageRepository::new(pool.clone()));
    let runs = Arc::new(SqliteRunRepository::new(pool.clone()));
    let jobs = Arc::new(SqliteJobQueue::new(pool.clone()));
    let nodes = Arc::new(SqliteNodeRegistry::new(pool.clone()));
    let content_hasher = Arc::new(Sha256Hasher);
    let clock = Arc::new(SystemClock);
    let blobs = Arc::new(FsBlobStore::new(
        dir.path().join("blobs"),
        Arc::new(Sha256Hasher),
    ));
    let registry = Arc::new(SessionRegistry::default());
    let gateway = Arc::new(CliRepoGateway::new(registry.clone()));
    let hasher = Arc::new(Argon2PasswordHasher);
    let tokens = Arc::new(JwtTokenService::new(
        b"run-e2e-secret",
        Duration::from_secs(3600),
        Arc::new(SystemClock),
    ));
    let state = AppState::new(
        users,
        hasher,
        tokens,
        denylist,
        projects,
        repos,
        tasks,
        gateway,
        artifacts,
        blobs,
        images,
        runs,
        jobs,
        nodes,
        content_hasher,
        clock,
        registry.clone(),
        Arc::new(BroadcastPublisher::new()),
        Arc::new(BusRegistry::default()),
        String::new(),
        dir.path().join("runs").to_string_lossy().into_owned(),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    (format!("http://{addr}"), registry, dir)
}

fn spawn_fake_session(registry: &SessionRegistry, repo_id: i64) {
    let (handle, mut rx) = registry.register(repo_id);
    let handle: Arc<SessionHandle> = handle;
    tokio::spawn(async move {
        while let Some(SessionServerMsg::Request { request_id, op }) = rx.recv().await {
            let result = match op {
                GatewayOp::FileInWorkdir { .. } => GatewayResult::File {
                    content: Some(YAML.to_string()),
                },
                GatewayOp::HasUncommittedChanges => GatewayResult::Dirty { dirty: false },
                GatewayOp::ListCommits => GatewayResult::Commits { commits: vec![] },
                GatewayOp::TreeInWorkdir => GatewayResult::Tree {
                    files: vec![("Containerfile".into(), b"FROM busybox".to_vec())],
                },
            };
            handle.resolve(request_id, result);
        }
    });
}

// --- fake-адаптеры узла ---

#[derive(Default)]
struct FakeRuntime;
#[async_trait]
impl ContainerRuntime for FakeRuntime {
    async fn build(
        &self,
        _req: BuildRequest,
        _sink: &dyn LogSink,
    ) -> Result<BuildOutput, AppError> {
        Ok(BuildOutput::default())
    }
    async fn run(&self, req: RunRequest, sink: &dyn LogSink) -> Result<RunOutput, AppError> {
        // Журнал отражает прокинутый параметр epochs (env), стримится построчно.
        let epochs = req.env.get("epochs").cloned().unwrap_or_default();
        sink.line(&format!("epochs={epochs}"));
        sink.line("готово");
        Ok(RunOutput {
            success: true,
            logs: vec![format!("epochs={epochs}"), "готово".to_string()],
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
struct FakeRegistry;
#[async_trait]
impl ImageRegistry for FakeRegistry {
    async fn push(&self, _image_ref: &str) -> Result<(), AppError> {
        Ok(())
    }
    async fn pull(&self, _image_ref: &str) -> Result<(), AppError> {
        Ok(())
    }
    async fn exists(&self, _image_ref: &str) -> Result<bool, AppError> {
        Ok(false)
    }
}

struct HttpServer(Client);
#[async_trait]
impl ServerClient for HttpServer {
    async fn register_node(&self, name: &str, labels: &[String]) -> anyhow::Result<i64> {
        self.0.register_node(name, labels).await
    }
    async fn heartbeat(&self, node_id: i64) -> anyhow::Result<()> {
        self.0.heartbeat(node_id).await
    }
    async fn claim_job(
        &self,
        node_id: i64,
        labels: &[String],
    ) -> anyhow::Result<Option<ClaimedJobDto>> {
        self.0.claim_job(node_id, labels).await
    }
    async fn report(
        &self,
        job_id: i64,
        status: &str,
        image_ref: Option<&str>,
        logs: &[String],
    ) -> anyhow::Result<()> {
        self.0
            .report_job_status(job_id, status, image_ref, logs)
            .await
    }
    async fn run_status(&self, run_id: i64) -> anyhow::Result<Option<String>> {
        Ok(Some(self.0.get_run(run_id).await?.status))
    }
}

/// Регистрирует задачу и возвращает её id (с активной fake-сессией репозитория).
async fn setup_task(base: &str, registry: &SessionRegistry) -> (Client, i64) {
    let anon = Client::new(base);
    anon.register("alice", "secret").await.unwrap();
    let token = anon.login("alice", "secret").await.unwrap();
    let client = Client::new(base).with_token(&token);
    let project = client.create_project("proj").await.unwrap();
    let repo = client.register_repo("demo", "/code", "c0").await.unwrap();
    spawn_fake_session(registry, repo.id);
    let task = client
        .register_task(project.id, repo.id, "qflow.yaml")
        .await
        .unwrap();
    (client, task.id)
}

/// Узел забирает и исполняет одно задание (диспетчеризация по типу).
async fn drain_one_job(server: &Arc<HttpServer>, node_id: i64) {
    let job = server
        .claim_job(node_id, &[])
        .await
        .unwrap()
        .expect("задание выдано");
    if job.job_type == "run" {
        ExecuteRunJob::new(
            Arc::new(FakeRuntime),
            Arc::new(FakeRegistry),
            server.clone(),
            "http://test",
        )
        .execute(job)
        .await
        .unwrap();
    } else {
        ExecuteBuildJob::new(
            Arc::new(FakeRuntime),
            Arc::new(FakeRegistry),
            server.clone(),
        )
        .execute(job)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn node_runs_queued_run_to_succeeded() {
    let (base, registry, _dir) = spawn_server().await;
    let (client, task_id) = setup_task(&base, &registry).await;

    // Готовим образ: сборка через fake-runtime.
    let image = client.ensure_image(task_id, "release").await.unwrap();
    assert_eq!(image.status, "pending");

    let server = Arc::new(HttpServer(
        Client::new(&base).with_token(client.token.clone().unwrap()),
    ));
    let node_id = server.register_node("n1", &[]).await.unwrap();
    drain_one_job(&server, node_id).await; // build
    assert_eq!(client.get_image(image.id).await.unwrap().status, "ready");

    // Создаём запуск — образ готов, run-задание сразу в очереди.
    let mut params = BTreeMap::new();
    params.insert("epochs".to_string(), qflow_api_types::ParamValueDto::Int(7));
    let run = client.create_run(task_id, "release", params).await.unwrap();
    assert_eq!(run.status, "queued");

    // Узел исполняет run-задание.
    drain_one_job(&server, node_id).await;

    let done = client.get_run(run.id).await.unwrap();
    assert_eq!(done.status, "succeeded");
    let logs = client.run_logs(run.id).await.unwrap();
    assert!(logs.contains(&"epochs=7".to_string()), "журнал: {logs:?}");
}

#[tokio::test]
async fn run_created_before_image_chains_after_build() {
    let (base, registry, _dir) = spawn_server().await;
    let (client, task_id) = setup_task(&base, &registry).await;

    // Создаём запуск ДО готовности образа: EnsureImage поставит build, run ждёт.
    let run = client
        .create_run(task_id, "release", BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(run.status, "created");

    let server = Arc::new(HttpServer(
        Client::new(&base).with_token(client.token.clone().unwrap()),
    ));
    let node_id = server.register_node("n1", &[]).await.unwrap();

    // Узел исполняет build-задание → авто-цепочка ставит run в очередь.
    drain_one_job(&server, node_id).await; // build
    assert_eq!(client.get_run(run.id).await.unwrap().status, "queued");

    // Затем исполняет появившееся run-задание.
    drain_one_job(&server, node_id).await; // run
    assert_eq!(client.get_run(run.id).await.unwrap().status, "succeeded");
}
