//! Интеграционные тесты delivery-слоя проектов: защищённые маршруты + CRUD
//! поверх реальных адаптеров (SQLite на временном файле), без сокета.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_api_types::{LoginResponse, ProjectResponse};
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

async fn test_app() -> (Router, tempfile::TempDir) {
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
        b"projects-secret",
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
        registry,
        Arc::new(BroadcastPublisher::new()),
        Arc::new(BusRegistry::default()),
        String::new(),
        String::new(),
    );
    (router(state), dir)
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, bytes.to_vec())
}

/// Регистрирует пользователя и возвращает токен.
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

fn json_post(path: &str, token: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn authed(method: &str, path: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn create_requires_token() {
    let (app, _dir) = test_app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/projects")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"name":"alpha"}"#))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn create_then_get_and_list() {
    let (app, _dir) = test_app().await;
    let token = token(&app).await;

    let (status, bytes) = send(
        &app,
        json_post("/projects", &token, serde_json::json!({"name":"alpha"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let created: ProjectResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(created.name, "alpha");

    // get по id
    let (status, bytes) = send(
        &app,
        authed("GET", &format!("/projects/{}", created.id), &token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let fetched: ProjectResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(fetched.id, created.id);

    // список содержит проект
    let (status, bytes) = send(&app, authed("GET", "/projects", &token)).await;
    assert_eq!(status, StatusCode::OK);
    let all: Vec<ProjectResponse> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(all.len(), 1);
}

#[tokio::test]
async fn duplicate_name_conflicts() {
    let (app, _dir) = test_app().await;
    let token = token(&app).await;
    send(
        &app,
        json_post("/projects", &token, serde_json::json!({"name":"alpha"})),
    )
    .await;
    let (status, _) = send(
        &app,
        json_post("/projects", &token, serde_json::json!({"name":"alpha"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn get_missing_is_not_found() {
    let (app, _dir) = test_app().await;
    let token = token(&app).await;
    let (status, _) = send(&app, authed("GET", "/projects/999", &token)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_then_get_is_not_found() {
    let (app, _dir) = test_app().await;
    let token = token(&app).await;
    let (_, bytes) = send(
        &app,
        json_post("/projects", &token, serde_json::json!({"name":"alpha"})),
    )
    .await;
    let created: ProjectResponse = serde_json::from_slice(&bytes).unwrap();

    let (status, _) = send(
        &app,
        authed("DELETE", &format!("/projects/{}", created.id), &token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = send(
        &app,
        authed("GET", &format!("/projects/{}", created.id), &token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_missing_is_not_found() {
    let (app, _dir) = test_app().await;
    let token = token(&app).await;
    let (status, _) = send(&app, authed("DELETE", "/projects/999", &token)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
