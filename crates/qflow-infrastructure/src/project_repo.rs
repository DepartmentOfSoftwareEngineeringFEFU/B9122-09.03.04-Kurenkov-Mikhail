//! SQLite-адаптер хранилища проектов (порт [`ProjectRepository`]).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::ProjectRepository;
use qflow_domain::ids::ProjectId;
use qflow_domain::project::Project;
use sqlx::sqlite::SqlitePool;
use sqlx::Row;

/// Хранилище проектов поверх таблицы `projects`.
pub struct SqliteProjectRepository {
    pool: SqlitePool,
}

impl SqliteProjectRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ProjectRepository for SqliteProjectRepository {
    async fn create(&self, name: &str) -> Result<Project, AppError> {
        let result = sqlx::query("INSERT INTO projects (name) VALUES (?) RETURNING id")
            .bind(name)
            .fetch_one(&self.pool)
            .await;
        match result {
            Ok(row) => Ok(Project {
                id: ProjectId::new(row.get::<i64, _>("id")),
                name: name.to_string(),
            }),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(AppError::Conflict(
                format!("проект '{name}' уже существует"),
            )),
            Err(e) => Err(AppError::Port(e.to_string())),
        }
    }

    async fn list(&self) -> Result<Vec<Project>, AppError> {
        let rows = sqlx::query("SELECT id, name FROM projects ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|row| Project {
                id: ProjectId::new(row.get::<i64, _>("id")),
                name: row.get::<String, _>("name"),
            })
            .collect())
    }

    async fn find(&self, id: ProjectId) -> Result<Option<Project>, AppError> {
        let row = sqlx::query("SELECT id, name FROM projects WHERE id = ?")
            .bind(id.value())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.map(|row| Project {
            id: ProjectId::new(row.get::<i64, _>("id")),
            name: row.get::<String, _>("name"),
        }))
    }

    async fn delete(&self, id: ProjectId) -> Result<bool, AppError> {
        let result = sqlx::query("DELETE FROM projects WHERE id = ?")
            .bind(id.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(result.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    async fn repo() -> (SqliteProjectRepository, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        (SqliteProjectRepository::new(pool), dir)
    }

    #[tokio::test]
    async fn create_then_find_round_trip() {
        let (repo, _dir) = repo().await;
        let created = repo.create("alpha").await.unwrap();
        let found = repo.find(created.id).await.unwrap().unwrap();
        assert_eq!(found, created);
    }

    #[tokio::test]
    async fn duplicate_name_conflicts() {
        let (repo, _dir) = repo().await;
        repo.create("alpha").await.unwrap();
        let err = repo.create("alpha").await.unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[tokio::test]
    async fn lists_created_projects() {
        let (repo, _dir) = repo().await;
        repo.create("alpha").await.unwrap();
        repo.create("beta").await.unwrap();
        let all = repo.list().await.unwrap();
        let names: Vec<_> = all.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["alpha", "beta"]);
    }

    #[tokio::test]
    async fn delete_existing_returns_true_and_removes() {
        let (repo, _dir) = repo().await;
        let created = repo.create("alpha").await.unwrap();
        assert!(repo.delete(created.id).await.unwrap());
        assert!(repo.find(created.id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn delete_missing_returns_false() {
        let (repo, _dir) = repo().await;
        assert!(!repo.delete(ProjectId::new(42)).await.unwrap());
    }
}
