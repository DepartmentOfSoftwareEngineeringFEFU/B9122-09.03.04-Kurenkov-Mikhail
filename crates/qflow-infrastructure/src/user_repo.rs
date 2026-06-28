//! SQLite-адаптер хранилища пользователей (порт [`UserRepository`]).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::UserRepository;
use qflow_domain::ids::UserId;
use qflow_domain::user::User;
use sqlx::sqlite::SqlitePool;
use sqlx::Row;

/// Хранилище пользователей поверх таблицы `users`.
pub struct SqliteUserRepository {
    pool: SqlitePool,
}

impl SqliteUserRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl UserRepository for SqliteUserRepository {
    async fn create(&self, username: &str, password_hash: &str) -> Result<User, AppError> {
        let result =
            sqlx::query("INSERT INTO users (username, password_hash) VALUES (?, ?) RETURNING id")
                .bind(username)
                .bind(password_hash)
                .fetch_one(&self.pool)
                .await;
        match result {
            Ok(row) => Ok(User {
                id: UserId::new(row.get::<i64, _>("id")),
                username: username.to_string(),
                password_hash: password_hash.to_string(),
            }),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                Err(AppError::Conflict(format!("username '{username}' занят")))
            }
            Err(e) => Err(AppError::Port(e.to_string())),
        }
    }

    async fn find_by_username(&self, username: &str) -> Result<Option<User>, AppError> {
        let row = sqlx::query("SELECT id, username, password_hash FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.map(|row| User {
            id: UserId::new(row.get::<i64, _>("id")),
            username: row.get::<String, _>("username"),
            password_hash: row.get::<String, _>("password_hash"),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    async fn repo() -> (SqliteUserRepository, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        (SqliteUserRepository::new(pool), dir)
    }

    #[tokio::test]
    async fn create_then_find_round_trip() {
        let (repo, _dir) = repo().await;
        let created = repo.create("alice", "hash1").await.unwrap();
        assert_eq!(created.username, "alice");

        let found = repo.find_by_username("alice").await.unwrap().unwrap();
        assert_eq!(found, created);
    }

    #[tokio::test]
    async fn find_missing_returns_none() {
        let (repo, _dir) = repo().await;
        assert!(repo.find_by_username("ghost").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn duplicate_username_conflicts() {
        let (repo, _dir) = repo().await;
        repo.create("alice", "hash1").await.unwrap();
        let err = repo.create("alice", "hash2").await.unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }
}
