//! Интеграционный тест выдачи файлов каталога вывода запуска
//! (`GET /runs/{id}/file/{path}`). Файлы пишет сам контейнер через смонтированный
//! `QFLOW_RUN_DIR` (`{run_files_dir}/{run_uuid}`); здесь мы эмулируем эту запись на
//! диск и проверяем выдачу + границу прав run-scoped токена (только свой запуск).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_application::ports::TokenService;
use qflow_domain::ids::{ProjectId, RunId, UserId};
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

async fn test_app() -> (Router, Arc<JwtTokenService>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}/test.db", dir.path().display());
    let pool = db::connect(&url).await.unwrap();
    seed_runs(&pool).await;

    let blobs = Arc::new(FsBlobStore::new(
        dir.path().join("blobs"),
        Arc::new(Sha256Hasher),
    ));
    let registry = Arc::new(SessionRegistry::default());
    let gateway = Arc::new(CliRepoGateway::new(registry.clone()));
    let tokens = Arc::new(JwtTokenService::new(
        b"run-files-secret",
        Duration::from_secs(3600),
        Arc::new(SystemClock),
    ));
    let run_files_dir = dir.path().join("runs").to_string_lossy().into_owned();
    let state = AppState::new(
        Arc::new(SqliteUserRepository::new(pool.clone())),
        Arc::new(Argon2PasswordHasher),
        tokens.clone(),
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
        run_files_dir,
    );
    (router(state), tokens, dir)
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, bytes.to_vec())
}

fn get(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

/// Сидит минимальную цепочку FK и две строки запусков (id 5, 6) с известными
/// uuid — каталог вывода именуется uuid, поэтому запуск должен существовать в БД.
async fn seed_runs(pool: &sqlx::SqlitePool) {
    sqlx::query("INSERT INTO projects (name) VALUES ('p')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tasks (project_id, name, repo_id, commit_hash, build_json, run_json) \
         VALUES (1, 't', 1, 'c', '{}', '{}')",
    )
    .execute(pool)
    .await
    .unwrap();
    for id in [5_i64, 6] {
        sqlx::query(
            "INSERT INTO runs \
             (id, uuid, task_id, task_run_number, profile_name, commit_hash, is_dirty, \
              is_reproducible, status, parameters, labels, logs) \
             VALUES (?, ?, 1, ?, 'release', 'c', 0, 1, 'running', '{}', '[]', '')",
        )
        .bind(id)
        .bind(format!("run-uuid-{id}"))
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    }
}

/// uuid каталога вывода запуска по его id (как присвоено в [`seed_runs`]).
fn run_uuid(run_id: i64) -> String {
    format!("run-uuid-{run_id}")
}

/// Эмулирует запись файла контейнером в смонтированный каталог вывода запуска
/// (каталог именуется uuid запуска).
fn write_run_file(dir: &tempfile::TempDir, run_id: i64, rel: &str, bytes: &[u8]) {
    let path = dir.path().join("runs").join(run_uuid(run_id)).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[tokio::test]
async fn user_token_reads_run_file() {
    let (app, tokens, dir) = test_app().await;
    write_run_file(&dir, 5, "signals.ndjson", b"{\"side\":\"buy\"}\n");
    let user = tokens.issue(&UserId::new(1)).unwrap();

    let (status, body) = send(&app, get("/runs/5/file/signals.ndjson", &user)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"{\"side\":\"buy\"}\n");
}

#[tokio::test]
async fn run_scoped_token_reads_own_run_only() {
    let (app, tokens, dir) = test_app().await;
    write_run_file(&dir, 5, "signals.ndjson", b"own\n");
    write_run_file(&dir, 6, "signals.ndjson", b"other\n");
    let run5 = tokens
        .issue_run_scoped(RunId::new(5), ProjectId::new(1))
        .unwrap();

    // Свой запуск — доступен.
    let (status, body) = send(&app, get("/runs/5/file/signals.ndjson", &run5)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"own\n");

    // Чужой запуск — 404 (граница прав кода задачи).
    let (status, _) = send(&app, get("/runs/6/file/signals.ndjson", &run5)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn missing_file_is_404() {
    let (app, tokens, _dir) = test_app().await;
    let user = tokens.issue(&UserId::new(1)).unwrap();
    let (status, _) = send(&app, get("/runs/5/file/nope.txt", &user)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn lists_run_files() {
    let (app, tokens, dir) = test_app().await;
    write_run_file(&dir, 5, "signals.ndjson", b"a");
    write_run_file(&dir, 5, "meta/info.json", b"b");
    let user = tokens.issue(&UserId::new(1)).unwrap();

    let (status, body) = send(&app, get("/runs/5/files", &user)).await;
    assert_eq!(status, StatusCode::OK);
    let mut files: Vec<String> = serde_json::from_slice(&body).unwrap();
    files.sort();
    assert_eq!(
        files,
        vec!["meta/info.json".to_string(), "signals.ndjson".to_string()]
    );
}

#[tokio::test]
async fn unauthenticated_is_401() {
    let (app, _tokens, _dir) = test_app().await;
    let req = Request::builder()
        .method("GET")
        .uri("/runs/5/file/signals.ndjson")
        .body(Body::empty())
        .unwrap();
    let (status, _) = send(&app, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
