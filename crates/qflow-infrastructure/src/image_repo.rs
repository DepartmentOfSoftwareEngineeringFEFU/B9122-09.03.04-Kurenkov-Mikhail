//! SQLite-адаптер хранилища образов (порт [`ImageRepository`]).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::ImageRepository;
use qflow_domain::ids::{ContextHash, ImageId, TaskId};
use qflow_domain::image::{Image, ImageStatus};
use sqlx::sqlite::SqlitePool;
use sqlx::Row;
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Хранилище образов поверх таблиц `images` / `image_aliases`.
pub struct SqliteImageRepository {
    pool: SqlitePool,
}

impl SqliteImageRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn status_from(s: &str) -> ImageStatus {
    match s {
        "building" => ImageStatus::Building,
        "ready" => ImageStatus::Ready,
        "failed" => ImageStatus::Failed,
        _ => ImageStatus::Pending,
    }
}

fn epoch_to_time(v: Option<i64>) -> Option<SystemTime> {
    v.map(|s| UNIX_EPOCH + Duration::from_secs(s as u64))
}

fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn split_logs(raw: &str) -> Vec<String> {
    if raw.is_empty() {
        Vec::new()
    } else {
        raw.split('\n').map(str::to_string).collect()
    }
}

fn row_to_image(row: &sqlx::sqlite::SqliteRow) -> Image {
    Image {
        id: ImageId::new(row.get::<i64, _>("id")),
        uuid: row.get::<String, _>("uuid"),
        task_id: TaskId::new(row.get::<i64, _>("task_id")),
        task_image_number: row.get::<i64, _>("task_image_number"),
        profile_name: row.get::<String, _>("profile_name"),
        context_hash: ContextHash::new(row.get::<String, _>("context_hash")),
        image_ref: row.get::<Option<String>, _>("image_ref"),
        commit: row.get::<String, _>("commit_hash"),
        status: status_from(&row.get::<String, _>("status")),
        started_at: epoch_to_time(row.get::<Option<i64>, _>("started_at")),
        finished_at: epoch_to_time(row.get::<Option<i64>, _>("finished_at")),
    }
}

const COLS: &str = "id, uuid, task_id, task_image_number, profile_name, context_hash, \
     image_ref, commit_hash, status, started_at, finished_at";

#[async_trait]
impl ImageRepository for SqliteImageRepository {
    async fn find_by_key(
        &self,
        task: TaskId,
        profile: &str,
        context_hash: &ContextHash,
    ) -> Result<Option<Image>, AppError> {
        let sql = format!(
            "SELECT {COLS} FROM images \
             WHERE task_id = ? AND profile_name = ? AND context_hash = ?"
        );
        let row = sqlx::query(&sql)
            .bind(task.value())
            .bind(profile)
            .bind(context_hash.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.map(|r| row_to_image(&r)))
    }

    async fn create(
        &self,
        task: TaskId,
        profile: &str,
        context_hash: &ContextHash,
        commit: &str,
        image_ref: &str,
        containerfile: &str,
        args: &BTreeMap<String, String>,
    ) -> Result<Image, AppError> {
        let args_json = serde_json::to_string(args).map_err(|e| AppError::Port(e.to_string()))?;
        let uuid = uuid::Uuid::new_v4().to_string();
        // task_image_number — следующий номер в пределах задачи (см. runs, 0012).
        let result = sqlx::query(
            "INSERT INTO images \
             (uuid, task_id, task_image_number, profile_name, context_hash, image_ref, \
              commit_hash, status, containerfile, build_args, started_at) \
             VALUES (?, ?, \
              (SELECT COALESCE(MAX(task_image_number), 0) + 1 FROM images WHERE task_id = ?), \
              ?, ?, ?, ?, 'pending', ?, ?, ?) \
             RETURNING id, task_image_number",
        )
        .bind(&uuid)
        .bind(task.value())
        .bind(task.value())
        .bind(profile)
        .bind(context_hash.as_str())
        .bind(image_ref)
        .bind(commit)
        .bind(containerfile)
        .bind(args_json)
        .bind(now_epoch())
        .fetch_one(&self.pool)
        .await;
        match result {
            Ok(row) => Ok(Image {
                id: ImageId::new(row.get::<i64, _>("id")),
                uuid,
                task_id: task,
                task_image_number: row.get::<i64, _>("task_image_number"),
                profile_name: profile.to_string(),
                context_hash: context_hash.clone(),
                image_ref: Some(image_ref.to_string()),
                commit: commit.to_string(),
                status: ImageStatus::Pending,
                started_at: Some(SystemTime::now()),
                finished_at: None,
            }),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(AppError::Conflict(
                "образ с таким ключом контекста уже существует".into(),
            )),
            Err(e) => Err(AppError::Port(e.to_string())),
        }
    }

    async fn set_status(
        &self,
        id: ImageId,
        status: ImageStatus,
        image_ref: Option<&str>,
    ) -> Result<(), AppError> {
        let terminal = matches!(status, ImageStatus::Ready | ImageStatus::Failed);
        let finished = if terminal { Some(now_epoch()) } else { None };
        sqlx::query(
            "UPDATE images SET status = ?, \
             image_ref = COALESCE(?, image_ref), \
             finished_at = COALESCE(?, finished_at) WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(image_ref)
        .bind(finished)
        .bind(id.value())
        .execute(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn find(&self, id: ImageId) -> Result<Option<Image>, AppError> {
        let sql = format!("SELECT {COLS} FROM images WHERE id = ?");
        let row = sqlx::query(&sql)
            .bind(id.value())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.map(|r| row_to_image(&r)))
    }

    async fn list_by_task(&self, task: TaskId) -> Result<Vec<Image>, AppError> {
        let sql = format!("SELECT {COLS} FROM images WHERE task_id = ? ORDER BY id");
        let rows = sqlx::query(&sql)
            .bind(task.value())
            .fetch_all(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows.iter().map(row_to_image).collect())
    }

    async fn append_logs(&self, id: ImageId, lines: &[String]) -> Result<(), AppError> {
        if lines.is_empty() {
            return Ok(());
        }
        // Дописываем строки с разделителем, аккуратно соединяя с непустым журналом.
        let appended = lines.join("\n");
        sqlx::query(
            "UPDATE images SET logs = \
             CASE WHEN logs = '' THEN ? ELSE logs || char(10) || ? END WHERE id = ?",
        )
        .bind(&appended)
        .bind(&appended)
        .bind(id.value())
        .execute(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn logs(&self, id: ImageId) -> Result<Vec<String>, AppError> {
        let row = sqlx::query("SELECT logs FROM images WHERE id = ?")
            .bind(id.value())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row
            .map(|r| split_logs(&r.get::<String, _>("logs")))
            .unwrap_or_default())
    }

    async fn build_inputs(
        &self,
        id: ImageId,
    ) -> Result<Option<(String, BTreeMap<String, String>, String)>, AppError> {
        let row =
            sqlx::query("SELECT containerfile, build_args, image_ref FROM images WHERE id = ?")
                .bind(id.value())
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        let Some(row) = row else { return Ok(None) };
        let args: BTreeMap<String, String> =
            serde_json::from_str(&row.get::<String, _>("build_args"))
                .map_err(|e| AppError::Port(e.to_string()))?;
        let image_ref = row
            .get::<Option<String>, _>("image_ref")
            .unwrap_or_default();
        Ok(Some((
            row.get::<String, _>("containerfile"),
            args,
            image_ref,
        )))
    }

    async fn set_alias(&self, task: TaskId, name: &str, image: ImageId) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO image_aliases (task_id, name, image_id, is_system) \
             VALUES (?, ?, ?, 1) \
             ON CONFLICT (task_id, name) DO UPDATE SET image_id = excluded.image_id",
        )
        .bind(task.value())
        .bind(name)
        .bind(image.value())
        .execute(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn delete(&self, id: ImageId) -> Result<bool, AppError> {
        // image_aliases каскадно удаляются по FK; логи/входы — колонки строки.
        let res = sqlx::query("DELETE FROM images WHERE id = ?")
            .bind(id.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    async fn remove_alias(&self, task: TaskId, name: &str) -> Result<bool, AppError> {
        let res = sqlx::query("DELETE FROM image_aliases WHERE task_id = ? AND name = ?")
            .bind(task.value())
            .bind(name)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    async fn resolve_alias(&self, task: TaskId, name: &str) -> Result<Option<ImageId>, AppError> {
        let row = sqlx::query("SELECT image_id FROM image_aliases WHERE task_id = ? AND name = ?")
            .bind(task.value())
            .bind(name)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.map(|r| ImageId::new(r.get::<i64, _>("image_id"))))
    }

    async fn list_aliases(&self, task: TaskId) -> Result<Vec<(String, ImageId)>, AppError> {
        let rows =
            sqlx::query("SELECT name, image_id FROM image_aliases WHERE task_id = ? ORDER BY name")
                .bind(task.value())
                .fetch_all(&self.pool)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    r.get::<String, _>("name"),
                    ImageId::new(r.get::<i64, _>("image_id")),
                )
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    /// Заводит проект и задачу напрямую (минимум для FK), возвращает их id.
    async fn seed_task(pool: &SqlitePool) -> TaskId {
        sqlx::query("INSERT INTO projects (name) VALUES ('p')")
            .execute(pool)
            .await
            .unwrap();
        let row = sqlx::query(
            "INSERT INTO tasks (project_id, name, repo_id, commit_hash, build_json, run_json) \
             VALUES (1, 't', 1, 'c1', '{}', '{}') RETURNING id",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        TaskId::new(row.get::<i64, _>("id"))
    }

    async fn repo() -> (SqliteImageRepository, TaskId, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        let task = seed_task(&pool).await;
        (SqliteImageRepository::new(pool), task, dir)
    }

    fn args() -> BTreeMap<String, String> {
        BTreeMap::from([("BASE".to_string(), "py".to_string())])
    }

    #[tokio::test]
    async fn create_then_find_by_key() {
        let (repo, task, _d) = repo().await;
        let hash = ContextHash::new("h1");
        let created = repo
            .create(task, "release", &hash, "c1", "ref:1", "FROM x", &args())
            .await
            .unwrap();
        assert_eq!(created.status, ImageStatus::Pending);
        let found = repo
            .find_by_key(task, "release", &hash)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.id, created.id);
        assert_eq!(found.image_ref.as_deref(), Some("ref:1"));
    }

    #[tokio::test]
    async fn duplicate_key_conflicts() {
        let (repo, task, _d) = repo().await;
        let hash = ContextHash::new("h1");
        repo.create(task, "release", &hash, "c1", "ref:1", "FROM x", &args())
            .await
            .unwrap();
        let err = repo
            .create(task, "release", &hash, "c1", "ref:1", "FROM x", &args())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[tokio::test]
    async fn set_status_ready_records_ref_and_build_inputs_roundtrip() {
        let (repo, task, _d) = repo().await;
        let hash = ContextHash::new("h1");
        let img = repo
            .create(task, "release", &hash, "c1", "ref:1", "FROM x", &args())
            .await
            .unwrap();
        repo.set_status(img.id, ImageStatus::Building, None)
            .await
            .unwrap();
        repo.set_status(img.id, ImageStatus::Ready, Some("ref:final"))
            .await
            .unwrap();
        let got = repo.find(img.id).await.unwrap().unwrap();
        assert_eq!(got.status, ImageStatus::Ready);
        assert_eq!(got.image_ref.as_deref(), Some("ref:final"));
        assert!(got.finished_at.is_some());

        let (cf, a, _ref) = repo.build_inputs(img.id).await.unwrap().unwrap();
        assert_eq!(cf, "FROM x");
        assert_eq!(a, args());
    }

    #[tokio::test]
    async fn append_and_read_build_logs() {
        let (repo, task, _d) = repo().await;
        let hash = ContextHash::new("h1");
        let img = repo
            .create(task, "release", &hash, "c1", "ref:1", "FROM x", &args())
            .await
            .unwrap();
        assert!(repo.logs(img.id).await.unwrap().is_empty());
        repo.append_logs(img.id, &["шаг 1".to_string()])
            .await
            .unwrap();
        repo.append_logs(img.id, &["шаг 2".to_string(), "шаг 3".to_string()])
            .await
            .unwrap();
        assert_eq!(
            repo.logs(img.id).await.unwrap(),
            vec!["шаг 1", "шаг 2", "шаг 3"]
        );
    }

    #[tokio::test]
    async fn list_by_task_returns_images_in_order() {
        let (repo, task, _d) = repo().await;
        let a = repo
            .create(
                task,
                "release",
                &ContextHash::new("h1"),
                "c1",
                "r1",
                "FROM x",
                &args(),
            )
            .await
            .unwrap();
        let b = repo
            .create(
                task,
                "dev",
                &ContextHash::new("h2"),
                "c1",
                "r2",
                "FROM y",
                &args(),
            )
            .await
            .unwrap();
        let ids: Vec<_> = repo
            .list_by_task(task)
            .await
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids, vec![a.id, b.id]);
    }

    #[tokio::test]
    async fn alias_upsert_and_resolve() {
        let (repo, task, _d) = repo().await;
        let h1 = ContextHash::new("h1");
        let h2 = ContextHash::new("h2");
        let a = repo
            .create(task, "release", &h1, "c1", "ref:1", "FROM x", &args())
            .await
            .unwrap();
        let b = repo
            .create(task, "release", &h2, "c2", "ref:2", "FROM y", &args())
            .await
            .unwrap();
        repo.set_alias(task, "latest-release", a.id).await.unwrap();
        assert_eq!(
            repo.resolve_alias(task, "latest-release").await.unwrap(),
            Some(a.id)
        );
        // Переназначение алиаса на свежий образ.
        repo.set_alias(task, "latest-release", b.id).await.unwrap();
        assert_eq!(
            repo.resolve_alias(task, "latest-release").await.unwrap(),
            Some(b.id)
        );
    }

    #[tokio::test]
    async fn list_aliases_returns_task_aliases() {
        let (repo, task, _d) = repo().await;
        let a = repo
            .create(
                task,
                "release",
                &ContextHash::new("h1"),
                "c1",
                "r1",
                "FROM x",
                &args(),
            )
            .await
            .unwrap();
        let b = repo
            .create(
                task,
                "dev",
                &ContextHash::new("h2"),
                "c1",
                "r2",
                "FROM y",
                &args(),
            )
            .await
            .unwrap();
        assert!(repo.list_aliases(task).await.unwrap().is_empty());
        repo.set_alias(task, "latest-release", a.id).await.unwrap();
        repo.set_alias(task, "latest-dev", b.id).await.unwrap();
        assert_eq!(
            repo.list_aliases(task).await.unwrap(),
            vec![
                ("latest-dev".to_string(), b.id),
                ("latest-release".to_string(), a.id),
            ]
        );
    }

    #[tokio::test]
    async fn delete_removes_image_and_its_aliases() {
        let (repo, task, _d) = repo().await;
        let img = repo
            .create(
                task,
                "release",
                &ContextHash::new("h1"),
                "c1",
                "r1",
                "FROM x",
                &args(),
            )
            .await
            .unwrap();
        repo.set_alias(task, "latest-release", img.id)
            .await
            .unwrap();
        assert!(repo.delete(img.id).await.unwrap());
        assert!(repo.find(img.id).await.unwrap().is_none());
        assert!(repo.list_aliases(task).await.unwrap().is_empty());
        assert!(!repo.delete(img.id).await.unwrap());
    }

    #[tokio::test]
    async fn remove_alias_deletes_and_reports_existence() {
        let (repo, task, _d) = repo().await;
        let a = repo
            .create(
                task,
                "release",
                &ContextHash::new("h1"),
                "c1",
                "r1",
                "FROM x",
                &args(),
            )
            .await
            .unwrap();
        repo.set_alias(task, "latest-release", a.id).await.unwrap();
        // Существующий алиас удаляется и возвращает true.
        assert!(repo.remove_alias(task, "latest-release").await.unwrap());
        assert_eq!(
            repo.resolve_alias(task, "latest-release").await.unwrap(),
            None
        );
        // Повторное удаление — false.
        assert!(!repo.remove_alias(task, "latest-release").await.unwrap());
    }
}
