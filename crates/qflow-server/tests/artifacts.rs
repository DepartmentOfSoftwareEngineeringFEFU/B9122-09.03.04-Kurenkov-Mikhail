//! Интеграционные тесты delivery-слоя артефактов: артефакты, блобы,
//! версии (нумерация, отсечение идентичного набора), выдача файлов, алиасы.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_api_types::{
    AliasResponse, ArtifactResponse, BlobResponse, LoginResponse, RegisterVersionRequest,
    VersionResponse,
};
use qflow_infrastructure::{
    db, Argon2PasswordHasher, BroadcastPublisher, BusRegistry, CliRepoGateway, FsBlobStore,
    JwtTokenService, SessionRegistry, Sha256Hasher, SqliteArtifactRepository,
    SqliteImageRepository, SqliteJobQueue, SqliteNodeRegistry, SqliteProjectRepository,
    SqliteRepoRepository, SqliteRunRepository, SqliteTaskRepository, SqliteTokenDenylist,
    SqliteUserRepository, SystemClock,
};
use qflow_server::{router, AppState};
use sha2::{Digest, Sha256};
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
        b"artifacts-secret",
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

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn authed(method: &str, uri: &str, token: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
}

async fn create_artifact(app: &Router, token: &str, project_id: i64) -> i64 {
    let req = authed("POST", &format!("/projects/{project_id}/artifacts"), token)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"name":"model"}"#))
        .unwrap();
    let (status, bytes) = send(app, req).await;
    assert_eq!(status, StatusCode::CREATED);
    serde_json::from_slice::<ArtifactResponse>(&bytes)
        .unwrap()
        .id
}

/// Загружает blob и возвращает его хеш (через API).
async fn create_artifact_named(app: &Router, token: &str, project_id: i64, name: &str) -> i64 {
    let req = authed("POST", &format!("/projects/{project_id}/artifacts"), token)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::json!({ "name": name }).to_string()))
        .unwrap();
    let (status, bytes) = send(app, req).await;
    assert_eq!(status, StatusCode::CREATED);
    serde_json::from_slice::<ArtifactResponse>(&bytes)
        .unwrap()
        .id
}

async fn put_blob(app: &Router, token: &str, content: &[u8]) -> String {
    let req = authed("POST", "/blobs", token)
        .body(Body::from(content.to_vec()))
        .unwrap();
    let (status, bytes) = send(app, req).await;
    assert_eq!(status, StatusCode::CREATED);
    let resp: BlobResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(resp.hash, sha256_hex(content));
    resp.hash
}

async fn register_version(
    app: &Router,
    token: &str,
    artifact_id: i64,
    body: &RegisterVersionRequest,
) -> (StatusCode, VersionResponse) {
    let req = authed("POST", &format!("/artifacts/{artifact_id}/versions"), token)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(body).unwrap()))
        .unwrap();
    let (status, bytes) = send(app, req).await;
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn manifest(path: &str, hash: &str, size: i64) -> RegisterVersionRequest {
    RegisterVersionRequest {
        entries: vec![qflow_api_types::ManifestEntryDto {
            path: path.to_string(),
            hash: hash.to_string(),
            size,
        }],
        metadata: Default::default(),
    }
}

#[tokio::test]
async fn full_artifact_lifecycle() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let aid = create_artifact(&app, &tok, pid).await;

    // HEAD неизвестного blob → 404, затем загрузка → наличие.
    let h = sha256_hex(b"v1-content");
    let (status, _) = send(
        &app,
        authed("HEAD", &format!("/blobs/{h}"), &tok)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let hash = put_blob(&app, &tok, b"v1-content").await;
    let (status, _) = send(
        &app,
        authed("HEAD", &format!("/blobs/{hash}"), &tok)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Первая версия → 201, номер 1.
    let (status, v1) = register_version(&app, &tok, aid, &manifest("model.bin", &hash, 10)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(v1.number, 1);

    // Повторная регистрация идентичного набора → 200, тот же номер.
    let (status, v1b) = register_version(&app, &tok, aid, &manifest("model.bin", &hash, 10)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(v1b.number, 1);

    // Изменённый набор → 201, номер 2.
    let hash2 = put_blob(&app, &tok, b"v2-content").await;
    let (status, v2) = register_version(&app, &tok, aid, &manifest("model.bin", &hash2, 10)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(v2.number, 2);

    // GET версии и выдача файла.
    let (status, bytes) = send(
        &app,
        authed("GET", &format!("/artifacts/{aid}/versions/2"), &tok)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let got: VersionResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(got.entries[0].path, "model.bin");

    let (status, bytes) = send(
        &app,
        authed(
            "GET",
            &format!("/artifacts/{aid}/versions/2/files/model.bin"),
            &tok,
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"v2-content");

    // Алиасы: системный latest указывает на 2; пользовательский prod на 1.
    let (status, bytes) = send(
        &app,
        authed("GET", &format!("/artifacts/{aid}/aliases"), &tok)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let aliases: Vec<AliasResponse> = serde_json::from_slice(&bytes).unwrap();
    let latest = aliases.iter().find(|a| a.name == "latest").unwrap();
    assert_eq!(latest.number, 2);
    assert!(latest.is_system);

    let set = authed("POST", &format!("/artifacts/{aid}/aliases"), &tok)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"name":"prod","number":1}"#))
        .unwrap();
    assert_eq!(send(&app, set).await.0, StatusCode::NO_CONTENT);

    let del = authed("DELETE", &format!("/artifacts/{aid}/aliases/prod"), &tok)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, del).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn delete_version_then_artifact() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let aid = create_artifact(&app, &tok, pid).await;
    let hash = put_blob(&app, &tok, b"first").await;
    let hash2 = put_blob(&app, &tok, b"second").await;
    register_version(&app, &tok, aid, &manifest("model.bin", &hash, 5)).await;
    register_version(&app, &tok, aid, &manifest("model.bin", &hash2, 6)).await;

    // Удаление версии 1 → 204, в списке остаётся только версия 2.
    let del_v = authed("DELETE", &format!("/artifacts/{aid}/versions/1"), &tok)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, del_v).await.0, StatusCode::NO_CONTENT);
    let (status, bytes) = send(
        &app,
        authed("GET", &format!("/artifacts/{aid}/versions"), &tok)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let versions: Vec<VersionResponse> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        versions.iter().map(|v| v.number).collect::<Vec<_>>(),
        vec![2]
    );

    // Повторное удаление той же версии → 404.
    let del_again = authed("DELETE", &format!("/artifacts/{aid}/versions/1"), &tok)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, del_again).await.0, StatusCode::NOT_FOUND);

    // Удаление артефакта → 204; затем GET → 404.
    let del_a = authed("DELETE", &format!("/artifacts/{aid}"), &tok)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, del_a).await.0, StatusCode::NO_CONTENT);
    let (status, _) = send(
        &app,
        authed("GET", &format!("/artifacts/{aid}"), &tok)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Модуль окна задачи грузится браузером через динамический `import()`, который
/// не шлёт заголовок `Authorization` — токен передаётся в query (§3.7.5).
/// Файл `.js` отдаётся с MIME `text/javascript`, иначе браузер отклонит ESM.
#[tokio::test]
async fn version_file_served_to_browser_via_query_token_with_js_mime() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let aid = create_artifact(&app, &tok, pid).await;
    let content = b"export const x = 1;";
    let hash = put_blob(&app, &tok, content).await;
    let (status, _) = register_version(
        &app,
        &tok,
        aid,
        &manifest("index.js", &hash, content.len() as i64),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let req = Request::builder()
        .method("GET")
        .uri(format!(
            "/artifacts/{aid}/versions/1/files/index.js?token={tok}"
        ))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let ct = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(ct.starts_with("text/javascript"), "content-type was {ct}");
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), content);
}

/// Выдача файла окна по ИМЕНАМ проекта/артефакта и тегу версии (`latest`).
#[tokio::test]
async fn artifact_file_served_by_name_and_tag() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await; // имя проекта "proj"
    let aid = create_artifact(&app, &tok, pid).await; // имя артефакта "model"
    let content = b"export const x = 1;";
    let hash = put_blob(&app, &tok, content).await;
    let (status, _) = register_version(
        &app,
        &tok,
        aid,
        &manifest("index.js", &hash, content.len() as i64),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // Адресуем по имени, без знания числовых id; версия — системный тег latest.
    let req = authed(
        "GET",
        "/project/proj/artifact/model/latest/files/index.js",
        &tok,
    )
    .body(Body::empty())
    .unwrap();
    let (status, bytes) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes.as_slice(), content);

    // По номеру версии — тоже работает.
    let req = authed("GET", "/project/proj/artifact/model/1/files/index.js", &tok)
        .body(Body::empty())
        .unwrap();
    let (status, bytes) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes.as_slice(), content);
}

/// Файл окна по имени отдаётся БЕЗ токена: браузерный `import()` вложенного
/// модуля (`index.js` → `import './chart.mjs'`) не несёт ни заголовка, ни
/// `?token=` (query не наследуется относительным спецификатором). §3.7.5.
#[tokio::test]
async fn artifact_file_by_name_served_without_token() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await; // "proj"
    let aid = create_artifact(&app, &tok, pid).await; // "model"
    let content = b"export const x = 1;";
    let hash = put_blob(&app, &tok, content).await;
    let (status, _) = register_version(
        &app,
        &tok,
        aid,
        &manifest("chart.mjs", &hash, content.len() as i64),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // Без авторизации (как вложенный import из модуля окна).
    let req = Request::builder()
        .method("GET")
        .uri("/project/proj/artifact/model/latest/files/chart.mjs")
        .body(Body::empty())
        .unwrap();
    let (status, bytes) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes.as_slice(), content);
}

/// Имя артефакта с пространством имён (`/`, как у задач) — окно задачи
/// адресуется `window.url: /project/{p}/artifact/strategies/trend/train_window/latest/files/index.js`.
#[tokio::test]
async fn artifact_file_served_by_namespaced_name() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let aid = create_artifact_named(&app, &tok, pid, "strategies/trend/train_window").await;
    let content = b"export const x = 1;";
    let hash = put_blob(&app, &tok, content).await;
    let (status, _) = register_version(
        &app,
        &tok,
        aid,
        &manifest("index.js", &hash, content.len() as i64),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let req = authed(
        "GET",
        "/project/proj/artifact/strategies/trend/train_window/latest/files/index.js",
        &tok,
    )
    .body(Body::empty())
    .unwrap();
    let (status, bytes) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes.as_slice(), content);
}

/// Неизвестный артефакт по имени — 404.
#[tokio::test]
async fn artifact_file_by_unknown_name_is_not_found() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    create_project(&app, &tok).await;
    let req = authed(
        "GET",
        "/project/proj/artifact/ghost/latest/files/index.js",
        &tok,
    )
    .body(Body::empty())
    .unwrap();
    let (status, _) = send(&app, req).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Без токена (ни заголовка, ни query) выдача файла версии — 401.
#[tokio::test]
async fn version_file_without_token_is_unauthorized() {
    let (app, _dir) = test_app().await;
    let req = Request::builder()
        .method("GET")
        .uri("/artifacts/1/versions/1/files/index.js")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn version_with_missing_blob_is_rejected() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let aid = create_artifact(&app, &tok, pid).await;
    // Манифест ссылается на не загруженный объект → 422.
    let req = authed("POST", &format!("/artifacts/{aid}/versions"), &tok)
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_vec(&manifest("f", "deadbeef", 1)).unwrap(),
        ))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn duplicate_artifact_name_conflicts() {
    let (app, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    create_artifact(&app, &tok, pid).await;
    let req = authed("POST", &format!("/projects/{pid}/artifacts"), &tok)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"name":"model"}"#))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::CONFLICT);
}

#[tokio::test]
async fn requires_token() {
    let (app, _dir) = test_app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/projects/1/artifacts")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"name":"model"}"#))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
}
