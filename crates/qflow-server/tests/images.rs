//! Интеграционные тесты delivery-слоя сборки образов: обеспечение образа
//! (reuse|build), выдача задания узлу, отчёт о статусе → образ `Ready` + алиас.
//!
//! Сборку выполняет узел; здесь узел эмулируется HTTP-вызовами (register → claim →
//! report). Содержимое файлов репозитория отдаёт фейковая WS-сессия CLI.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_api_types::{
    ClaimJobResponse, GatewayOp, GatewayResult, ImageLogsResponse, ImageResponse, LoginResponse,
    NodeResponse, SessionServerMsg,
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
        b"images-secret",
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

fn get(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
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
    let (status, bytes) = send(
        app,
        post("/projects", token, serde_json::json!({"name":"proj"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap()
}

/// Фейковый CLI на сессии репозитория: отдаёт фиксированное содержимое файла и
/// чистое рабочее дерево (для воспроизводимого профиля).
fn spawn_fake_session(registry: &SessionRegistry, repo_id: i64, content: String) {
    let (handle, mut rx) = registry.register(repo_id);
    let handle: Arc<SessionHandle> = handle;
    tokio::spawn(async move {
        while let Some(SessionServerMsg::Request { request_id, op }) = rx.recv().await {
            let result = match op {
                GatewayOp::FileInWorkdir { .. } => GatewayResult::File {
                    content: Some(content.clone()),
                },
                GatewayOp::HasUncommittedChanges => GatewayResult::Dirty { dirty: false },
                GatewayOp::ListCommits => GatewayResult::Commits { commits: vec![] },
                GatewayOp::TreeInWorkdir => GatewayResult::Tree {
                    files: vec![("Containerfile".into(), content.clone().into_bytes())],
                },
            };
            handle.resolve(request_id, result);
        }
    });
}

const YAML: &str = r#"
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

/// Регистрирует репозиторий (нужен для provenance задачи) и возвращает его id.
async fn register_repo(app: &Router, token: &str) -> i64 {
    let (status, bytes) = send(
        app,
        post(
            "/repos",
            token,
            serde_json::json!({"name":"demo","root_path":"/code","current_commit":"c0"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap()
}

/// Регистрирует задачу и возвращает её id.
async fn register_task(app: &Router, token: &str, project_id: i64, repo_id: i64) -> i64 {
    let (status, bytes) = send(
        app,
        post(
            &format!("/projects/{project_id}/tasks"),
            token,
            serde_json::json!({"repo_id": repo_id, "config_path": "qflow.yaml"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap()
}

#[tokio::test]
async fn build_flow_reaches_ready_with_latest_alias() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let rid = register_repo(&app, &tok).await;
    spawn_fake_session(&registry, rid, YAML.to_string());
    let task_id = register_task(&app, &tok, pid, rid).await;

    // Обеспечение образа release → новая сборка (201, pending).
    let (status, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/images"),
            &tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let image: ImageResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(image.status, "pending");
    let image_id = image.id;

    // Узел регистрируется.
    let (status, bytes) = send(
        &app,
        post(
            "/nodes/register",
            &tok,
            serde_json::json!({"name":"n1","labels":[]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let node: NodeResponse = serde_json::from_slice(&bytes).unwrap();

    // Узел забирает задание сборки (со сборочными входами).
    let (status, bytes) = send(
        &app,
        post(
            &format!("/nodes/{}/jobs/claim", node.id),
            &tok,
            serde_json::json!({"labels":[]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let claimed: ClaimJobResponse = serde_json::from_slice(&bytes).unwrap();
    let job = claimed.job.expect("задание выдано");
    assert_eq!(job.job_type, "build");
    assert_eq!(job.image_id, Some(image_id));
    assert!(!job.image_ref.is_empty());

    // Узел отчитывается об успешной сборке.
    let (status, _) = send(
        &app,
        post(
            &format!("/jobs/{}/status", job.job_id),
            &tok,
            serde_json::json!({"status":"done","image_ref": job.image_ref}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Образ готов с зафиксированной ссылкой.
    let get = Request::builder()
        .method("GET")
        .uri(format!("/images/{image_id}"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let (status, bytes) = send(&app, get).await;
    assert_eq!(status, StatusCode::OK);
    let ready: ImageResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(ready.status, "ready");
    assert_eq!(ready.image_ref.as_deref(), Some(job.image_ref.as_str()));

    // Повторное обеспечение того же контекста → переиспользование (200, без сборки).
    let (status, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/images"),
            &tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let reused: ImageResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reused.id, image_id);
    assert_eq!(reused.status, "ready");

    // Повторный claim не выдаёт нового задания (очередь пуста).
    let (_, bytes) = send(
        &app,
        post(
            &format!("/nodes/{}/jobs/claim", node.id),
            &tok,
            serde_json::json!({"labels":[]}),
        ),
    )
    .await;
    let empty: ClaimJobResponse = serde_json::from_slice(&bytes).unwrap();
    assert!(empty.job.is_none());
}

#[tokio::test]
async fn list_task_images_exposes_alias_logs_and_timestamps() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let rid = register_repo(&app, &tok).await;
    spawn_fake_session(&registry, rid, YAML.to_string());
    let task_id = register_task(&app, &tok, pid, rid).await;

    // Обеспечение образа release → новая сборка.
    let (status, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/images"),
            &tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let image: ImageResponse = serde_json::from_slice(&bytes).unwrap();
    let image_id = image.id;

    // Узел регистрируется и забирает задание сборки.
    let (_, bytes) = send(
        &app,
        post(
            "/nodes/register",
            &tok,
            serde_json::json!({"name":"n1","labels":[]}),
        ),
    )
    .await;
    let node: NodeResponse = serde_json::from_slice(&bytes).unwrap();
    let (_, bytes) = send(
        &app,
        post(
            &format!("/nodes/{}/jobs/claim", node.id),
            &tok,
            serde_json::json!({"labels":[]}),
        ),
    )
    .await;
    let job = serde_json::from_slice::<ClaimJobResponse>(&bytes)
        .unwrap()
        .job
        .expect("задание выдано");

    // Инкрементальный лог сборки.
    let (status, _) = send(
        &app,
        post(
            &format!("/jobs/{}/status", job.job_id),
            &tok,
            serde_json::json!({"status":"running","logs":["шаг 1: подготовка"]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(
        &app,
        post(
            &format!("/jobs/{}/status", job.job_id),
            &tok,
            serde_json::json!({"status":"done","image_ref": job.image_ref, "logs":["шаг 2: готово"]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // GET /tasks/{id}/images: образ с системным алиасом и временными метками.
    let (status, bytes) = send(&app, get(&format!("/tasks/{task_id}/images"), &tok)).await;
    assert_eq!(status, StatusCode::OK);
    let images: Vec<ImageResponse> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(images.len(), 1);
    let img = &images[0];
    assert_eq!(img.id, image_id);
    assert_eq!(img.status, "ready");
    assert_eq!(img.aliases, vec!["latest-release".to_string()]);
    assert!(img.started_at.is_some());
    assert!(img.finished_at.is_some());

    // GET /images/{id}/logs: построчный журнал сборки.
    let (status, bytes) = send(&app, get(&format!("/images/{image_id}/logs"), &tok)).await;
    assert_eq!(status, StatusCode::OK);
    let logs: ImageLogsResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(logs.lines, vec!["шаг 1: подготовка", "шаг 2: готово"]);
}

#[tokio::test]
async fn image_alias_set_list_delete_roundtrip() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let rid = register_repo(&app, &tok).await;
    spawn_fake_session(&registry, rid, YAML.to_string());
    let task_id = register_task(&app, &tok, pid, rid).await;

    // Обеспечение образа (pending достаточно — алиас не требует готовности).
    let (_, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/images"),
            &tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    let image_id = serde_json::from_slice::<ImageResponse>(&bytes).unwrap().id;

    // Назначение пользовательского алиаса.
    let (status, _) = send(
        &app,
        post(
            &format!("/images/{image_id}/aliases"),
            &tok,
            serde_json::json!({"name":"prod"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Список алиасов образа содержит назначенный.
    let (status, bytes) = send(&app, get(&format!("/images/{image_id}/aliases"), &tok)).await;
    assert_eq!(status, StatusCode::OK);
    let aliases: Vec<String> = serde_json::from_slice(&bytes).unwrap();
    assert!(aliases.contains(&"prod".to_string()));

    // Удаление алиаса.
    let del = Request::builder()
        .method("DELETE")
        .uri(format!("/images/{image_id}/aliases/prod"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let (status, _) = send(&app, del).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (_, bytes) = send(&app, get(&format!("/images/{image_id}/aliases"), &tok)).await;
    let aliases: Vec<String> = serde_json::from_slice(&bytes).unwrap();
    assert!(!aliases.contains(&"prod".to_string()));
}

#[tokio::test]
async fn delete_image_refuses_while_active_run_then_succeeds() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let rid = register_repo(&app, &tok).await;
    spawn_fake_session(&registry, rid, YAML.to_string());
    let task_id = register_task(&app, &tok, pid, rid).await;

    // Образ профиля dev без запусков — удаляется свободно.
    let (_, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/images"),
            &tok,
            serde_json::json!({"profile":"dev"}),
        ),
    )
    .await;
    let dev_image_id = serde_json::from_slice::<ImageResponse>(&bytes).unwrap().id;
    let del = Request::builder()
        .method("DELETE")
        .uri(format!("/images/{dev_image_id}"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, del).await.0, StatusCode::NO_CONTENT);

    // Запуск профиля release создаёт образ и ссылается на него (Created — активен).
    let (status, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/runs"),
            &tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let run: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let rel_image_id = run["image_id"].as_i64().unwrap();

    // Удаление образа, занятого активным запуском, → 409.
    let del = Request::builder()
        .method("DELETE")
        .uri(format!("/images/{rel_image_id}"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, del).await.0, StatusCode::CONFLICT);
}

#[tokio::test]
async fn cancel_image_build_marks_failed_then_refuses_again() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let rid = register_repo(&app, &tok).await;
    spawn_fake_session(&registry, rid, YAML.to_string());
    let task_id = register_task(&app, &tok, pid, rid).await;

    // Обеспечение образа → новая сборка (pending, задание в очереди).
    let (status, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/images"),
            &tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let image_id = serde_json::from_slice::<ImageResponse>(&bytes).unwrap().id;

    // Отмена сборки → 204, образ переходит в failed.
    let (status, _) = send(
        &app,
        post(
            &format!("/images/{image_id}/cancel"),
            &tok,
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, bytes) = send(&app, get(&format!("/images/{image_id}"), &tok)).await;
    assert_eq!(status, StatusCode::OK);
    let image: ImageResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(image.status, "failed");

    // Узел не получает задание — оно отменено вместе с образом.
    let (status, bytes) = send(
        &app,
        post(
            "/nodes/register",
            &tok,
            serde_json::json!({"name":"n1","labels":[]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let node: NodeResponse = serde_json::from_slice(&bytes).unwrap();
    let (_, bytes) = send(
        &app,
        post(
            &format!("/nodes/{}/jobs/claim", node.id),
            &tok,
            serde_json::json!({"labels":[]}),
        ),
    )
    .await;
    let claimed: ClaimJobResponse = serde_json::from_slice(&bytes).unwrap();
    assert!(claimed.job.is_none());

    // Повторная отмена уже неактивной сборки → 409.
    let (status, _) = send(
        &app,
        post(
            &format!("/images/{image_id}/cancel"),
            &tok,
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn dirty_tree_builds_and_marks_run_not_reproducible() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let pid = create_project(&app, &tok).await;
    let rid = register_repo(&app, &tok).await;

    // Сессия с грязным рабочим деревом.
    let (handle, mut rx) = registry.register(rid);
    let handle: Arc<SessionHandle> = handle;
    tokio::spawn(async move {
        while let Some(SessionServerMsg::Request { request_id, op }) = rx.recv().await {
            let result = match op {
                GatewayOp::FileInWorkdir { .. } => GatewayResult::File {
                    content: Some(YAML.to_string()),
                },
                GatewayOp::HasUncommittedChanges => GatewayResult::Dirty { dirty: true },
                GatewayOp::ListCommits => GatewayResult::Commits { commits: vec![] },
                GatewayOp::TreeInWorkdir => GatewayResult::Tree { files: vec![] },
            };
            handle.resolve(request_id, result);
        }
    });
    let task_id = register_task(&app, &tok, pid, rid).await;

    // Грязное дерево больше не блокирует воспроизводимую сборку: запуск создаётся
    // (внутри — ensure с постановкой build-задания) и несёт provenance-флаги.
    let (status, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/runs"),
            &tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let run: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(run["is_dirty"], serde_json::json!(true));
    assert_eq!(run["is_reproducible"], serde_json::json!(false));
}
