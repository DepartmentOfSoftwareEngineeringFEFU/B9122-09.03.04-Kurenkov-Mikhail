//! WS-обработчик постоянной сессии репозитория (`/repos/{id}/session`).
//!
//! Сервер регистрирует сессию в реестре, пересылает в сокет сервер-инициируемые
//! запросы и принимает от CLI `Sync` (коммит/пути) и `Response` (ответы).

use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use axum::Extension;
use futures_util::{SinkExt, StreamExt};
use qflow_api_types::SessionClientMsg;
use qflow_application::auth::Claims;
use qflow_application::error::AppError;
use qflow_domain::ids::RepoId;

/// Апгрейд WS: проверяет владельца репозитория, затем запускает сессию.
pub async fn repo_session(
    ws: WebSocketUpgrade,
    Path(id): Path<i64>,
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
) -> Result<Response, ApiError> {
    let repo = state.get_repo.execute(RepoId::new(id)).await?;
    if Some(repo.owner) != claims.user_id() {
        // Скрываем существование чужого репозитория.
        return Err(AppError::NotFound(format!("репозиторий {id}")).into());
    }
    Ok(ws.on_upgrade(move |socket| handle_socket(socket, id, state)))
}

async fn handle_socket(socket: WebSocket, repo_id: i64, state: AppState) {
    let (handle, mut rx) = state.registry.register(repo_id);
    let (mut sink, mut stream) = socket.split();

    // Задача записи: сервер-инициируемые запросы → сокет.
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let Ok(json) = serde_json::to_string(&msg) else {
                continue;
            };
            if sink.send(Message::Text(json)).await.is_err() {
                break;
            }
        }
    });

    // Цикл чтения: Sync и Response от CLI.
    while let Some(Ok(message)) = stream.next().await {
        match message {
            Message::Text(text) => match serde_json::from_str::<SessionClientMsg>(&text) {
                Ok(SessionClientMsg::Sync {
                    current_commit,
                    paths,
                }) => {
                    handle.set_paths(paths);
                    // ВАЖНО: обработка Sync в ОТДЕЛЬНОЙ задаче. `resync_repo_tasks`
                    // дёргает гейтвей (`file_in_workdir`), который шлёт Request в
                    // CLI и ждёт `Response` — а `Response` приходит в ЭТОТ же
                    // цикл чтения. Ждать ресинк прямо здесь → дедлок (цикл не
                    // читает свой Response) → таймаут сессии. Поэтому spawn.
                    let state = state.clone();
                    tokio::spawn(async move {
                        let _ = state
                            .sync_repo
                            .execute(RepoId::new(repo_id), &current_commit)
                            .await;
                        // Перечитываем конфиги задач репозитория: изменённый
                        // `qflow.yaml` → `TaskChanged` → живое обновление в UI.
                        let _ = state.resync_repo_tasks.execute(RepoId::new(repo_id)).await;
                    });
                }
                Ok(SessionClientMsg::Response { request_id, result }) => {
                    handle.resolve(request_id, result);
                }
                Err(_) => {}
            },
            Message::Close(_) => break,
            _ => {}
        }
    }

    writer.abort();
    state.registry.remove(repo_id);
    let _ = state.disconnect_repo.execute(RepoId::new(repo_id)).await;
}
