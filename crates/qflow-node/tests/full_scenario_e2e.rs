//! Сквозной тест (fake-runtime, in-process): полный сценарий на **реальном**
//! `qflow.yaml` примера `examples/rl-ats/train`. Покрывает DoD §589:
//! подключение репозитория → регистрация задачи (с окном) → запуск по
//! воспроизводимому профилю `release` (без монтирования исходников,
//! с переиспользованием образа по хешу контекста и пометкой грязного дерева в
//! provenance) → регистрация выходной версии артефакта из кода задачи через SDK
//! с дедупликацией → вложенный запуск (конвейер) → граница прав run-scoped токена.
//!
//! Контекст запуска код задачи читает через `GET /sdk/context` (по `QFLOW_API` +
//! `QFLOW_RUN_TOKEN`) — так же поступает `examples/.../train.py`. Podman не
//! задействован: среда выполнения и реестр — fake-адаптеры.

use async_trait::async_trait;
use qflow_api_types::{
    ClaimedJobDto, GatewayOp, GatewayResult, InitiatorView, ManifestEntryDto, ParamValueDto,
    RegisterVersionRequest, SessionServerMsg,
};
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Реальный конфиг задачи примера — тот же файл, что демонстрируется пользователю.
const YAML: &str = include_str!("../../../examples/rl-ats/train/qflow.yaml");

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
        b"m10-secret",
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

/// Fake-сессия репозитория: отдаёт реальный `qflow.yaml`/Containerfile примера на
/// `FileInWorkdir`, а «грязноту» дерева берёт из управляемого флага.
fn spawn_fake_session(registry: &SessionRegistry, repo_id: i64, dirty: Arc<AtomicBool>) {
    let (handle, mut rx) = registry.register(repo_id);
    let handle: Arc<SessionHandle> = handle;
    tokio::spawn(async move {
        while let Some(SessionServerMsg::Request { request_id, op }) = rx.recv().await {
            let result = match op {
                GatewayOp::FileInWorkdir { .. } => GatewayResult::File {
                    content: Some(YAML.to_string()),
                },
                GatewayOp::HasUncommittedChanges => GatewayResult::Dirty {
                    dirty: dirty.load(Ordering::SeqCst),
                },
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

/// Среда выполнения-заглушка: запоминает последний `RunRequest`, чтобы тест мог
/// проверить монтирования и прокинутое окружение.
#[derive(Default)]
struct FakeRuntime {
    last_run: Mutex<Option<RunRequest>>,
}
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
        let seed = req.env.get("seed").cloned().unwrap_or_default();
        sink.line(&format!("seed={seed}"));
        sink.line("готово");
        *self.last_run.lock().unwrap() = Some(req);
        Ok(RunOutput {
            success: true,
            logs: vec![format!("seed={seed}"), "готово".to_string()],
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

/// Узел забирает и исполняет одно задание (диспетчеризация по типу). Возвращает
/// общий `FakeRuntime`, чтобы тест мог осмотреть последний `RunRequest`.
async fn drain_one_job(server: &Arc<HttpServer>, node_id: i64, runtime: Arc<FakeRuntime>) {
    let job = server
        .claim_job(node_id, &["cpu".to_string()])
        .await
        .unwrap()
        .expect("задание выдано");
    if job.job_type == "run" {
        ExecuteRunJob::new(
            runtime,
            Arc::new(FakeRegistry),
            server.clone(),
            "http://test",
        )
        .execute(job)
        .await
        .unwrap();
    } else {
        ExecuteBuildJob::new(runtime, Arc::new(FakeRegistry), server.clone())
            .execute(job)
            .await
            .unwrap();
    }
}

fn int(v: i64) -> ParamValueDto {
    ParamValueDto::Int(v)
}

#[tokio::test]
async fn full_scenario_repo_to_window() {
    let (base, registry, _dir) = spawn_server().await;
    let dirty = Arc::new(AtomicBool::new(false));

    // --- 1. Подключение репозитория и регистрация задачи из реального qflow.yaml ---
    let anon = Client::new(&base);
    anon.register("alice", "secret").await.unwrap();
    let token = anon.login("alice", "secret").await.unwrap();
    let user = Client::new(&base).with_token(&token);

    let project = user.create_project("trend").await.unwrap();
    let repo = user.register_repo("demo", "/code", "c0").await.unwrap();
    spawn_fake_session(&registry, repo.id, dirty.clone());
    let task = user
        .register_task(project.id, repo.id, "qflow.yaml")
        .await
        .unwrap();

    // Окно задачи объявлено в qflow.yaml — host смонтирует этот custom element.
    let window = task.window.as_ref().expect("окно задачи");
    assert_eq!(window.element, "rf-train-window");
    // Параметры распознаны парсером qflow.yaml.
    let pnames: Vec<&str> = task.parameters.iter().map(|p| p.name.as_str()).collect();
    for expected in ["seed", "lr", "episodes", "dataset_version"] {
        assert!(
            pnames.contains(&expected),
            "нет параметра {expected}: {pnames:?}"
        );
    }

    // Узел слоя исполнения.
    let runtime = Arc::new(FakeRuntime::default());
    let server = Arc::new(HttpServer(Client::new(&base).with_token(token.clone())));
    let node_id = server
        .register_node("n1", &["cpu".to_string()])
        .await
        .unwrap();

    // --- 2. Профиль release: образ собирается, запуск исполняется ---
    let img = user.ensure_image(task.id, "release").await.unwrap();
    drain_one_job(&server, node_id, runtime.clone()).await; // build
    assert_eq!(user.get_image(img.id).await.unwrap().status, "ready");

    let mut params = BTreeMap::new();
    params.insert("seed".to_string(), int(7));
    let run = user.create_run(task.id, "release", params).await.unwrap();
    assert_eq!(run.status, "queued");
    drain_one_job(&server, node_id, runtime.clone()).await; // run
    assert_eq!(user.get_run(run.id).await.unwrap().status, "succeeded");

    {
        let last = runtime.last_run.lock().unwrap();
        let req = last.as_ref().expect("run-задание исполнено");
        // Воспроизводимый профиль не монтирует исходники: единственное
        // монтирование — каталог вывода запуска (`QFLOW_RUN_DIR`).
        assert_eq!(
            req.mounts.len(),
            1,
            "release монтирует только каталог вывода"
        );
        assert_eq!(
            req.mounts[0].1, "/qflow/out",
            "release без монтирования исходников"
        );
        assert_eq!(req.env.get("seed").map(String::as_str), Some("7"));
        assert!(req.env.contains_key("QFLOW_RUN_TOKEN"));
        assert!(req.env.contains_key("QFLOW_API"));
    }
    let logs = user.run_logs(run.id).await.unwrap();
    assert!(
        logs.iter().any(|l| l.contains("seed=7")),
        "журнал: {logs:?}"
    );

    // --- 3. Грязное дерево не блокирует сборку, но фиксируется в provenance запуска ---
    dirty.store(true, Ordering::SeqCst);
    let dirty_run = user
        .create_run(task.id, "release", BTreeMap::new())
        .await
        .unwrap();
    drain_one_job(&server, node_id, runtime.clone()).await; // run
    let dirty_view = user.get_run(dirty_run.id).await.unwrap();
    assert!(
        dirty_view.is_dirty,
        "запуск при грязном дереве помечается is_dirty"
    );
    assert!(
        !dirty_view.is_reproducible,
        "грязное дерево делает запуск невоспроизводимым"
    );
    dirty.store(false, Ordering::SeqCst);

    // --- 4. Переиспользование образа по хешу: повторный ensure_image не пересобирает ---
    let reused = user.ensure_image(task.id, "release").await.unwrap();
    assert_eq!(
        reused.id, img.id,
        "повторный ensure_image должен переиспользовать образ"
    );
    assert_eq!(reused.status, "ready");

    // --- 5. SDK кода задачи: контекст, выходная версия, дедупликация ---
    // Новый release-запуск; забираем его run-задание (не исполняя) ради run-токена.
    let sdk_run = user
        .create_run(task.id, "release", BTreeMap::new())
        .await
        .unwrap();
    let claimed = server
        .claim_job(node_id, &["cpu".to_string()])
        .await
        .unwrap()
        .expect("run-задание");
    let run_token = claimed.run_token.expect("run-scoped токен");
    let code = Client::new(&base).with_token(run_token);

    let ctx = code.sdk_context().await.unwrap();
    assert_eq!(ctx.run_id, sdk_run.id);
    assert_eq!(ctx.task_id, task.id);
    assert_eq!(ctx.project_id, project.id);

    // Артефакт создаёт пользователь (run-scoped токен на это не уполномочен);
    // код задачи регистрирует его выходную версию.
    let artifact = user.create_artifact(project.id, "model").await.unwrap();
    let hash = code.put_blob(b"weights".to_vec()).await.unwrap();
    let req = RegisterVersionRequest {
        entries: vec![ManifestEntryDto {
            path: "model.bin".to_string(),
            hash,
            size: 7,
        }],
        metadata: BTreeMap::new(),
    };
    let (created, _v) = code.register_version(artifact.id, &req).await.unwrap();
    assert!(created, "первая регистрация версии создаёт новую версию");
    // Дедупликация: тот же набор файлов не создаёт новую версию.
    let (created_again, _v2) = code.register_version(artifact.id, &req).await.unwrap();
    assert!(
        !created_again,
        "повтор того же набора файлов — без новой версии"
    );
    // Версия привязана к запуску как выход.
    let outputs = user.get_run(sdk_run.id).await.unwrap().outputs;
    assert_eq!(outputs.len(), 1, "ровно одна выходная версия: {outputs:?}");

    // --- 6. Конвейер: вложенный запуск, инициированный кодом задачи ---
    let child = code
        .create_run(task.id, "release", BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(
        child.initiator,
        Some(InitiatorView {
            kind: "run".to_string(),
            id: sdk_run.id,
        })
    );

    // --- 7. Граница прав: run-scoped токен не проходит на пользовательский маршрут ---
    assert!(
        code.create_project("x").await.is_err(),
        "run-scoped токен не должен создавать проект"
    );
}
