//! Интеграционные тесты delivery-слоя репозиториев: `/repos` (HTTP CRUD).
//! WS-сессия проверяется e2e в `qflow-client/tests/repo_session_e2e.rs`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_api_types::{GatewayOp, GatewayResult, LoginResponse, RepoResponse, SessionServerMsg};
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
        b"repos-secret",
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

/// Регистрирует пользователя `username` и возвращает токен.
async fn token(app: &Router, username: &str) -> String {
    let body = serde_json::json!({ "username": username, "password": "secret" }).to_string();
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

fn create_repo(token: &str, name: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/repos")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(
            serde_json::json!({ "name": name, "root_path": path, "current_commit": "c0" })
                .to_string(),
        ))
        .unwrap()
}

fn list_repos(token: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri("/repos")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn create_requires_token() {
    let (app, _registry, _dir) = test_app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/repos")
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"name":"a","root_path":"/a","current_commit":"c0"}"#,
        ))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn create_and_list_repo() {
    let (app, _registry, _dir) = test_app().await;
    let tok = token(&app, "alice").await;

    let (status, bytes) = send(&app, create_repo(&tok, "alpha", "/a")).await;
    assert_eq!(status, StatusCode::CREATED);
    let created: RepoResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(created.name, "alpha");
    assert_eq!(created.status, "disconnected");

    let (status, bytes) = send(&app, list_repos(&tok)).await;
    assert_eq!(status, StatusCode::OK);
    let list: Vec<RepoResponse> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(list.len(), 1);
}

#[tokio::test]
async fn duplicate_name_conflicts() {
    let (app, _registry, _dir) = test_app().await;
    let tok = token(&app, "alice").await;
    assert_eq!(
        send(&app, create_repo(&tok, "alpha", "/a")).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        send(&app, create_repo(&tok, "alpha", "/b")).await.0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn repos_isolated_per_user() {
    let (app, _registry, _dir) = test_app().await;
    let alice = token(&app, "alice").await;
    let bob = token(&app, "bob").await;
    send(&app, create_repo(&alice, "alpha", "/a")).await;

    let (_, bytes) = send(&app, list_repos(&bob)).await;
    let bobs: Vec<RepoResponse> = serde_json::from_slice(&bytes).unwrap();
    assert!(bobs.is_empty());
}

/// Поднимает «фейковую CLI-сессию», отвечающую заданным рабочим деревом на `TreeInWorkdir`.
fn spawn_fake_session(registry: &SessionRegistry, repo_id: i64, tree: Vec<(String, Vec<u8>)>) {
    let (handle, mut rx) = registry.register(repo_id);
    let handle: Arc<SessionHandle> = handle;
    tokio::spawn(async move {
        while let Some(SessionServerMsg::Request { request_id, op }) = rx.recv().await {
            let result = match op {
                GatewayOp::FileInWorkdir { .. } => GatewayResult::File { content: None },
                GatewayOp::HasUncommittedChanges => GatewayResult::Dirty { dirty: false },
                GatewayOp::ListCommits => GatewayResult::Commits { commits: vec![] },
                GatewayOp::TreeInWorkdir => GatewayResult::Tree {
                    files: tree.clone(),
                },
            };
            handle.resolve(request_id, result);
        }
    });
}

fn repo_tree(token: &str, id: i64) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(format!("/repos/{id}/tree"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn repo_tree_lists_workdir_paths() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app, "alice").await;
    let (_, bytes) = send(&app, create_repo(&tok, "alpha", "/a")).await;
    let created: RepoResponse = serde_json::from_slice(&bytes).unwrap();

    spawn_fake_session(
        &registry,
        created.id,
        vec![
            ("Containerfile".into(), b"FROM busybox".to_vec()),
            ("src/main.rs".into(), b"fn main() {}".to_vec()),
        ],
    );

    let (status, bytes) = send(&app, repo_tree(&tok, created.id)).await;
    assert_eq!(status, StatusCode::OK);
    let paths: Vec<String> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        paths,
        vec!["Containerfile".to_string(), "src/main.rs".to_string()]
    );
}

#[tokio::test]
async fn repo_tree_missing_repo_is_not_found() {
    let (app, _registry, _dir) = test_app().await;
    let tok = token(&app, "alice").await;

    let (status, _) = send(&app, repo_tree(&tok, 999)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn repo_tree_other_users_repo_is_not_found() {
    let (app, _registry, _dir) = test_app().await;
    let alice = token(&app, "alice").await;
    let bob = token(&app, "bob").await;
    let (_, bytes) = send(&app, create_repo(&alice, "alpha", "/a")).await;
    let created: RepoResponse = serde_json::from_slice(&bytes).unwrap();

    let (status, _) = send(&app, repo_tree(&bob, created.id)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
