//! SQLite-адаптер реестра узлов (порт [`NodeRegistry`]).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::NodeRegistry;
use qflow_domain::ids::NodeId;
use qflow_domain::node::Node;
use sqlx::sqlite::SqlitePool;
use sqlx::Row;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Реестр узлов поверх таблицы `nodes`.
pub struct SqliteNodeRegistry {
    pool: SqlitePool,
}

impl SqliteNodeRegistry {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn to_epoch(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn row_to_node(row: &sqlx::sqlite::SqliteRow) -> Result<Node, AppError> {
    let labels: Vec<String> = serde_json::from_str(&row.get::<String, _>("labels"))
        .map_err(|e| AppError::Port(e.to_string()))?;
    Ok(Node {
        id: NodeId::new(row.get::<i64, _>("id")),
        name: row.get::<String, _>("name"),
        labels,
        last_heartbeat: UNIX_EPOCH
            + Duration::from_secs(row.get::<i64, _>("last_heartbeat") as u64),
    })
}

#[async_trait]
impl NodeRegistry for SqliteNodeRegistry {
    async fn register(&self, name: &str, labels: &[String]) -> Result<Node, AppError> {
        let labels_json =
            serde_json::to_string(labels).map_err(|e| AppError::Port(e.to_string()))?;
        let now = now_epoch();
        // Регистрация по имени идемпотентна: повтор обновляет метки и активность.
        let row = sqlx::query(
            "INSERT INTO nodes (name, labels, last_heartbeat) VALUES (?, ?, ?) \
             ON CONFLICT (name) DO UPDATE SET labels = excluded.labels, \
             last_heartbeat = excluded.last_heartbeat \
             RETURNING id, name, labels, last_heartbeat",
        )
        .bind(name)
        .bind(labels_json)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        row_to_node(&row)
    }

    async fn heartbeat(&self, id: NodeId) -> Result<(), AppError> {
        sqlx::query("UPDATE nodes SET last_heartbeat = ? WHERE id = ?")
            .bind(now_epoch())
            .bind(id.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn list(&self) -> Result<Vec<Node>, AppError> {
        let rows = sqlx::query("SELECT id, name, labels, last_heartbeat FROM nodes ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        rows.iter().map(row_to_node).collect()
    }

    async fn stale(&self, now: SystemTime, ttl: Duration) -> Result<Vec<NodeId>, AppError> {
        let threshold = to_epoch(now).saturating_sub(ttl.as_secs() as i64);
        let rows = sqlx::query("SELECT id FROM nodes WHERE last_heartbeat < ?")
            .bind(threshold)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| NodeId::new(r.get::<i64, _>("id")))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    async fn repo() -> (SqliteNodeRegistry, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        (SqliteNodeRegistry::new(pool), dir)
    }

    #[tokio::test]
    async fn register_is_idempotent_by_name() {
        let (reg, _d) = repo().await;
        let a = reg.register("n1", &["cpu".to_string()]).await.unwrap();
        let b = reg.register("n1", &["gpu".to_string()]).await.unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(b.labels, vec!["gpu".to_string()]);
        assert_eq!(reg.list().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn stale_detects_old_heartbeat() {
        let (reg, _d) = repo().await;
        let n = reg.register("n1", &[]).await.unwrap();
        // now далеко в будущем → узел протух.
        let future = SystemTime::now() + Duration::from_secs(3600);
        let stale = reg.stale(future, Duration::from_secs(30)).await.unwrap();
        assert_eq!(stale, vec![n.id]);
        // свежий heartbeat исключает узел из протухших.
        reg.heartbeat(n.id).await.unwrap();
        let stale = reg
            .stale(SystemTime::now(), Duration::from_secs(30))
            .await
            .unwrap();
        assert!(stale.is_empty());
    }
}
