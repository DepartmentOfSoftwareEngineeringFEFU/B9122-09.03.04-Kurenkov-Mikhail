//! Клиентская часть постоянной WS-сессии репозитория: отвечает на
//! сервер-инициируемые запросы содержимого git и шлёт `Sync` при изменении
//! рабочего дерева (живой ресинк конфигов задач — сервер по `Sync` перечитывает
//! `qflow.yaml` и публикует `TaskChanged`).

use crate::git::{answer, Git};
use anyhow::Context;
use futures_util::{SinkExt, StreamExt};
use notify::{recommended_watcher, RecursiveMode, Watcher};
use qflow_api_types::{SessionClientMsg, SessionServerMsg};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::tungstenite::Message;

/// Окно гашения всплеска событий ФС (редакторы пишут файл в несколько приёмов).
const WATCH_DEBOUNCE: Duration = Duration::from_millis(200);

/// Сообщение `Sync` с текущим коммитом и доступными путями.
fn sync_message(git: &dyn Git, paths: &[String]) -> anyhow::Result<Message> {
    let sync = SessionClientMsg::Sync {
        current_commit: git.current_commit()?,
        paths: paths.to_vec(),
    };
    Ok(Message::Text(serde_json::to_string(&sync)?))
}

/// Один проход сессии: подключиться, синхронизировать коммит/пути, обслуживать
/// запросы и слать `Sync` при изменениях `watch_root` — до закрытия соединения.
pub async fn run_session(
    ws_url: &str,
    token: &str,
    git: &dyn Git,
    paths: Vec<String>,
    watch_root: &Path,
) -> anyhow::Result<()> {
    let mut request = ws_url
        .into_client_request()
        .context("формирование WS-запроса")?;
    request.headers_mut().insert(
        AUTHORIZATION,
        format!("Bearer {token}")
            .parse()
            .context("заголовок токена")?,
    );
    let (ws, _resp) = connect_async(request).await.context("подключение WS")?;
    let (mut sink, mut stream) = ws.split();

    // Начальная синхронизация коммита и доступных путей.
    sink.send(sync_message(git, &paths)?)
        .await
        .context("отправка Sync")?;

    // Наблюдатель ФС: на каждое событие шлёт `()` в канал. Замыкание notify —
    // `Send + 'static`, поэтому несёт лишь отправитель сигнала, без доступа к git.
    let (change_tx, mut change_rx) = mpsc::unbounded_channel::<()>();
    let mut watcher = recommended_watcher(move |res: notify::Result<notify::Event>| {
        if res.is_ok() {
            let _ = change_tx.send(());
        }
    })
    .context("создание наблюдателя ФС")?;
    watcher
        .watch(watch_root, RecursiveMode::Recursive)
        .context("подписка на изменения рабочего дерева")?;

    loop {
        tokio::select! {
            message = stream.next() => {
                let Some(message) = message else { break };
                match message.context("чтение из WS")? {
                    Message::Text(text) => {
                        let SessionServerMsg::Request { request_id, op } =
                            serde_json::from_str(&text).context("разбор запроса сервера")?;
                        let result = answer(&op, git);
                        let response = SessionClientMsg::Response { request_id, result };
                        sink.send(Message::Text(serde_json::to_string(&response)?))
                            .await
                            .context("отправка Response")?;
                    }
                    Message::Ping(payload) => {
                        sink.send(Message::Pong(payload)).await.ok();
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            changed = change_rx.recv() => {
                if changed.is_none() {
                    break;
                }
                // Гасим всплеск: ждём паузы и сливаем накопившиеся события.
                tokio::time::sleep(WATCH_DEBOUNCE).await;
                while change_rx.try_recv().is_ok() {}
                sink.send(sync_message(git, &paths)?)
                    .await
                    .context("отправка Sync (ресинк)")?;
            }
        }
    }
    Ok(())
}

/// Бесконечная сессия с переподключением при обрыве (для `qflow repo connect`).
pub async fn run_session_reconnecting(
    ws_url: &str,
    token: &str,
    git: Arc<dyn Git>,
    paths: Vec<String>,
    watch_root: Arc<Path>,
) {
    loop {
        if let Err(e) = run_session(ws_url, token, git.as_ref(), paths.clone(), &watch_root).await {
            eprintln!("сессия репозитория прервана: {e}");
        }
        eprintln!("переподключение через 2с…");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
