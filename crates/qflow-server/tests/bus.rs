//! Интеграционный тест WS `/bus`: межзадачная шина — подписка,
//! публикация, изоляция по проекту, авторизация по типу токена.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use qflow_api_types::{BusClientMsg, BusServerMsg};
use qflow_application::ports::TokenService;
use qflow_domain::ids::{ProjectId, RunId};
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
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tower::ServiceExt;

async fn test_app() -> (Router, Arc<JwtTokenService>, tempfile::TempDir) {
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
        b"bus-secret",
        Duration::from_secs(3600),
        Arc::new(SystemClock),
    ));
    let state = AppState::new(
        users,
        hasher,
        tokens.clone(),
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

fn post(uri: &str, token: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn user_token(app: &Router) -> String {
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

/// Запускает приложение на случайном порту, возвращает адрес.
async fn spawn(app: Router) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
}

#[tokio::test]
async fn run_scoped_clients_are_isolated_by_project_and_see_own_publish() {
    let (app, tokens, _dir) = test_app().await;
    let addr = spawn(app).await;

    let token_a = tokens
        .issue_run_scoped(RunId::new(1), ProjectId::new(1))
        .unwrap();
    let token_b = tokens
        .issue_run_scoped(RunId::new(2), ProjectId::new(2))
        .unwrap();

    let (mut ws_a, _) =
        tokio_tungstenite::connect_async(format!("ws://{addr}/bus?token={token_a}"))
            .await
            .unwrap();
    let (mut ws_b, _) =
        tokio_tungstenite::connect_async(format!("ws://{addr}/bus?token={token_b}"))
            .await
            .unwrap();

    let subscribe = BusClientMsg::Subscribe {
        topics: vec!["demo/topic".to_string()],
    };
    ws_a.send(WsMessage::Text(serde_json::to_string(&subscribe).unwrap()))
        .await
        .unwrap();
    ws_b.send(WsMessage::Text(serde_json::to_string(&subscribe).unwrap()))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let publish = BusClientMsg::Publish {
        topic: "demo/topic".to_string(),
        payload: serde_json::json!({"v": 1}),
    };
    ws_a.send(WsMessage::Text(serde_json::to_string(&publish).unwrap()))
        .await
        .unwrap();

    // Клиент A подписан на тот же топик в своём проекте — получает собственную публикацию.
    let msg = tokio::time::timeout(Duration::from_secs(5), ws_a.next())
        .await
        .expect("сообщение получено вовремя")
        .expect("сокет открыт")
        .unwrap();
    let WsMessage::Text(text) = msg else {
        panic!("ожидалось текстовое сообщение, получено {msg:?}");
    };
    match serde_json::from_str::<BusServerMsg>(&text).unwrap() {
        BusServerMsg::Message {
            topic,
            payload,
            run_id,
            ..
        } => {
            assert_eq!(topic, "demo/topic");
            assert_eq!(payload, serde_json::json!({"v": 1}));
            assert_eq!(run_id, Some(1));
        }
        other => panic!("ожидалось Message, получено {other:?}"),
    }

    // Клиент B — другой проект, публикацию из проекта A не получает.
    let result = tokio::time::timeout(Duration::from_millis(200), ws_b.next()).await;
    assert!(result.is_err(), "клиент B не должен получать чужой проект");
}

#[tokio::test]
async fn user_token_without_project_query_is_rejected() {
    let (app, tokens, _dir) = test_app().await;

    // Регистрируем пользователя, чтобы получить валидный (но без проекта) токен.
    let user_id = qflow_domain::ids::UserId::new(1);
    let token = tokens.issue(&user_id).unwrap();

    let addr = spawn(app).await;
    let err = tokio_tungstenite::connect_async(format!("ws://{addr}/bus?token={token}"))
        .await
        .expect_err("подключение без ?project= должно быть отклонено");

    match err {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        other => panic!("ожидалась ошибка HTTP, получено {other:?}"),
    }
}

#[tokio::test]
async fn user_token_with_project_query_connects_with_run_id_none() {
    let (app, _tokens, _dir) = test_app().await;
    let tok = user_token(&app).await;
    let (_, bytes) = send(
        &app,
        post("/projects", &tok, serde_json::json!({"name":"demo"})),
    )
    .await;
    let project_id = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap();

    let addr = spawn(app).await;
    let (mut ws, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/bus?token={tok}&project={project_id}"
    ))
    .await
    .unwrap();

    let subscribe = BusClientMsg::Subscribe {
        topics: vec!["demo/topic".to_string()],
    };
    ws.send(WsMessage::Text(serde_json::to_string(&subscribe).unwrap()))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let publish = BusClientMsg::Publish {
        topic: "demo/topic".to_string(),
        payload: serde_json::json!({"v": 2}),
    };
    ws.send(WsMessage::Text(serde_json::to_string(&publish).unwrap()))
        .await
        .unwrap();

    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("сообщение получено вовремя")
        .expect("сокет открыт")
        .unwrap();
    let WsMessage::Text(text) = msg else {
        panic!("ожидалось текстовое сообщение, получено {msg:?}");
    };
    match serde_json::from_str::<BusServerMsg>(&text).unwrap() {
        BusServerMsg::Message { run_id, .. } => assert_eq!(run_id, None),
        other => panic!("ожидалось Message, получено {other:?}"),
    }
}

#[tokio::test]
async fn invalid_topic_publish_returns_error_without_broadcast() {
    let (app, tokens, _dir) = test_app().await;
    let addr = spawn(app).await;

    let token = tokens
        .issue_run_scoped(RunId::new(1), ProjectId::new(1))
        .unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/bus?token={token}"))
        .await
        .unwrap();

    let subscribe = BusClientMsg::Subscribe {
        topics: vec!["bad topic".to_string()],
    };
    ws.send(WsMessage::Text(serde_json::to_string(&subscribe).unwrap()))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let publish = BusClientMsg::Publish {
        topic: "bad topic".to_string(),
        payload: serde_json::json!({"v": 1}),
    };
    ws.send(WsMessage::Text(serde_json::to_string(&publish).unwrap()))
        .await
        .unwrap();

    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("сообщение получено вовремя")
        .expect("сокет открыт")
        .unwrap();
    let WsMessage::Text(text) = msg else {
        panic!("ожидалось текстовое сообщение, получено {msg:?}");
    };
    match serde_json::from_str::<BusServerMsg>(&text).unwrap() {
        BusServerMsg::Error { .. } => {}
        other => panic!("ожидалось Error, получено {other:?}"),
    }
}
