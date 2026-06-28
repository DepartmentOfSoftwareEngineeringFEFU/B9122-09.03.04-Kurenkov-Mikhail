//! E2E-проверка клиента против реального сервера на эфемерном порту.

use qflow_client::Client;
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

/// Поднимает сервер на 127.0.0.1:0 и возвращает его базовый URL.
async fn spawn_server() -> (String, tempfile::TempDir) {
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
        b"e2e-secret",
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

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

#[tokio::test]
async fn register_login_logout_round_trip() {
    let (base_url, _dir) = spawn_server().await;
    let client = Client::new(base_url);

    client.register("alice", "secret").await.unwrap();
    let token = client.login("alice", "secret").await.unwrap();
    assert!(!token.is_empty());

    // Вход с неверным паролем — ошибка.
    assert!(client.login("alice", "wrong").await.is_err());

    // Logout отзывает токен; повторный logout тем же токеном — ошибка.
    let authed = client.with_token(token);
    authed.logout().await.unwrap();
    assert!(authed.logout().await.is_err());
}

#[tokio::test]
async fn project_crud_round_trip() {
    let (base_url, _dir) = spawn_server().await;
    let client = Client::new(base_url);

    client.register("alice", "secret").await.unwrap();
    let token = client.login("alice", "secret").await.unwrap();
    let client = client.with_token(token);

    let created = client.create_project("alpha").await.unwrap();
    assert_eq!(created.name, "alpha");

    let listed = client.list_projects().await.unwrap();
    assert_eq!(listed.len(), 1);

    let fetched = client.get_project(created.id).await.unwrap();
    assert_eq!(fetched.id, created.id);

    client.delete_project(created.id).await.unwrap();
    assert!(client.get_project(created.id).await.is_err());
}

#[tokio::test]
async fn artifact_push_round_trip_and_idempotency() {
    let (base_url, _dir) = spawn_server().await;
    let client = Client::new(base_url);
    client.register("alice", "secret").await.unwrap();
    let token = client.login("alice", "secret").await.unwrap();
    let client = client.with_token(token);
    client.create_project("proj").await.unwrap();

    // Первый push создаёт артефакт и версию 1; возвращает id артефакта (нужен
    // для ссылки на бандл окна `/artifacts/{id}/versions/{n}/files/...`).
    let files = vec![("model.bin".to_string(), b"weights-v1".to_vec())];
    let (created, aid, v1) = client
        .push_artifact("proj", "model", files.clone())
        .await
        .unwrap();
    assert!(created);
    assert!(aid > 0);
    assert_eq!(v1.number, 1);

    // Повторный push идентичных файлов — версия не создаётся, артефакт тот же.
    let (created, aid_b, v1b) = client.push_artifact("proj", "model", files).await.unwrap();
    assert!(!created);
    assert_eq!(aid_b, aid);
    assert_eq!(v1b.number, 1);

    // Изменённое содержимое — новая версия 2; объект v1 уже в CAS, докачивается
    // только новый.
    let changed = vec![("model.bin".to_string(), b"weights-v2".to_vec())];
    let (created, _aid, v2) = client
        .push_artifact("proj", "model", changed)
        .await
        .unwrap();
    assert!(created);
    assert_eq!(v2.number, 2);

    // Дедупликация: объект v1 уже присутствует.
    assert!(client
        .has_blob(&qflow_client::sha256_hex(b"weights-v1"))
        .await
        .unwrap());

    // Неизвестный проект — ошибка.
    assert!(client
        .push_artifact("nope", "model", vec![("f".into(), b"x".to_vec())])
        .await
        .is_err());
}
