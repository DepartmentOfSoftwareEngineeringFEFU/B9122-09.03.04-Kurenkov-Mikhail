//! WS-обработчик событийной шины (`/events`).
//!
//! Браузер не шлёт заголовок `Authorization` при апгрейде WS — токен передаётся
//! в query (`?token=`), хендлер аутентифицирует его сам (вне групп middleware).
//! После апгрейда: подписка на [`AppEvent`] из `state.events`, фильтрация по
//! топикам клиента (`Subscribe`/`Unsubscribe`), конвертация в [`EventDto`]
//! (с подгрузкой денормализованных полей через use-case'ы) и отправка
//! [`EventServerMsg::Event`].

use crate::error::ApiError;
use crate::handlers;
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use qflow_api_types::{AliasResponse, EventClientMsg, EventDto, EventServerMsg};
use qflow_application::events::AppEvent;
use serde::Deserialize;
use std::collections::HashSet;
use tokio::sync::broadcast;

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    token: String,
}

/// Апгрейд WS: проверяет токен из query, затем запускает цикл рассылки событий.
pub async fn events_ws(
    ws: WebSocketUpgrade,
    Query(query): Query<EventsQuery>,
    State(state): State<AppState>,
) -> Result<Response, ApiError> {
    state.authenticate.execute(&query.token).await?;
    Ok(ws.on_upgrade(move |socket| handle_socket(socket, state)))
}

async fn handle_socket(socket: WebSocket, state: AppState) {
    let mut rx = state.events.subscribe();
    let (mut sink, mut stream) = socket.split();
    let mut topics: HashSet<String> = HashSet::new();

    loop {
        tokio::select! {
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<EventClientMsg>(&text) {
                        Ok(EventClientMsg::Subscribe { topics: ts }) => {
                            topics.extend(ts);
                        }
                        Ok(EventClientMsg::Unsubscribe { topics: ts }) => {
                            for t in ts {
                                topics.remove(&t);
                            }
                        }
                        Err(_) => {}
                    },
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => {}
                }
            }
            event = rx.recv() => {
                let event = match event {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                let matched: Vec<String> = event
                    .topics()
                    .into_iter()
                    .filter(|t| topics.contains(t))
                    .collect();
                if matched.is_empty() {
                    continue;
                }
                let Some(dto) = to_event_dto(&state, event).await else { continue };
                for topic in matched {
                    let msg = EventServerMsg::Event { topic, event: dto.clone() };
                    let Ok(json) = serde_json::to_string(&msg) else { continue };
                    if sink.send(Message::Text(json)).await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

/// Конвертирует [`AppEvent`] в [`EventDto`], догружая денормализованные поля.
/// `None` — событие невозможно представить (например, алиас уже удалён) и
/// должно быть тихо пропущено (рассылка fire-and-forget).
async fn to_event_dto(state: &AppState, event: AppEvent) -> Option<EventDto> {
    match event {
        AppEvent::RunCreated(run) => Some(EventDto::RunCreated {
            run: handlers::run_view_with_outputs(state, run).await.ok()?,
        }),
        AppEvent::RunChanged(run) => Some(EventDto::RunChanged {
            run: handlers::run_view_with_outputs(state, run).await.ok()?,
        }),
        AppEvent::RunLogs { run_id, lines } => Some(EventDto::RunLogs {
            run_id: run_id.value(),
            lines,
        }),
        AppEvent::ImageChanged(image) => {
            let aliases = state.images.list_aliases(image.task_id).await.ok()?;
            let names = handlers::aliases_of(&aliases, image.id);
            Some(EventDto::ImageChanged {
                image: handlers::image_response(image, names),
            })
        }
        AppEvent::ImageLogs { image_id, lines } => Some(EventDto::ImageLogs {
            image_id: image_id.value(),
            lines,
        }),
        AppEvent::TaskRegistered(task) => Some(EventDto::TaskRegistered {
            task: handlers::task_response(task),
        }),
        AppEvent::TaskChanged(task) => Some(EventDto::TaskChanged {
            task: handlers::task_response(task),
        }),
        AppEvent::ArtifactCreated(artifact) => Some(EventDto::ArtifactCreated {
            artifact: handlers::artifact_response(artifact),
        }),
        AppEvent::VersionRegistered { artifact, version } => Some(EventDto::VersionRegistered {
            artifact_id: artifact.value(),
            version: handlers::version_response(version),
        }),
        AppEvent::AliasChanged { artifact, name } => {
            let aliases = state.list_aliases.execute(artifact).await.ok()?;
            let alias = aliases.into_iter().find(|a| a.name == name)?;
            Some(EventDto::AliasChanged {
                artifact_id: artifact.value(),
                alias: AliasResponse {
                    name: alias.name,
                    number: alias.number,
                    is_system: alias.is_system,
                },
            })
        }
        AppEvent::RepoConnected(repo) => Some(EventDto::RepoConnected {
            repo: handlers::repo_response(repo),
        }),
        AppEvent::RepoDisconnected(id) => Some(EventDto::RepoDisconnected { id: id.value() }),
    }
}
