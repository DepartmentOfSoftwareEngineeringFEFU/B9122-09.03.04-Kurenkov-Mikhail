//! Интеграционные тесты WS `/events`: подписка по топику, создание
//! ресурсов через REST, получение соответствующих EventDto по подписанным топикам.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use qflow_api_types::{
    ArtifactResponse, EventClientMsg, EventDto, EventServerMsg, ManifestEntryDto,
    RegisterVersionRequest, RepoResponse, RunView,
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
use sha2::{Digest as _, Sha256};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message as WsMessage;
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
        b"events-secret",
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
async fn run_created_is_broadcast_to_subscribed_topic() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let task_id = setup(&app, &tok, &registry).await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serve_app = app.clone();
    tokio::spawn(async move {
        axum::serve(listener, serve_app).await.unwrap();
    });

    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/events?token={tok}"))
        .await
        .unwrap();

    let subscribe = EventClientMsg::Subscribe {
        topics: vec![format!("task/{task_id}")],
    };
    ws.send(WsMessage::Text(serde_json::to_string(&subscribe).unwrap()))
        .await
        .unwrap();

    // Небольшая пауза, чтобы хендлер успел обработать Subscribe до публикации события.
    tokio::time::sleep(Duration::from_millis(50)).await;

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
    let created: RunView = serde_json::from_slice(&bytes).unwrap();

    // `CreateRun` сначала обеспечивает образ (ImageChanged на тот же топик `task/{id}`),
    // затем создаёт запуск (RunCreated) — читаем, пропуская не интересующие события.
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("событие получено вовремя")
            .expect("сокет открыт")
            .unwrap();
        let WsMessage::Text(text) = msg else {
            panic!("ожидалось текстовое сообщение, получено {msg:?}");
        };
        let server_msg: EventServerMsg = serde_json::from_str(&text).unwrap();
        match server_msg {
            EventServerMsg::Event { topic, event } => {
                assert_eq!(topic, format!("task/{task_id}"));
                match event {
                    EventDto::RunCreated { run } => {
                        assert_eq!(run.id, created.id);
                        break;
                    }
                    EventDto::ImageChanged { .. } => continue,
                    other => panic!("неожиданное событие: {other:?}"),
                }
            }
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

async fn ws_connect(
    app: &Router,
    tok: &str,
) -> (
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    std::net::SocketAddr,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serve_app = app.clone();
    tokio::spawn(async move {
        axum::serve(listener, serve_app).await.unwrap();
    });
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/events?token={tok}"))
        .await
        .unwrap();
    (ws, addr)
}

async fn subscribe_and_wait(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    topics: Vec<String>,
) {
    ws.send(WsMessage::Text(
        serde_json::to_string(&EventClientMsg::Subscribe { topics }).unwrap(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
}

async fn next_event(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> (String, EventDto) {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("событие получено вовремя")
            .expect("сокет открыт")
            .unwrap();
        if let WsMessage::Text(text) = msg {
            let EventServerMsg::Event { topic, event } = serde_json::from_str(&text).unwrap();
            return (topic, event);
        }
    }
}

#[tokio::test]
async fn task_registered_is_broadcast_to_project_topic() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;

    let (_, bytes) = send(
        &app,
        post("/projects", &tok, serde_json::json!({"name": "proj"})),
    )
    .await;
    let pid = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap();

    let (status, bytes) = send(
        &app,
        post(
            "/repos",
            &tok,
            serde_json::json!({"name":"demo","root_path":"/code","current_commit":"c0"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let repo_id = serde_json::from_slice::<RepoResponse>(&bytes).unwrap().id;
    spawn_fake_session(&registry, repo_id);

    let (mut ws, _) = ws_connect(&app, &tok).await;
    subscribe_and_wait(&mut ws, vec![format!("project/{pid}")]).await;

    let (status, _) = send(
        &app,
        post(
            &format!("/projects/{pid}/tasks"),
            &tok,
            serde_json::json!({"repo_id": repo_id, "config_path": "qflow.yaml"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (topic, event) = next_event(&mut ws).await;
    assert_eq!(topic, format!("project/{pid}"));
    assert!(matches!(event, EventDto::TaskRegistered { .. }));
}

#[tokio::test]
async fn repo_connected_is_broadcast_to_repos_topic() {
    let (app, _registry, _dir) = test_app().await;
    let tok = token(&app).await;

    let (mut ws, _) = ws_connect(&app, &tok).await;
    subscribe_and_wait(&mut ws, vec!["repos".to_string()]).await;

    let (status, _) = send(
        &app,
        post(
            "/repos",
            &tok,
            serde_json::json!({"name":"demo","root_path":"/code","current_commit":"c0"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (topic, event) = next_event(&mut ws).await;
    assert_eq!(topic, "repos");
    assert!(matches!(event, EventDto::RepoConnected { .. }));
}

#[tokio::test]
async fn run_changed_is_broadcast_on_stop() {
    let (app, registry, _dir) = test_app().await;
    let tok = token(&app).await;
    let task_id = setup(&app, &tok, &registry).await;

    let (status, bytes) = send(
        &app,
        post(
            &format!("/tasks/{task_id}/runs"),
            &tok,
            serde_json::json!({"profile":"release","parameters":{"epochs":5}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let run_id = serde_json::from_slice::<RunView>(&bytes).unwrap().id;

    let (mut ws, _) = ws_connect(&app, &tok).await;
    subscribe_and_wait(&mut ws, vec![format!("run/{run_id}")]).await;

    let (status, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri(format!("/runs/{run_id}/stop"))
            .header("authorization", format!("Bearer {tok}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // RunChanged может прийти после ImageChanged на том же топике `task/{id}`,
    // поэтому читаем в цикле.
    loop {
        let (topic, event) = next_event(&mut ws).await;
        assert_eq!(topic, format!("run/{run_id}"));
        if let EventDto::RunChanged { .. } = event {
            break;
        }
    }
}

#[tokio::test]
async fn artifact_events_are_broadcast() {
    let (app, _registry, _dir) = test_app().await;
    let tok = token(&app).await;

    let (_, bytes) = send(
        &app,
        post("/projects", &tok, serde_json::json!({"name": "proj"})),
    )
    .await;
    let pid = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap();

    let (mut ws, _) = ws_connect(&app, &tok).await;
    subscribe_and_wait(&mut ws, vec![format!("project/{pid}")]).await;

    // ArtifactCreated
    let (status, bytes) = send(
        &app,
        post(
            &format!("/projects/{pid}/artifacts"),
            &tok,
            serde_json::json!({"name": "model"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let aid = serde_json::from_slice::<ArtifactResponse>(&bytes)
        .unwrap()
        .id;

    let (topic, event) = next_event(&mut ws).await;
    assert_eq!(topic, format!("project/{pid}"));
    assert!(matches!(event, EventDto::ArtifactCreated { .. }));

    // Subscribe to artifact topic for VersionRegistered + AliasChanged
    subscribe_and_wait(&mut ws, vec![format!("artifact/{aid}")]).await;

    // Upload blob, register version → VersionRegistered
    let content = b"model-weights-v1";
    let hash = sha256_hex(content);
    send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/blobs")
            .header("authorization", format!("Bearer {tok}"))
            .body(Body::from(content.to_vec()))
            .unwrap(),
    )
    .await;

    let version_req = RegisterVersionRequest {
        entries: vec![ManifestEntryDto {
            path: "weights.bin".to_string(),
            hash: hash.clone(),
            size: content.len() as i64,
        }],
        metadata: Default::default(),
    };
    let (status, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri(format!("/artifacts/{aid}/versions"))
            .header("authorization", format!("Bearer {tok}"))
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&version_req).unwrap()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (topic, event) = next_event(&mut ws).await;
    assert_eq!(topic, format!("artifact/{aid}"));
    assert!(matches!(event, EventDto::VersionRegistered { .. }));

    // Set alias → AliasChanged
    let (status, _) = send(
        &app,
        post(
            &format!("/artifacts/{aid}/aliases"),
            &tok,
            serde_json::json!({"name": "latest", "number": 1}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (topic, event) = next_event(&mut ws).await;
    assert_eq!(topic, format!("artifact/{aid}"));
    assert!(matches!(event, EventDto::AliasChanged { .. }));
}

#[tokio::test]
async fn handle_socket_tolerates_invalid_and_nontextmessages() {
    let (app, _registry, _dir) = test_app().await;
    let tok = token(&app).await;

    let (mut ws, _) = ws_connect(&app, &tok).await;
    subscribe_and_wait(&mut ws, vec!["repos".to_string()]).await;

    // Err(_) branch: unparseable JSON is ignored
    ws.send(WsMessage::Text("not-json".to_string()))
        .await
        .unwrap();

    // _ => {} branch: binary frames are ignored
    ws.send(WsMessage::Binary(vec![0u8, 1, 2])).await.unwrap();

    // Unsubscribe branch
    ws.send(WsMessage::Text(
        serde_json::to_string(&EventClientMsg::Unsubscribe {
            topics: vec!["repos".to_string()],
        })
        .unwrap(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Re-subscribe to verify socket still alive
    subscribe_and_wait(&mut ws, vec!["repos".to_string()]).await;
    let (status, _) = send(
        &app,
        post(
            "/repos",
            &tok,
            serde_json::json!({"name":"demo2","root_path":"/code2","current_commit":"c0"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (topic, event) = next_event(&mut ws).await;
    assert_eq!(topic, "repos");
    assert!(matches!(event, EventDto::RepoConnected { .. }));
}
