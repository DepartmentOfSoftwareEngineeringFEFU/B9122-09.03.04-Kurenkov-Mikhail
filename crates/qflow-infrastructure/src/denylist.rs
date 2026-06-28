//! SQLite-адаптер списка отозванных токенов (порт [`TokenDenylist`]).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::TokenDenylist;
use sqlx::sqlite::SqlitePool;
use std::time::{SystemTime, UNIX_EPOCH};

/// Список отозванных токенов поверх таблицы `revoked_tokens`.
pub struct SqliteTokenDenylist {
    pool: SqlitePool,
}

impl SqliteTokenDenylist {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl TokenDenylist for SqliteTokenDenylist {
    async fn revoke(&self, jti: &str, expires_at: SystemTime) -> Result<(), AppError> {
        let exp = expires_at
            .duration_since(UNIX_EPOCH)
            .map_err(|e| AppError::Port(e.to_string()))?
            .as_secs() as i64;
        sqlx::query("INSERT OR IGNORE INTO revoked_tokens (jti, expires_at) VALUES (?, ?)")
            .bind(jti)
            .bind(exp)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn is_revoked(&self, jti: &str) -> Result<bool, AppError> {
        let row = sqlx::query("SELECT 1 FROM revoked_tokens WHERE jti = ?")
            .bind(jti)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use std::time::Duration;

    async fn denylist() -> (SqliteTokenDenylist, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        (SqliteTokenDenylist::new(pool), dir)
    }

    #[tokio::test]
    async fn revoked_token_is_reported_revoked() {
        let (denylist, _dir) = denylist().await;
        let exp = SystemTime::now() + Duration::from_secs(3600);
        denylist.revoke("jti-1", exp).await.unwrap();
        assert!(denylist.is_revoked("jti-1").await.unwrap());
    }

    #[tokio::test]
    async fn unknown_token_is_not_revoked() {
        let (denylist, _dir) = denylist().await;
        assert!(!denylist.is_revoked("jti-x").await.unwrap());
    }
}
