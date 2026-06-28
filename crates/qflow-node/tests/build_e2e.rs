//! Сквозной тест (fake-runtime, in-process): запрос сборки → задание →
//! узел (use-case `ExecuteBuildJob` поверх реального HTTP-клиента) забрал и
//! «собрал» через fake-`ContainerRuntime` → образ `Ready` + алиас `latest-‹профиль›`.
//!
//! Podman не задействован: среда выполнения и реестр — fake-адаптеры. Реальная
//! сборка проверяется отдельно под feature `podman-tests` (см. PodmanRuntime).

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
use qflow_node::{ExecuteBuildJob, ServerClient};
use qflow_server::{router, AppState};
use std::sync::Arc;
use std::time::Duration;

const YAML: &str = r#"
name: strategies/train
build:
  containerfile: ./Containerfile
profiles:
  - name: release
"#;

/// Поднимает сервер на эфемерном порту, возвращает базовый URL и реестр сессий.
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
        b"node-e2e-secret",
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
        String::new(),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    (format!("http://{addr}"), registry, dir)
}

/// Фейковая сессия CLI: отдаёт Containerfile-«содержимое» и чистое дерево.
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
                    files: vec![
                        ("Containerfile".into(), b"FROM busybox".to_vec()),
                        ("train.py".into(), b"print(1)".to_vec()),
                    ],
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

/// `ServerClient` поверх реального HTTP-клиента.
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

#[tokio::test]
async fn node_builds_queued_job_to_ready() {
    let (base, registry, _dir) = spawn_server().await;

    // Учётная запись + сессия + задача.
    let anon = Client::new(&base);
    anon.register("alice", "secret").await.unwrap();
    let token = anon.login("alice", "secret").await.unwrap();
    let client = Client::new(&base).with_token(&token);
    let project = client.create_project("proj").await.unwrap();
    let repo = client.register_repo("demo", "/code", "c0").await.unwrap();
    spawn_fake_session(&registry, repo.id);

    // Регистрируем задачу (через сессию отдаётся qflow.yaml/Containerfile).
    let task = client
        .register_task(project.id, repo.id, "qflow.yaml")
        .await
        .unwrap();

    // Запрос сборки → образ pending + задание в очереди.
    let image = client.ensure_image(task.id, "release").await.unwrap();
    assert_eq!(image.status, "pending");

    // Узел: регистрация, выдача задания, сборка через fake-runtime, отчёт.
    let server = Arc::new(HttpServer(Client::new(&base).with_token(&token)));
    let node_id = server.register_node("n1", &[]).await.unwrap();
    let job = server
        .claim_job(node_id, &[])
        .await
        .unwrap()
        .expect("задание выдано");

    // Сборочный контекст (дерево коммита) прибыл вместе с заданием.
    assert_eq!(
        job.context_files,
        vec![
            ("Containerfile".to_string(), b"FROM busybox".to_vec()),
            ("train.py".to_string(), b"print(1)".to_vec()),
        ]
    );

    let executor = ExecuteBuildJob::new(
        Arc::new(FakeRuntime),
        Arc::new(FakeRegistry),
        server.clone(),
    );
    executor.execute(job).await.unwrap();

    // Образ готов.
    let ready = client.get_image(image.id).await.unwrap();
    assert_eq!(ready.status, "ready");
    assert!(ready.image_ref.is_some());
}
