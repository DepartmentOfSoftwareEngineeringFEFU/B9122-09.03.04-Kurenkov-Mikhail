//! Реестр межзадачной шины: рассылка [`BusMessage`] подписчикам
//! WS `/bus`, изолированная по проекту через `tokio::sync::broadcast`.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::SystemTime;
use tokio::sync::broadcast;

const CHANNEL_CAPACITY: usize = 256;

/// Сообщение шины: топик, произвольная нагрузка и контекст публикации.
#[derive(Debug, Clone)]
pub struct BusMessage {
    pub topic: String,
    pub payload: serde_json::Value,
    pub run_id: Option<i64>,
    pub ts: SystemTime,
}

/// Реестр broadcast-каналов на проект: `project_id -> Sender<BusMessage>`.
/// Канал создаётся при первом обращении (подписка или публикация).
#[derive(Default)]
pub struct BusRegistry {
    channels: Mutex<HashMap<i64, broadcast::Sender<BusMessage>>>,
}

impl BusRegistry {
    /// Новый приёмник сообщений проекта (получает сообщения, опубликованные после подписки).
    pub fn subscribe(&self, project_id: i64) -> broadcast::Receiver<BusMessage> {
        self.channel(project_id).subscribe()
    }

    /// Публикует сообщение в канал проекта. Fire-and-forget: без подписчиков
    /// `send` вернёт ошибку, которую игнорируем.
    pub fn publish(&self, project_id: i64, message: BusMessage) {
        let _ = self.channel(project_id).send(message);
    }

    fn channel(&self, project_id: i64) -> broadcast::Sender<BusMessage> {
        self.channels
            .lock()
            .unwrap()
            .entry(project_id)
            .or_insert_with(|| broadcast::channel(CHANNEL_CAPACITY).0)
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_message(topic: &str) -> BusMessage {
        BusMessage {
            topic: topic.to_string(),
            payload: serde_json::json!({"v": 1}),
            run_id: Some(1),
            ts: SystemTime::now(),
        }
    }

    #[tokio::test]
    async fn subscriber_receives_message_published_to_same_project() {
        let registry = BusRegistry::default();
        let mut rx = registry.subscribe(1);

        registry.publish(1, sample_message("ohlcv/demo"));

        let msg = rx.recv().await.unwrap();
        assert_eq!(msg.topic, "ohlcv/demo");
    }

    #[tokio::test]
    async fn subscriber_does_not_receive_message_from_other_project() {
        let registry = BusRegistry::default();
        let mut rx_a = registry.subscribe(1);
        let _rx_b = registry.subscribe(2);

        registry.publish(2, sample_message("ohlcv/demo"));

        // Канал проекта 1 не получил сообщение проекта 2 — recv завис бы
        // навсегда без таймаута, поэтому проверяем через try_recv.
        assert!(matches!(
            rx_a.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn publish_without_subscribers_does_not_panic() {
        let registry = BusRegistry::default();
        registry.publish(1, sample_message("ohlcv/demo"));
    }
}
