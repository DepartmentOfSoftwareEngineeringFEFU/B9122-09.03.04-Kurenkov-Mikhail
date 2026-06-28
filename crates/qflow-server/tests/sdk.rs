//! Сквозной тест SDK кода задачи + конвейеров: run-scoped токен из выданного
//! run-задания используется кодом задачи для `GET /sdk/context`, регистрации
//! выходной версии артефакта (с привязкой к запуску) и инициации вложенного
//! запуска (инициатор = родитель). Проверяется и граница прав: run-scoped токен
//! не проходит на пользовательский маршрут.
//!
//! Узел не задействован: образ доводится до `ready` отчётом о build-задании по HTTP.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use qflow_api_types::{ClaimJobResponse, InitiatorView, RunView, SdkContextResponse};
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

    let blobs = Arc::new(FsBlobStore::new(
        dir.path().join("blobs"),
        Arc::new(Sha256Hasher),
    ));
    let registry = Arc::new(SessionRegistry::default());
    let gateway = Arc::new(CliRepoGateway::new(registry.clone()));
    let tokens = Arc::new(JwtTokenService::new(
        b"sdk-secret",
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

fn post_raw(uri: &str, token: &str, bytes: Vec<u8>) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(bytes))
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

async fn json(app: &Router, request: Request<Body>) -> serde_json::Value {
    let (_, bytes) = send(app, request).await;
    serde_json::from_slice(&bytes).unwrap()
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

/// Регистрирует проект+задачу, доводит образ до `ready` (имитируя узел отчётом о
/// build-задании) и создаёт запуск. Возвращает `(task_id, run_id)`.
async fn setup_ready_run(app: &Router, tok: &str, registry: &SessionRegistry) -> (i64, i64) {
    json(
        app,
        post("/projects", tok, serde_json::json!({"name":"proj"})),
    )
    .await;
    // Репозиторий нужен для provenance задачи (repo.current_commit).
    json(
        app,
        post(
            "/repos",
            tok,
            serde_json::json!({"name":"demo","root_path":"/code","current_commit":"c0"}),
        ),
    )
    .await;
    spawn_fake_session(registry, 1);
    let task = json(
        app,
        post(
            "/projects/1/tasks",
            tok,
            serde_json::json!({"repo_id": 1, "config_path": "qflow.yaml"}),
        ),
    )
    .await;
    let task_id = task["id"].as_i64().unwrap();

    // Обеспечиваем образ → build-задание; имитируем узел: claim + report done.
    json(
        app,
        post(
            &format!("/tasks/{task_id}/images"),
            tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    let node = json(
        app,
        post("/nodes/register", tok, serde_json::json!({"name":"n1"})),
    )
    .await;
    let node_id = node["id"].as_i64().unwrap();
    let claim: ClaimJobResponse = serde_json::from_value(
        json(
            app,
            post(
                &format!("/nodes/{node_id}/jobs/claim"),
                tok,
                serde_json::json!({}),
            ),
        )
        .await,
    )
    .unwrap();
    let build = claim.job.expect("build-задание");
    send(
        app,
        post(
            &format!("/jobs/{}/status", build.job_id),
            tok,
            serde_json::json!({"status":"done","image_ref":"qflow/1/release:abc","logs":[]}),
        ),
    )
    .await;

    // Образ готов → запуск сразу queued.
    let run = json(
        app,
        post(
            &format!("/tasks/{task_id}/runs"),
            tok,
            serde_json::json!({"profile":"release","parameters":{"epochs":7}}),
        ),
    )
    .await;
    assert_eq!(run["status"], "queued");
    (task_id, run["id"].as_i64().unwrap())
}

/// Выдаёт следующее задание узлу и возвращает его run-scoped токен.
async fn claim_run_token(app: &Router, tok: &str) -> String {
    let claim: ClaimJobResponse = serde_json::from_value(
        json(app, post("/nodes/1/jobs/claim", tok, serde_json::json!({}))).await,
    )
    .unwrap();
    claim
        .job
        .expect("run-задание")
        .run_token
        .expect("run-токен")
}

#[tokio::test]
async fn task_code_reads_context_registers_output_and_initiates_nested_run() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let (task_id, run_id) = setup_ready_run(&app, &tok, &registry).await;
    let run_tok = claim_run_token(&app, &tok).await;

    // 1. GET /sdk/context: код задачи видит свой запуск и параметры.
    let (status, bytes) = send(&app, get("/sdk/context", &run_tok)).await;
    assert_eq!(status, StatusCode::OK);
    let ctx: SdkContextResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(ctx.run_id, run_id);
    assert_eq!(ctx.task_id, task_id);
    assert_eq!(ctx.project_id, 1);

    // 2. Регистрация выходной версии артефакта от имени запуска. Артефакт код
    // задачи создаёт сам своим run-scoped токеном (сохранение работает по
    // умолчанию, без участия пользователя).
    json(
        &app,
        post(
            "/projects/1/artifacts",
            &run_tok,
            serde_json::json!({"name":"model"}),
        ),
    )
    .await;
    let blob = json(&app, post_raw("/blobs", &run_tok, b"weights".to_vec())).await;
    let hash = blob["hash"].as_str().unwrap().to_string();
    let (status, _) = send(
        &app,
        post(
            "/artifacts/1/versions",
            &run_tok,
            serde_json::json!({"entries":[{"path":"w.bin","hash":hash,"size":7}]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    // Версия привязана к запуску как выход.
    let run: RunView =
        serde_json::from_slice(&send(&app, get(&format!("/runs/{run_id}"), &tok)).await.1).unwrap();
    assert_eq!(run.outputs.len(), 1);
    assert_eq!(run.outputs[0].version_id, 1);
    assert_eq!(run.outputs[0].artifact_name, "model");
    assert_eq!(run.outputs[0].number, 1);

    // 3. Инициация вложенного запуска: инициатор = текущий запуск.
    let child = json(
        &app,
        post(
            &format!("/tasks/{task_id}/runs"),
            &run_tok,
            serde_json::json!({"profile":"release"}),
        ),
    )
    .await;
    let child_id = child["id"].as_i64().unwrap();
    assert_ne!(child_id, run_id);
    let child_view: RunView =
        serde_json::from_slice(&send(&app, get(&format!("/runs/{child_id}"), &tok)).await.1)
            .unwrap();
    assert_eq!(
        child_view.initiator,
        Some(InitiatorView {
            kind: "run".to_string(),
            id: run_id,
        })
    );
}

#[tokio::test]
async fn run_scoped_token_lists_and_gets_tasks_in_own_project() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let (task_id, _run_id) = setup_ready_run(&app, &tok, &registry).await;
    let run_tok = claim_run_token(&app, &tok).await;

    // Код задачи (оркестратор: retrain_pipeline, depgraph) перечисляет задачи
    // своего проекта и читает конкретную задачу run-scoped токеном.
    let (status, bytes) = send(&app, get("/projects/1/tasks", &run_tok)).await;
    assert_eq!(status, StatusCode::OK);
    let tasks: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["id"].as_i64().unwrap(), task_id);

    let (status, bytes) = send(&app, get(&format!("/tasks/{task_id}"), &run_tok)).await;
    assert_eq!(status, StatusCode::OK);
    let task: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(task["id"].as_i64().unwrap(), task_id);
}

#[tokio::test]
async fn run_scoped_token_cannot_see_tasks_of_other_project() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    setup_ready_run(&app, &tok, &registry).await; // запуск в проекте 1
    let run_tok = claim_run_token(&app, &tok).await;

    // Чужой проект 2: список задач run-scoped токеном → 404 (не виден).
    json(
        &app,
        post("/projects", &tok, serde_json::json!({"name":"other"})),
    )
    .await;
    let (status, _) = send(&app, get("/projects/2/tasks", &run_tok)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn run_scoped_token_rejected_on_user_route() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    setup_ready_run(&app, &tok, &registry).await;
    let run_tok = claim_run_token(&app, &tok).await;

    // Пользовательский маршрут недоступен коду задачи (deny-by-default).
    let (status, _) = send(
        &app,
        post("/projects", &run_tok, serde_json::json!({"name":"x"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // И наоборот: пользовательский токен не годится для /sdk/context.
    let (status, _) = send(&app, get("/sdk/context", &tok)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn run_scoped_artifact_create_confined_to_own_project() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    setup_ready_run(&app, &tok, &registry).await; // запуск в проекте 1
    let run_tok = claim_run_token(&app, &tok).await;

    // Чужой проект 2 (run-scoped токен привязан к проекту 1).
    json(
        &app,
        post("/projects", &tok, serde_json::json!({"name":"other"})),
    )
    .await;

    // В своём проекте — артефакт создаётся run-scoped токеном.
    let (status, _) = send(
        &app,
        post(
            "/projects/1/artifacts",
            &run_tok,
            serde_json::json!({"name":"mine"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // В чужом проекте — 404 (код задачи не видит чужие проекты).
    let (status, _) = send(
        &app,
        post(
            "/projects/2/artifacts",
            &run_tok,
            serde_json::json!({"name":"theirs"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn inputs_endpoint_records_and_returns_version_id() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let (_task_id, run_id) = setup_ready_run(&app, &tok, &registry).await;
    let run_tok = claim_run_token(&app, &tok).await;

    // Создаём артефакт и загружаем версию (run-scoped токеном, как делает код задачи).
    json(
        &app,
        post(
            "/projects/1/artifacts",
            &run_tok,
            serde_json::json!({"name": "dataset"}),
        ),
    )
    .await;
    let blob = json(&app, post_raw("/blobs", &run_tok, b"rawdata".to_vec())).await;
    let hash = blob["hash"].as_str().unwrap().to_string();
    let (status, _) = send(
        &app,
        post(
            "/artifacts/1/versions",
            &run_tok,
            serde_json::json!({"entries": [{"path": "data.bin", "hash": hash, "size": 7}]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // POST /runs/:id/inputs — регистрация версии как входа запуска.
    let (status, _) = send(
        &app,
        post(
            &format!("/runs/{run_id}/inputs"),
            &run_tok,
            serde_json::json!({"artifact_id": 1, "number": 1}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // GET /runs/:id — поле inputs должно содержать RunArtifactRef с именем и номером.
    let run: RunView =
        serde_json::from_slice(&send(&app, get(&format!("/runs/{run_id}"), &tok)).await.1).unwrap();
    assert_eq!(run.inputs.len(), 1);
    assert_eq!(run.inputs[0].version_id, 1);
    assert_eq!(run.inputs[0].artifact_name, "dataset");
    assert_eq!(run.inputs[0].number, 1);
}
