//! WS-обработчик межзадачной шины (`/bus`).
//!
//! Браузер/контейнер не шлёт заголовок `Authorization` при апгрейде WS —
//! токен передаётся в query (`?token=`), как и `/events`. Run-scoped токен
//! привязывает клиента к своему проекту; пользовательский токен обязан указать
//! проект через `?project=`. После апгрейда: подписка/публикация по топикам
//! ([`BusClientMsg`]), рассылка через [`crate::state::AppState::bus`].

use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use qflow_api_types::{BusClientMsg, BusServerMsg};
use qflow_application::bus::valid_topic;
use qflow_infrastructure::BusMessage;
use serde::Deserialize;
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

#[derive(Debug, Deserialize)]
pub struct BusQuery {
    token: String,
    project: Option<i64>,
}

/// Апгрейд WS: проверяет токен и проект, затем запускает цикл шины.
pub async fn bus_ws(
    ws: WebSocketUpgrade,
    Query(query): Query<BusQuery>,
    State(state): State<AppState>,
) -> Result<Response, ApiError> {
    let claims = state.authenticate.execute(&query.token).await?;
    let project_id = state.authorize_bus.execute(&claims, query.project).await?;
    let run_id = claims.run_scope().map(|(run_id, _)| run_id.value());
    Ok(ws.on_upgrade(move |socket| handle_socket(socket, state, project_id.value(), run_id)))
}

async fn handle_socket(socket: WebSocket, state: AppState, project_id: i64, run_id: Option<i64>) {
    let mut rx = state.bus.subscribe(project_id);
    let (mut sink, mut stream) = socket.split();
    let mut topics: HashSet<String> = HashSet::new();

    loop {
        tokio::select! {
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<BusClientMsg>(&text) {
                        Ok(BusClientMsg::Subscribe { topics: ts }) => {
                            topics.extend(ts);
                        }
                        Ok(BusClientMsg::Unsubscribe { topics: ts }) => {
                            for t in ts {
                                topics.remove(&t);
                            }
                        }
                        Ok(BusClientMsg::Publish { topic, payload }) => {
                            if !valid_topic(&topic) {
                                let msg = BusServerMsg::Error {
                                    message: format!("некорректный топик: {topic}"),
                                };
                                let Ok(json) = serde_json::to_string(&msg) else { continue };
                                if sink.send(Message::Text(json)).await.is_err() {
                                    return;
                                }
                                continue;
                            }
                            state.bus.publish(
                                project_id,
                                BusMessage {
                                    topic,
                                    payload,
                                    run_id,
                                    ts: SystemTime::now(),
                                },
                            );
                        }
                        Err(_) => {}
                    },
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => {}
                }
            }
            message = rx.recv() => {
                let message = match message {
                    Ok(message) => message,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if !topics.contains(&message.topic) {
                    continue;
                }
                let msg = BusServerMsg::Message {
                    topic: message.topic,
                    payload: message.payload,
                    run_id: message.run_id,
                    ts: to_unix(message.ts),
                };
                let Ok(json) = serde_json::to_string(&msg) else { continue };
                if sink.send(Message::Text(json)).await.is_err() {
                    return;
                }
            }
        }
    }
}

fn to_unix(ts: SystemTime) -> i64 {
    ts.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
