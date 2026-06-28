//! Интеграционные тесты delivery-слоя задач: регистрация по `qflow.yaml`,
//! получение и список. Содержимое файла отдаётся фейковой WS-сессией CLI
//! (как в `qflow-infrastructure::cli_repo_gateway`).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_api_types::{
    GatewayOp, GatewayResult, LoginResponse, ParamValueDto, SessionServerMsg, TaskResponse,
};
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
use tower::ServiceExt; // oneshot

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
        b"tasks-secret",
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
    serde_json::from_slice::<LoginResponse>(&bytes)
        .unwrap()
        .token
}

async fn create_project(app: &Router, token: &str) -> i64 {
    let req = Request::builder()
        .method("POST")
        .uri("/projects")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(r#"{"name":"proj"}"#))
        .unwrap();
    let (status, bytes) = send(app, req).await;
    assert_eq!(status, StatusCode::CREATED);
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap()
}

/// Поднимает фейковый CLI на сессии репозитория `repo_id`, отвечающий заданным
/// содержимым файла (`None` ⇒ файла нет).
fn spawn_fake_session(registry: &SessionRegistry, repo_id: i64, content: Option<String>) {
    let (handle, mut rx) = registry.register(repo_id);
    let handle: Arc<SessionHandle> = handle;
    tokio::spawn(async move {
        while let Some(SessionServerMsg::Request { request_id, op }) = rx.recv().await {
            let result = match op {
                GatewayOp::FileInWorkdir { .. } => GatewayResult::File {
                    content: content.clone(),
                },
                GatewayOp::HasUncommittedChanges => GatewayResult::Dirty { dirty: false },
                GatewayOp::ListCommits => GatewayResult::Commits { commits: vec![] },
                GatewayOp::TreeInWorkdir => GatewayResult::Tree { files: vec![] },
            };
            handle.resolve(request_id, result);
        }
    });
}

/// Регистрирует репозиторий (нужен для provenance задачи).
async fn register_repo(app: &Router, token: &str) -> i64 {
    let req = Request::builder()
        .method("POST")
        .uri("/repos")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(
            serde_json::json!({"name":"demo","root_path":"/code","current_commit":"c0"})
                .to_string(),
        ))
        .unwrap();
    let (status, bytes) = send(app, req).await;
    assert_eq!(status, StatusCode::CREATED);
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap()
}

fn register_task(token: &str, project_id: i64, repo_id: i64) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(format!("/projects/{project_id}/tasks"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(
            serde_json::json!({
                "repo_id": repo_id,

                "config_path": "qflow.yaml"
            })
            .to_string(),
        ))
        .unwrap()
}

const VALID_YAML: &str = r#"
name: strategies/train
description: Обучение
parameters:
  - name: epochs
    type: int
    min: 1
    max: 100
    default: 50
  - name: seed
    type: int
profiles:
  - name: dev
    mounts:
      - source: .
        target: /app
  - name: release
"#;

#[tokio::test]
async fn registers_task_from_session_file() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    register_repo(&app, &tok).await;
    spawn_fake_session(&registry, 1, Some(VALID_YAML.to_string()));

    let (status, bytes) = send(&app, register_task(&tok, pid, 1)).await;
    assert_eq!(status, StatusCode::CREATED);
    let task: TaskResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(task.name, "strategies/train");
    assert_eq!(task.profiles, vec!["dev", "release"]);
    assert_eq!(task.parameters.len(), 2);
    // Параметр с default: required=false, значение отдаётся для предзаполнения формы.
    assert!(!task.parameters[0].required);
    assert_eq!(task.parameters[0].default, Some(ParamValueDto::Int(50)));
    // Параметр без default: required=true, default отсутствует.
    assert!(task.parameters[1].required);
    assert_eq!(task.parameters[1].default, None);

    // GET /tasks/{id}
    let get = Request::builder()
        .method("GET")
        .uri(format!("/tasks/{}", task.id))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let (status, bytes) = send(&app, get).await;
    assert_eq!(status, StatusCode::OK);
    let got: TaskResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(got.id, task.id);

    // GET /projects/{id}/tasks
    let list = Request::builder()
        .method("GET")
        .uri(format!("/projects/{pid}/tasks"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let (status, bytes) = send(&app, list).await;
    assert_eq!(status, StatusCode::OK);
    let all: Vec<TaskResponse> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(all.len(), 1);
}

const YAML_WITH_WINDOW: &str = r#"
name: strategies/train
profiles:
  - name: dev
    mounts:
      - source: .
        target: /app
window:
  url: ./window/dist/index.js
  element: trend-train-window
"#;

#[tokio::test]
async fn task_response_exposes_window() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    register_repo(&app, &tok).await;
    spawn_fake_session(&registry, 1, Some(YAML_WITH_WINDOW.to_string()));

    let (status, bytes) = send(&app, register_task(&tok, pid, 1)).await;
    assert_eq!(status, StatusCode::CREATED);
    let task: TaskResponse = serde_json::from_slice(&bytes).unwrap();
    let win = task.window.expect("window present in create response");
    assert_eq!(win.url, "./window/dist/index.js");
    assert_eq!(win.element, "trend-train-window");

    // и в GET /tasks/{id}
    let get = Request::builder()
        .method("GET")
        .uri(format!("/tasks/{}", task.id))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let (_, bytes) = send(&app, get).await;
    let got: TaskResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(got.window.unwrap().element, "trend-train-window");
}

#[tokio::test]
async fn requires_token() {
    let (app, _registry, _dir) = test_app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/projects/1/tasks")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"repo_id":1,"config_path":"qflow.yaml"}"#))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn missing_file_is_unprocessable() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    spawn_fake_session(&registry, 1, None);

    let (status, _) = send(&app, register_task(&tok, pid, 1)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn malformed_config_is_unprocessable() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    spawn_fake_session(&registry, 1, Some("name: [oops".to_string()));

    let (status, _) = send(&app, register_task(&tok, pid, 1)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

fn delete_task(token: &str, task_id: i64) -> Request<Body> {
    Request::builder()
        .method("DELETE")
        .uri(format!("/tasks/{task_id}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn delete_task_removes_it() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    register_repo(&app, &tok).await;
    spawn_fake_session(&registry, 1, Some(VALID_YAML.to_string()));
    let (_, bytes) = send(&app, register_task(&tok, pid, 1)).await;
    let task: TaskResponse = serde_json::from_slice(&bytes).unwrap();

    let (status, _) = send(&app, delete_task(&tok, task.id)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let get = Request::builder()
        .method("GET")
        .uri(format!("/tasks/{}", task.id))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, get).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_missing_task_is_not_found() {
    let (app, _registry, _dir) = test_app().await;
    let tok = token(&app).await;

    let (status, _) = send(&app, delete_task(&tok, 999)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

const YAML_WITH_BUILD: &str = r#"
name: strategies/train
build:
  containerfile: ./Containerfile
profiles:
  - name: dev
    mounts:
      - source: .
        target: /app
  - name: release
"#;

#[tokio::test]
async fn delete_task_with_image_is_conflict() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    register_repo(&app, &tok).await;
    spawn_fake_session(&registry, 1, Some(YAML_WITH_BUILD.to_string()));
    let (_, bytes) = send(&app, register_task(&tok, pid, 1)).await;
    let task: TaskResponse = serde_json::from_slice(&bytes).unwrap();

    let ensure = Request::builder()
        .method("POST")
        .uri(format!("/tasks/{}/images", task.id))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::from(r#"{"profile":"release"}"#))
        .unwrap();
    assert_eq!(send(&app, ensure).await.0, StatusCode::CREATED);

    let (status, _) = send(&app, delete_task(&tok, task.id)).await;
    assert_eq!(status, StatusCode::CONFLICT);
}
