//! Интеграционные тесты delivery-слоя запусков: создание запуска (валидация
//! параметров, обеспечение образа), список, машина состояний (stop) и запрет
//! недопустимых переходов (pause не из Running).
//!
//! Узел не задействован: образ остаётся `pending`, запуск — `created`; здесь
//! проверяется delivery, а не исполнение (см. e2e `qflow-node/tests/run_e2e.rs`).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_api_types::RunView;
use qflow_infrastructure::session::SessionHandle;
use qflow_infrastructure::{
    db, Argon2PasswordHasher, BroadcastPublisher, BusRegistry, CliRepoGateway, FsBlobStore,
    JwtTokenService, SessionRegistry, Sha256Hasher, SqliteArtifactRepository,
    SqliteImageRepository, SqliteJobQueue, SqliteNodeRegistry, SqliteProjectRepository,
    SqliteRepoRepository, SqliteRunRepository, SqliteTaskRepository, SqliteTokenDenylist,
    SqliteUserRepository, SystemClock,
};
use qflow_server::{router, AppState};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

async fn test_app() -> (Router, Arc<SessionRegistry>, tempfile::TempDir) {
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
        b"runs-secret",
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
    (router(state), registry, dir)
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, bytes.to_vec())
}

fn post(uri: &str, token: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn get(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

async fn token(app: &Router) -> String {
    let body = serde_json::json!({ "username": "alice", "password": "secret" }).to_string();
    let req = |path: &str| {
        Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.clone()))
            .unwrap()
    };
    send(app, req("/auth/register")).await;
    let (_, bytes) = send(app, req("/auth/login")).await;
    serde_json::from_slice::<qflow_api_types::LoginResponse>(&bytes)
        .unwrap()
        .token
}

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

/// Регистрирует проект+задачу, возвращает id задачи.
async fn setup(app: &Router, tok: &str, registry: &SessionRegistry) -> i64 {
    let (_, bytes) = send(
        app,
        post("/projects", tok, serde_json::json!({"name":"proj"})),
    )
    .await;
    let pid = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap();
    // Репозиторий нужен для provenance задачи (repo.current_commit).
    let (status, _) = send(
        app,
        post(
            "/repos",
            tok,
            serde_json::json!({"name":"demo","root_path":"/code","current_commit":"c0"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    spawn_fake_session(registry, 1);
    let (status, bytes) = send(
        app,
        post(
            &format!("/projects/{pid}/tasks"),
            tok,
            serde_json::json!({"repo_id": 1, "config_path": "qflow.yaml"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap()
}

#[tokio::test]
async fn create_run_then_list_and_stop() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let task_id = setup(&app, &tok, &registry).await;

    // Образ ещё не собран → запуск создаётся в статусе `created`.
    let (status, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/runs"),
            &tok,
            serde_json::json!({"profile":"release","parameters":{"epochs":20}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let run: RunView = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(run.status, "created");
    // Инициатор — текущий пользователь (alice, первый зарегистрированный ⇒ id 1).
    assert_eq!(
        run.initiator,
        Some(qflow_api_types::InitiatorView {
            kind: "user".to_string(),
            id: 1,
        })
    );

    // Список запусков задачи.
    let (status, bytes) = send(&app, get(&format!("/tasks/{task_id}/runs"), &tok)).await;
    assert_eq!(status, StatusCode::OK);
    let runs: Vec<RunView> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(runs.len(), 1);

    // Отмена (created → cancelled).
    let (status, _) = send(
        &app,
        post(
            &format!("/runs/{}/stop", run.id),
            &tok,
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, bytes) = send(&app, get(&format!("/runs/{}", run.id), &tok)).await;
    let got: RunView = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(got.status, "cancelled");
}

#[tokio::test]
async fn restart_terminal_run_returns_new_run() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let task_id = setup(&app, &tok, &registry).await;

    // Запуск создаётся в `created` (образ ещё не собран).
    let (_, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/runs"),
            &tok,
            serde_json::json!({"profile":"release","parameters":{"epochs":20}}),
        ),
    )
    .await;
    let run: RunView = serde_json::from_slice(&bytes).unwrap();

    // Незавершённый запуск перезапустить нельзя → 4xx.
    let (status, _) = send(
        &app,
        post(
            &format!("/runs/{}/restart", run.id),
            &tok,
            serde_json::json!({}),
        ),
    )
    .await;
    assert!(status.is_client_error(), "ожидался 4xx, получено {status}");

    // Отменяем (created → cancelled) — запуск становится терминальным.
    let (status, _) = send(
        &app,
        post(
            &format!("/runs/{}/stop", run.id),
            &tok,
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Перезапуск терминального запуска → 201 + новый запуск той же задачи.
    let (status, bytes) = send(
        &app,
        post(
            &format!("/runs/{}/restart", run.id),
            &tok,
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let restarted: RunView = serde_json::from_slice(&bytes).unwrap();
    assert_ne!(restarted.id, run.id);
    assert_eq!(restarted.task_id, run.task_id);
    assert_eq!(restarted.profile, "release");
    assert_eq!(
        restarted.parameters.get("epochs"),
        Some(&qflow_api_types::ParamValueDto::Int(20))
    );
}

#[tokio::test]
async fn create_run_rejects_out_of_range_parameter() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let task_id = setup(&app, &tok, &registry).await;

    let (status, _) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/runs"),
            &tok,
            serde_json::json!({"profile":"release","parameters":{"epochs":9999}}),
        ),
    )
    .await;
    assert!(status.is_client_error(), "ожидался 4xx, получено {status}");
}

#[tokio::test]
async fn pause_rejected_for_non_running_run() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let task_id = setup(&app, &tok, &registry).await;

    let (_, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/runs"),
            &tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    let run: RunView = serde_json::from_slice(&bytes).unwrap();

    // created → paused недопустим.
    let (status, _) = send(
        &app,
        post(
            &format!("/runs/{}/pause", run.id),
            &tok,
            serde_json::json!({}),
        ),
    )
    .await;
    assert!(status.is_client_error(), "ожидался 4xx, получено {status}");
}
