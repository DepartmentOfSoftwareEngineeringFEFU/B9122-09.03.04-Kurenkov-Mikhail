//! Интеграционные тесты delivery-слоя аутентификации: маршруты + middleware
//! поверх реальных адаптеров (Argon2/JWT/SQLite на временном файле), без сокета.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_api_types::LoginResponse;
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
        b"integration-secret",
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

fn json_request(method: &str, path: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn authed_request(method: &str, path: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, bytes.to_vec())
}

async fn register(app: &Router, username: &str, password: &str) -> StatusCode {
    let req = json_request(
        "POST",
        "/auth/register",
        serde_json::json!({ "username": username, "password": password }),
    );
    send(app, req).await.0
}

async fn login(app: &Router, username: &str, password: &str) -> (StatusCode, Option<String>) {
    let req = json_request(
        "POST",
        "/auth/login",
        serde_json::json!({ "username": username, "password": password }),
    );
    let (status, body) = send(app, req).await;
    let token = serde_json::from_slice::<LoginResponse>(&body)
        .ok()
        .map(|r| r.token);
    (status, token)
}

#[tokio::test]
async fn register_then_login_succeeds() {
    let (app, _dir) = test_app().await;
    assert_eq!(register(&app, "alice", "secret").await, StatusCode::CREATED);
    let (status, token) = login(&app, "alice", "secret").await;
    assert_eq!(status, StatusCode::OK);
    assert!(token.is_some());
}

#[tokio::test]
async fn duplicate_register_conflicts() {
    let (app, _dir) = test_app().await;
    assert_eq!(register(&app, "alice", "secret").await, StatusCode::CREATED);
    assert_eq!(register(&app, "alice", "other").await, StatusCode::CONFLICT);
}

#[tokio::test]
async fn login_with_wrong_password_unauthorized() {
    let (app, _dir) = test_app().await;
    register(&app, "alice", "secret").await;
    let (status, _) = login(&app, "alice", "wrong").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn protected_route_requires_token() {
    let (app, _dir) = test_app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/auth/logout")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn protected_route_rejects_garbage_token() {
    let (app, _dir) = test_app().await;
    let req = authed_request("POST", "/auth/logout", "not-a-jwt");
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn logout_revokes_token() {
    let (app, _dir) = test_app().await;
    register(&app, "alice", "secret").await;
    let (_, token) = login(&app, "alice", "secret").await;
    let token = token.unwrap();

    // Первый logout — успех (204).
    let req = authed_request("POST", "/auth/logout", &token);
    assert_eq!(send(&app, req).await.0, StatusCode::NO_CONTENT);

    // Повторное использование того же токена — отклонено denylist (401).
    let req = authed_request("POST", "/auth/logout", &token);
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
}
