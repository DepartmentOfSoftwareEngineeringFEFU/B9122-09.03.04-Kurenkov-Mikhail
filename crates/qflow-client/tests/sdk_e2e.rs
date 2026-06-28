//! E2E: SDK-фасад кода задачи (`qflow_client::sdk::Context`) поверх реального
//! сервера — `Context::from_env` собирает контекст из `QFLOW_API`/`QFLOW_RUN_TOKEN`/
//! `QFLOW_RUN_DIR` + `GET /sdk/context`, каталог вывода и межзадачная шина.

use qflow_api_types::ParamValueDto;
use qflow_client::sdk::{Bus, Context};
use qflow_client::Client;
use qflow_infrastructure::session::SessionHandle;
use qflow_infrastructure::{
    db, Argon2PasswordHasher, BroadcastPublisher, BusRegistry, CliRepoGateway, FsBlobStore,
    JwtTokenService, SessionRegistry, Sha256Hasher, SqliteArtifactRepository,
    SqliteImageRepository, SqliteJobQueue, SqliteNodeRegistry, SqliteProjectRepository,
    SqliteRepoRepository, SqliteRunRepository, SqliteTaskRepository, SqliteTokenDenylist,
    SqliteUserRepository, SystemClock,
};
use qflow_server::{router, AppState};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const YAML: &str = r#"
name: strategies/train
build:
  containerfile: ./Containerfile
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

    let blobs = Arc::new(FsBlobStore::new(
        dir.path().join("blobs"),
        Arc::new(Sha256Hasher),
    ));
    let registry = Arc::new(SessionRegistry::default());
    let gateway = Arc::new(CliRepoGateway::new(registry.clone()));
    let tokens = Arc::new(JwtTokenService::new(
        b"sdk-e2e-secret",
        Duration::from_secs(3600),
        Arc::new(SystemClock),
    ));
    let state = AppState::new(
        Arc::new(SqliteUserRepository::new(pool.clone())),
        Arc::new(Argon2PasswordHasher),
        tokens,
        Arc::new(SqliteTokenDenylist::new(pool.clone())),
        Arc::new(SqliteProjectRepository::new(pool.clone())),
        Arc::new(SqliteRepoRepository::new(pool.clone())),
        Arc::new(SqliteTaskRepository::new(pool.clone())),
        gateway,
        Arc::new(SqliteArtifactRepository::new(pool.clone())),
        blobs,
        Arc::new(SqliteImageRepository::new(pool.clone())),
        Arc::new(SqliteRunRepository::new(pool.clone())),
        Arc::new(SqliteJobQueue::new(pool.clone())),
        Arc::new(SqliteNodeRegistry::new(pool.clone())),
        Arc::new(Sha256Hasher),
        Arc::new(SystemClock),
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

/// Отвечает на запросы CLI-сессии репозитория константным `qflow.yaml`.
fn spawn_fake_session(registry: &SessionRegistry, repo_id: i64) {
    let (handle, mut rx) = registry.register(repo_id);
    let handle: Arc<SessionHandle> = handle;
    tokio::spawn(async move {
        while let Some(qflow_api_types::SessionServerMsg::Request { request_id, op }) =
            rx.recv().await
        {
            let result = match op {
                qflow_api_types::GatewayOp::FileInWorkdir { .. } => {
                    qflow_api_types::GatewayResult::File {
                        content: Some(YAML.to_string()),
                    }
                }
                qflow_api_types::GatewayOp::HasUncommittedChanges => {
                    qflow_api_types::GatewayResult::Dirty { dirty: false }
                }
                qflow_api_types::GatewayOp::ListCommits => {
                    qflow_api_types::GatewayResult::Commits { commits: vec![] }
                }
                qflow_api_types::GatewayOp::TreeInWorkdir => qflow_api_types::GatewayResult::Tree {
                    files: vec![("Containerfile".into(), YAML.as_bytes().to_vec())],
                },
            };
            handle.resolve(request_id, result);
        }
    });
}

/// Полная подготовка: проект → репозиторий → задача → готовый образ → запуск.
/// Возвращает (админ-клиент, project_id, task_id, run_id, run-scoped токен).
async fn setup_ready_run(
    base: &str,
    registry: &SessionRegistry,
) -> (Client, i64, i64, i64, String) {
    let anon = Client::new(base);
    anon.register("alice", "secret").await.unwrap();
    let token = anon.login("alice", "secret").await.unwrap();
    let admin = Client::new(base).with_token(token);

    let project = admin.create_project("proj").await.unwrap();
    let repo = admin.register_repo("demo", "/code", "c0").await.unwrap();
    spawn_fake_session(registry, repo.id);

    let task = admin
        .register_task(project.id, repo.id, "qflow.yaml")
        .await
        .unwrap();

    admin.ensure_image(task.id, "release").await.unwrap();
    let node_id = admin.register_node("n1", &[]).await.unwrap();

    // Сборка: узел выдаёт build-задание, отчитывается готовым образом.
    let build = admin
        .claim_job(node_id, &[])
        .await
        .unwrap()
        .expect("build-задание");
    admin
        .report_job_status(build.job_id, "done", Some("qflow/1/release:abc"), &[])
        .await
        .unwrap();

    let mut params = BTreeMap::new();
    params.insert("epochs".to_string(), ParamValueDto::Int(7));
    let run = admin.create_run(task.id, "release", params).await.unwrap();

    let run_job = admin
        .claim_job(node_id, &[])
        .await
        .unwrap()
        .expect("run-задание");
    let run_token = run_job.run_token.expect("run-токен");

    (admin, project.id, task.id, run.id, run_token)
}

#[tokio::test]
async fn context_from_env_reads_run_context_and_writes_output() {
    let (base, registry, _dir) = spawn_server().await;
    let (_admin, project_id, task_id, run_id, run_token) = setup_ready_run(&base, &registry).await;

    let run_dir = tempfile::tempdir().unwrap();
    // SAFETY: тест последовательно владеет переменными окружения SDK (один поток
    // на тест-функцию обращается к ним только здесь).
    unsafe {
        std::env::set_var("QFLOW_API", &base);
        std::env::set_var("QFLOW_RUN_TOKEN", &run_token);
        std::env::set_var("QFLOW_RUN_DIR", run_dir.path());
    }

    let ctx = Context::from_env().await.unwrap();
    assert_eq!(ctx.run_id, run_id);
    assert_eq!(ctx.task_id, task_id);
    assert_eq!(ctx.project_id, project_id);
    assert_eq!(ctx.profile, "release");
    assert_eq!(ctx.param_i64("epochs", 0), 7);
    assert_eq!(ctx.param_i64("missing", 42), 42);

    ctx.append_output("out.ndjson", "{\"step\":1}").unwrap();
    let written = std::fs::read_to_string(ctx.run_dir().join("out.ndjson")).unwrap();
    assert_eq!(written, "{\"step\":1}\n");

    unsafe {
        std::env::remove_var("QFLOW_API");
        std::env::remove_var("QFLOW_RUN_TOKEN");
        std::env::remove_var("QFLOW_RUN_DIR");
    }
}

#[tokio::test]
async fn bus_publish_is_received_by_subscriber() {
    let (base, registry, _dir) = spawn_server().await;
    let (_admin, _project_id, _task_id, _run_id, run_token) =
        setup_ready_run(&base, &registry).await;

    let url = qflow_client::sdk::bus_url(&base, &run_token, 1);

    let mut subscriber = Bus::connect(&url).await.unwrap();
    subscriber
        .subscribe(&["signals/demo".to_string()])
        .await
        .unwrap();

    let mut publisher = Bus::connect(&url).await.unwrap();
    publisher
        .publish("signals/demo", serde_json::json!({"side": "buy"}))
        .await
        .unwrap();

    let msg = subscriber.recv().await.unwrap().expect("сообщение шины");
    match msg {
        qflow_api_types::BusServerMsg::Message { topic, payload, .. } => {
            assert_eq!(topic, "signals/demo");
            assert_eq!(payload, serde_json::json!({"side": "buy"}));
        }
        other => panic!("неожиданное сообщение: {other:?}"),
    }
}
