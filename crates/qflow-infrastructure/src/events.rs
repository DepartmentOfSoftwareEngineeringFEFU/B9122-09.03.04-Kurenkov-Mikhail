//! Адаптер событийной шины: транслирует [`AppEvent`] подписчикам
//! WS `/events` через `tokio::sync::broadcast`.

use qflow_application::events::{AppEvent, EventPublisher};
use tokio::sync::broadcast;

const CHANNEL_CAPACITY: usize = 256;

/// Публикует [`AppEvent`] в broadcast-канал; подписчики читают через [`subscribe`](Self::subscribe).
pub struct BroadcastPublisher {
    tx: broadcast::Sender<AppEvent>,
}

impl Default for BroadcastPublisher {
    fn default() -> Self {
        Self::new()
    }
}

impl BroadcastPublisher {
    pub fn new() -> Self {
        let (tx, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        Self { tx }
    }

    /// Новый приёмник событий (получает события, опубликованные после подписки).
    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.tx.subscribe()
    }
}

impl EventPublisher for BroadcastPublisher {
    fn publish(&self, event: AppEvent) {
        // Fire-and-forget: без подписчиков `send` вернёт ошибку, которую игнорируем.
        let _ = self.tx.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qflow_domain::ids::RepoId;

    #[tokio::test]
    async fn subscriber_receives_published_event() {
        let publisher = BroadcastPublisher::new();
        let mut rx = publisher.subscribe();

        publisher.publish(AppEvent::RepoDisconnected(RepoId::new(1)));

        let event = rx.recv().await.unwrap();
        match event {
            AppEvent::RepoDisconnected(id) => assert_eq!(id, RepoId::new(1)),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn publish_without_subscribers_does_not_panic() {
        let publisher = BroadcastPublisher::new();
        publisher.publish(AppEvent::RepoDisconnected(RepoId::new(1)));
    }
}
