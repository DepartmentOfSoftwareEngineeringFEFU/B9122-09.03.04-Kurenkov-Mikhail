//! SQLite-адаптер хранилища репозиториев (порт [`RepoRepository`]).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::RepoRepository;
use qflow_domain::ids::{RepoId, UserId};
use qflow_domain::repository::{RepoStatus, Repository};
use sqlx::sqlite::SqlitePool;
use sqlx::Row;

/// Хранилище репозиториев поверх таблицы `repos`.
pub struct SqliteRepoRepository {
    pool: SqlitePool,
}

impl SqliteRepoRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn status_from_str(s: &str) -> RepoStatus {
    match s {
        "connected" => RepoStatus::Connected,
        _ => RepoStatus::Disconnected,
    }
}

fn row_to_repo(row: &sqlx::sqlite::SqliteRow) -> Repository {
    Repository {
        id: RepoId::new(row.get::<i64, _>("id")),
        owner: UserId::new(row.get::<i64, _>("user_id")),
        name: row.get::<String, _>("name"),
        root_path: row.get::<String, _>("root_path"),
        current_commit: row.get::<String, _>("current_commit"),
        status: status_from_str(&row.get::<String, _>("status")),
    }
}

#[async_trait]
impl RepoRepository for SqliteRepoRepository {
    async fn create(
        &self,
        owner: UserId,
        name: &str,
        root_path: &str,
        current_commit: &str,
    ) -> Result<Repository, AppError> {
        let result = sqlx::query(
            "INSERT INTO repos (user_id, name, root_path, current_commit, status) \
             VALUES (?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(owner.value())
        .bind(name)
        .bind(root_path)
        .bind(current_commit)
        .bind(RepoStatus::Disconnected.as_str())
        .fetch_one(&self.pool)
        .await;
        match result {
            Ok(row) => Ok(Repository {
                id: RepoId::new(row.get::<i64, _>("id")),
                owner,
                name: name.to_string(),
                root_path: root_path.to_string(),
                current_commit: current_commit.to_string(),
                status: RepoStatus::Disconnected,
            }),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(AppError::Conflict(
                format!("репозиторий '{name}' или путь '{root_path}' уже зарегистрирован"),
            )),
            Err(e) => Err(AppError::Port(e.to_string())),
        }
    }

    async fn list(&self, owner: UserId) -> Result<Vec<Repository>, AppError> {
        let rows = sqlx::query(
            "SELECT id, user_id, name, root_path, current_commit, status \
             FROM repos WHERE user_id = ? ORDER BY id",
        )
        .bind(owner.value())
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows.iter().map(row_to_repo).collect())
    }

    async fn find(&self, id: RepoId) -> Result<Option<Repository>, AppError> {
        let row = sqlx::query(
            "SELECT id, user_id, name, root_path, current_commit, status \
             FROM repos WHERE id = ?",
        )
        .bind(id.value())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.as_ref().map(row_to_repo))
    }

    async fn update_commit(&self, id: RepoId, commit: &str) -> Result<(), AppError> {
        sqlx::query("UPDATE repos SET current_commit = ? WHERE id = ?")
            .bind(commit)
            .bind(id.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn set_status(&self, id: RepoId, status: RepoStatus) -> Result<(), AppError> {
        sqlx::query("UPDATE repos SET status = ? WHERE id = ?")
            .bind(status.as_str())
            .bind(id.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    async fn repo() -> (SqliteRepoRepository, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        // Нужен пользователь-владелец (FK).
        sqlx::query("INSERT INTO users (username, password_hash) VALUES ('u1', 'h'), ('u2', 'h')")
            .execute(&pool)
            .await
            .unwrap();
        (SqliteRepoRepository::new(pool), dir)
    }

    #[tokio::test]
    async fn create_then_find_round_trip() {
        let (repo, _dir) = repo().await;
        let created = repo
            .create(UserId::new(1), "alpha", "/p", "c0")
            .await
            .unwrap();
        let found = repo.find(created.id).await.unwrap().unwrap();
        assert_eq!(found, created);
        assert_eq!(found.status, RepoStatus::Disconnected);
    }

    #[tokio::test]
    async fn duplicate_name_or_path_conflicts() {
        let (repo, _dir) = repo().await;
        repo.create(UserId::new(1), "alpha", "/p", "c0")
            .await
            .unwrap();
        assert!(matches!(
            repo.create(UserId::new(1), "alpha", "/q", "c0").await,
            Err(AppError::Conflict(_))
        ));
        assert!(matches!(
            repo.create(UserId::new(1), "beta", "/p", "c0").await,
            Err(AppError::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn lists_only_owners_repos() {
        let (repo, _dir) = repo().await;
        repo.create(UserId::new(1), "a", "/a", "c").await.unwrap();
        repo.create(UserId::new(2), "b", "/b", "c").await.unwrap();
        let mine = repo.list(UserId::new(1)).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].name, "a");
    }

    #[tokio::test]
    async fn update_commit_and_status() {
        let (repo, _dir) = repo().await;
        let created = repo.create(UserId::new(1), "a", "/a", "c0").await.unwrap();
        repo.update_commit(created.id, "c1").await.unwrap();
        repo.set_status(created.id, RepoStatus::Connected)
            .await
            .unwrap();
        let got = repo.find(created.id).await.unwrap().unwrap();
        assert_eq!(got.current_commit, "c1");
        assert_eq!(got.status, RepoStatus::Connected);
    }
}
