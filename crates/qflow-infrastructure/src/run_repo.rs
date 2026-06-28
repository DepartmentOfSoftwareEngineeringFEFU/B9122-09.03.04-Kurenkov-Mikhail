//! SQLite-адаптер хранилища запусков (порт [`RunRepository`]).
//!
//! Параметры хранятся JSON-объектом `{name: {type, value}}` (как `images.build_args`);
//! журнал исполнения — единым TEXT-полем (строки через `\n`).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::RunRepository;
use qflow_domain::ids::{ImageId, RunId, TaskId, UserId, VersionId};
use qflow_domain::parameter::ParamValue;
use qflow_domain::run::{Initiator, Run, RunStatus};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePool;
use sqlx::Row;
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Хранилище запусков поверх таблицы `runs`.
pub struct SqliteRunRepository {
    pool: SqlitePool,
}

impl SqliteRunRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn epoch_to_time(v: Option<i64>) -> Option<SystemTime> {
    v.map(|s| UNIX_EPOCH + Duration::from_secs(s as u64))
}

fn time_to_epoch(t: Option<SystemTime>) -> Option<i64> {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
}

fn status_from(s: &str) -> RunStatus {
    match s {
        "queued" => RunStatus::Queued,
        "running" => RunStatus::Running,
        "paused" => RunStatus::Paused,
        "succeeded" => RunStatus::Succeeded,
        "failed" => RunStatus::Failed,
        "cancelled" => RunStatus::Cancelled,
        _ => RunStatus::Created,
    }
}

fn params_to_json(params: &BTreeMap<String, ParamValue>) -> String {
    let map: serde_json::Map<String, Value> = params
        .iter()
        .map(|(name, value)| {
            let entry = match value {
                ParamValue::Int(i) => json!({ "type": "int", "value": i }),
                ParamValue::Float(f) => json!({ "type": "float", "value": f }),
                ParamValue::Bool(b) => json!({ "type": "bool", "value": b }),
                ParamValue::String(s) => json!({ "type": "string", "value": s }),
            };
            (name.clone(), entry)
        })
        .collect();
    Value::Object(map).to_string()
}

fn params_from_json(raw: &str) -> Result<BTreeMap<String, ParamValue>, AppError> {
    let value: Value = serde_json::from_str(raw).map_err(|e| AppError::Port(e.to_string()))?;
    let obj = value
        .as_object()
        .ok_or_else(|| AppError::Port("параметры запуска: ожидался объект".into()))?;
    let mut out = BTreeMap::new();
    for (name, entry) in obj {
        let ty = entry.get("type").and_then(Value::as_str).unwrap_or("");
        let v = entry.get("value");
        let parsed = match ty {
            "int" => ParamValue::Int(v.and_then(Value::as_i64).unwrap_or(0)),
            "float" => ParamValue::Float(v.and_then(Value::as_f64).unwrap_or(0.0)),
            "bool" => ParamValue::Bool(v.and_then(Value::as_bool).unwrap_or(false)),
            _ => ParamValue::String(v.and_then(Value::as_str).unwrap_or("").to_string()),
        };
        out.insert(name.clone(), parsed);
    }
    Ok(out)
}

fn split_logs(raw: &str) -> Vec<String> {
    if raw.is_empty() {
        Vec::new()
    } else {
        raw.split('\n').map(str::to_string).collect()
    }
}

fn row_to_run(row: &sqlx::sqlite::SqliteRow) -> Result<Run, AppError> {
    Ok(Run {
        id: RunId::new(row.get::<i64, _>("id")),
        uuid: row.get::<String, _>("uuid"),
        task_id: TaskId::new(row.get::<i64, _>("task_id")),
        task_run_number: row.get::<i64, _>("task_run_number"),
        image_id: row.get::<Option<i64>, _>("image_id").map(ImageId::new),
        profile_name: row.get::<String, _>("profile_name"),
        commit: row.get::<String, _>("commit_hash"),
        is_dirty: row.get::<i64, _>("is_dirty") != 0,
        is_reproducible: row.get::<i64, _>("is_reproducible") != 0,
        // Заполнен ровно один из двух столбцов инициатора (или ни одного).
        // Запуск-инициатор имеет приоритет, если по какой-то причине оба заданы.
        initiator: row
            .get::<Option<i64>, _>("initiator_run_id")
            .map(|r| Initiator::Run(RunId::new(r)))
            .or_else(|| {
                row.get::<Option<i64>, _>("initiator_user_id")
                    .map(|u| Initiator::User(UserId::new(u)))
            }),
        status: status_from(&row.get::<String, _>("status")),
        parameters: params_from_json(&row.get::<String, _>("parameters"))?,
        labels: serde_json::from_str(&row.get::<String, _>("labels"))
            .map_err(|e| AppError::Port(e.to_string()))?,
        started_at: epoch_to_time(row.get::<Option<i64>, _>("started_at")),
        finished_at: epoch_to_time(row.get::<Option<i64>, _>("finished_at")),
    })
}

const COLS: &str = "id, uuid, task_id, task_run_number, image_id, profile_name, commit_hash, \
     is_dirty, is_reproducible, initiator_run_id, initiator_user_id, status, parameters, labels, \
     started_at, finished_at";

#[async_trait]
impl RunRepository for SqliteRunRepository {
    #[allow(clippy::too_many_arguments)]
    async fn create(
        &self,
        task: TaskId,
        image_id: Option<ImageId>,
        profile: &str,
        commit: &str,
        is_dirty: bool,
        is_reproducible: bool,
        parameters: &BTreeMap<String, ParamValue>,
        labels: &[String],
        initiator: Option<Initiator>,
    ) -> Result<Run, AppError> {
        let params_json = params_to_json(parameters);
        let labels_json =
            serde_json::to_string(labels).map_err(|e| AppError::Port(e.to_string()))?;
        let uuid = uuid::Uuid::new_v4().to_string();
        // Инициатор раскладывается в два взаимоисключающих столбца.
        let initiator_run = initiator.and_then(Initiator::run_id).map(|r| r.value());
        let initiator_user = match initiator {
            Some(Initiator::User(u)) => Some(u.value()),
            _ => None,
        };
        // task_run_number — следующий номер в пределах задачи; вычисляется одним
        // INSERT … SELECT (SQLite — единственный писатель, операция атомарна).
        // Уникальный индекс (task_id, task_run_number) — страховка от гонок.
        let row = sqlx::query(
            "INSERT INTO runs \
             (uuid, task_id, task_run_number, image_id, profile_name, commit_hash, is_dirty, \
              is_reproducible, initiator_run_id, initiator_user_id, status, parameters, labels, logs) \
             VALUES (?, ?, \
              (SELECT COALESCE(MAX(task_run_number), 0) + 1 FROM runs WHERE task_id = ?), \
              ?, ?, ?, ?, ?, ?, ?, 'created', ?, ?, '') \
             RETURNING id, task_run_number",
        )
        .bind(&uuid)
        .bind(task.value())
        .bind(task.value())
        .bind(image_id.map(|i| i.value()))
        .bind(profile)
        .bind(commit)
        .bind(is_dirty as i64)
        .bind(is_reproducible as i64)
        .bind(initiator_run)
        .bind(initiator_user)
        .bind(params_json)
        .bind(labels_json)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(Run {
            id: RunId::new(row.get::<i64, _>("id")),
            uuid,
            task_id: task,
            task_run_number: row.get::<i64, _>("task_run_number"),
            image_id,
            profile_name: profile.to_string(),
            commit: commit.to_string(),
            is_dirty,
            is_reproducible,
            initiator,
            status: RunStatus::Created,
            parameters: parameters.clone(),
            labels: labels.to_vec(),
            started_at: None,
            finished_at: None,
        })
    }

    async fn add_output(&self, run: RunId, version: VersionId) -> Result<(), AppError> {
        sqlx::query("INSERT OR IGNORE INTO run_outputs (run_id, version_id) VALUES (?, ?)")
            .bind(run.value())
            .bind(version.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn list_outputs(&self, run: RunId) -> Result<Vec<VersionId>, AppError> {
        let rows =
            sqlx::query("SELECT version_id FROM run_outputs WHERE run_id = ? ORDER BY version_id")
                .bind(run.value())
                .fetch_all(&self.pool)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| VersionId::new(r.get::<i64, _>("version_id")))
            .collect())
    }

    async fn add_input(&self, run: RunId, version: VersionId) -> Result<(), AppError> {
        sqlx::query("INSERT OR IGNORE INTO run_inputs (run_id, version_id) VALUES (?, ?)")
            .bind(run.value())
            .bind(version.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn list_inputs(&self, run: RunId) -> Result<Vec<VersionId>, AppError> {
        let rows =
            sqlx::query("SELECT version_id FROM run_inputs WHERE run_id = ? ORDER BY version_id")
                .bind(run.value())
                .fetch_all(&self.pool)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| VersionId::new(r.get::<i64, _>("version_id")))
            .collect())
    }

    async fn find(&self, id: RunId) -> Result<Option<Run>, AppError> {
        let sql = format!("SELECT {COLS} FROM runs WHERE id = ?");
        let row = sqlx::query(&sql)
            .bind(id.value())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        row.as_ref().map(row_to_run).transpose()
    }

    async fn list_by_task(&self, task: TaskId) -> Result<Vec<Run>, AppError> {
        let sql = format!("SELECT {COLS} FROM runs WHERE task_id = ? ORDER BY id");
        let rows = sqlx::query(&sql)
            .bind(task.value())
            .fetch_all(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        rows.iter().map(row_to_run).collect()
    }

    async fn set_status(
        &self,
        id: RunId,
        status: RunStatus,
        started_at: Option<SystemTime>,
        finished_at: Option<SystemTime>,
    ) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE runs SET status = ?, \
             started_at = COALESCE(started_at, ?), \
             finished_at = COALESCE(?, finished_at) WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(time_to_epoch(started_at))
        .bind(time_to_epoch(finished_at))
        .bind(id.value())
        .execute(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn append_logs(&self, id: RunId, lines: &[String]) -> Result<(), AppError> {
        if lines.is_empty() {
            return Ok(());
        }
        // Дописываем строки с разделителем, аккуратно соединяя с непустым журналом.
        let appended = lines.join("\n");
        sqlx::query(
            "UPDATE runs SET logs = \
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

    async fn logs(&self, id: RunId) -> Result<Vec<String>, AppError> {
        let row = sqlx::query("SELECT logs FROM runs WHERE id = ?")
            .bind(id.value())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row
            .map(|r| split_logs(&r.get::<String, _>("logs")))
            .unwrap_or_default())
    }

    async fn pending_for_image(&self, image_id: ImageId) -> Result<Vec<Run>, AppError> {
        let sql = format!(
            "SELECT {COLS} FROM runs WHERE image_id = ? AND status = 'created' ORDER BY id"
        );
        let rows = sqlx::query(&sql)
            .bind(image_id.value())
            .fetch_all(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        rows.iter().map(row_to_run).collect()
    }

    async fn delete(&self, id: RunId) -> Result<bool, AppError> {
        let affected = sqlx::query("DELETE FROM runs WHERE id = ?")
            .bind(id.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?
            .rows_affected();
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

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

    async fn repo() -> (SqliteRunRepository, TaskId, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        let task = seed_task(&pool).await;
        (SqliteRunRepository::new(pool), task, dir)
    }

    fn params() -> BTreeMap<String, ParamValue> {
        BTreeMap::from([
            ("epochs".to_string(), ParamValue::Int(50)),
            ("lr".to_string(), ParamValue::Float(0.01)),
            ("use_gpu".to_string(), ParamValue::Bool(true)),
        ])
    }

    #[tokio::test]
    async fn create_find_roundtrips_params_and_labels() {
        let (repo, task, _d) = repo().await;
        let created = repo
            .create(
                task,
                Some(ImageId::new(3)),
                "release",
                "c1",
                false,
                true,
                &params(),
                &["cpu".to_string()],
                None,
            )
            .await
            .unwrap();
        assert_eq!(created.status, RunStatus::Created);

        let found = repo.find(created.id).await.unwrap().unwrap();
        assert_eq!(found.image_id, Some(ImageId::new(3)));
        assert_eq!(found.parameters, params());
        assert_eq!(found.labels, vec!["cpu".to_string()]);
        assert!(found.is_reproducible);
    }

    #[tokio::test]
    async fn set_status_records_timestamps() {
        let (repo, task, _d) = repo().await;
        let run = repo
            .create(
                task,
                None,
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        repo.set_status(run.id, RunStatus::Queued, None, None)
            .await
            .unwrap();
        repo.set_status(run.id, RunStatus::Running, Some(SystemTime::now()), None)
            .await
            .unwrap();
        repo.set_status(run.id, RunStatus::Succeeded, None, Some(SystemTime::now()))
            .await
            .unwrap();
        let got = repo.find(run.id).await.unwrap().unwrap();
        assert_eq!(got.status, RunStatus::Succeeded);
        assert!(got.started_at.is_some());
        assert!(got.finished_at.is_some());
    }

    #[tokio::test]
    async fn started_at_is_first_write_wins() {
        let (repo, task, _d) = repo().await;
        let run = repo
            .create(
                task,
                None,
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        // t1 is a fixed past time; t2 is current time — they differ by many seconds
        // so even after DB truncation to whole seconds they remain distinct.
        let t1 = UNIX_EPOCH + Duration::from_secs(1_000_000_000); // year 2001
        let t2 = SystemTime::now(); // year 2026
        repo.set_status(run.id, RunStatus::Running, Some(t1), None)
            .await
            .unwrap();
        repo.set_status(run.id, RunStatus::Running, Some(t2), None)
            .await
            .unwrap();
        let got = repo.find(run.id).await.unwrap().unwrap();
        // first-write-wins: t1 (2001 epoch) must be stored, not t2 (now).
        // t1 is already a whole-second boundary, so DB round-trip is lossless.
        assert_eq!(
            got.started_at,
            Some(t1),
            "started_at should be t1 (first write), second write must not overwrite"
        );
    }

    #[tokio::test]
    async fn append_and_read_logs() {
        let (repo, task, _d) = repo().await;
        let run = repo
            .create(
                task,
                None,
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        repo.append_logs(run.id, &["строка 1".to_string()])
            .await
            .unwrap();
        repo.append_logs(run.id, &["строка 2".to_string(), "строка 3".to_string()])
            .await
            .unwrap();
        assert_eq!(
            repo.logs(run.id).await.unwrap(),
            vec!["строка 1", "строка 2", "строка 3"]
        );
    }

    #[tokio::test]
    async fn pending_for_image_filters_created_only() {
        let (repo, task, _d) = repo().await;
        let waiting = repo
            .create(
                task,
                Some(ImageId::new(9)),
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        let other = repo
            .create(
                task,
                Some(ImageId::new(9)),
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        repo.set_status(other.id, RunStatus::Queued, None, None)
            .await
            .unwrap();

        let pending = repo.pending_for_image(ImageId::new(9)).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, waiting.id);
    }

    #[tokio::test]
    async fn create_persists_run_initiator() {
        let (repo, task, _d) = repo().await;
        let parent = repo
            .create(
                task,
                None,
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        let child = repo
            .create(
                task,
                None,
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                Some(Initiator::Run(parent.id)),
            )
            .await
            .unwrap();
        assert_eq!(child.initiator, Some(Initiator::Run(parent.id)));
        let found = repo.find(child.id).await.unwrap().unwrap();
        assert_eq!(found.initiator, Some(Initiator::Run(parent.id)));
    }

    #[tokio::test]
    async fn create_persists_user_initiator() {
        let (repo, task, _d) = repo().await;
        // Пользователь должен существовать: FK отсутствует, но проверяем round-trip.
        sqlx::query("INSERT INTO users (username, password_hash) VALUES ('alice', 'x')")
            .execute(&repo.pool)
            .await
            .unwrap();
        let run = repo
            .create(
                task,
                None,
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                Some(Initiator::User(UserId::new(1))),
            )
            .await
            .unwrap();
        assert_eq!(run.initiator, Some(Initiator::User(UserId::new(1))));
        let found = repo.find(run.id).await.unwrap().unwrap();
        assert_eq!(found.initiator, Some(Initiator::User(UserId::new(1))));
    }

    #[tokio::test]
    async fn add_and_list_run_outputs() {
        let (repo, task, _d) = repo().await;
        let run = repo
            .create(
                task,
                None,
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        // Артефакт + две версии для ссылок run_outputs.
        sqlx::query("INSERT INTO artifacts (project_id, name) VALUES (1, 'model')")
            .execute(&repo.pool)
            .await
            .unwrap();
        for n in 1..=2 {
            sqlx::query(
                "INSERT INTO artifact_versions (artifact_id, number, created_at) \
                 VALUES (1, ?, '2026-01-01')",
            )
            .bind(n)
            .execute(&repo.pool)
            .await
            .unwrap();
        }
        repo.add_output(run.id, VersionId::new(2)).await.unwrap();
        repo.add_output(run.id, VersionId::new(1)).await.unwrap();
        // Идемпотентность (PRIMARY KEY).
        repo.add_output(run.id, VersionId::new(1)).await.unwrap();
        assert_eq!(
            repo.list_outputs(run.id).await.unwrap(),
            vec![VersionId::new(1), VersionId::new(2)]
        );
    }

    #[tokio::test]
    async fn add_and_list_run_inputs() {
        let (repo, task, _d) = repo().await;
        let run = repo
            .create(
                task,
                None,
                "release",
                "c1",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        // Артефакт + две версии для ссылок run_inputs.
        sqlx::query("INSERT INTO artifacts (project_id, name) VALUES (1, 'dataset')")
            .execute(&repo.pool)
            .await
            .unwrap();
        for n in 1..=2 {
            sqlx::query(
                "INSERT INTO artifact_versions (artifact_id, number, created_at) \
                 VALUES (1, ?, '2026-01-01')",
            )
            .bind(n)
            .execute(&repo.pool)
            .await
            .unwrap();
        }
        repo.add_input(run.id, VersionId::new(2)).await.unwrap();
        repo.add_input(run.id, VersionId::new(1)).await.unwrap();
        // Идемпотентность (PRIMARY KEY).
        repo.add_input(run.id, VersionId::new(1)).await.unwrap();
        assert_eq!(
            repo.list_inputs(run.id).await.unwrap(),
            vec![VersionId::new(1), VersionId::new(2)]
        );
    }

    #[tokio::test]
    async fn delete_removes_run() {
        let (repo, task_id, _dir) = repo().await;
        let run = repo
            .create(
                task_id,
                None,
                "dev",
                "abc",
                false,
                true,
                &BTreeMap::new(),
                &[],
                None,
            )
            .await
            .unwrap();
        assert!(repo.delete(run.id).await.unwrap());
        assert!(repo.find(run.id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn delete_missing_returns_false() {
        let (repo, _task_id, _dir) = repo().await;
        assert!(!repo.delete(RunId::new(999)).await.unwrap());
    }
}
