//! SQLite-адаптер очереди заданий (порт [`JobQueue`]).
//!
//! `claim` атомарен (транзакция): выбирается старейшее `Queued`-задание, чьи
//! метки ⊆ меток узла, и переводится в `Assigned` за этим узлом. Фильтр
//! подмножества меток вычисляется в коде внутри транзакции (метки — JSON-массив).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::JobQueue;
use qflow_domain::ids::{ImageId, JobId, NodeId, RunId};
use qflow_domain::job::{Job, JobStatus, JobType};
use sqlx::sqlite::SqlitePool;
use sqlx::Row;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Очередь заданий поверх таблицы `jobs`.
pub struct SqliteJobQueue {
    pool: SqlitePool,
}

impl SqliteJobQueue {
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

fn type_from(s: &str) -> JobType {
    match s {
        "run" => JobType::Run,
        _ => JobType::Build,
    }
}

fn status_from(s: &str) -> JobStatus {
    match s {
        "assigned" => JobStatus::Assigned,
        "running" => JobStatus::Running,
        "done" => JobStatus::Done,
        "failed" => JobStatus::Failed,
        _ => JobStatus::Queued,
    }
}

fn parse_labels(raw: &str) -> Result<Vec<String>, AppError> {
    serde_json::from_str(raw).map_err(|e| AppError::Port(e.to_string()))
}

fn row_to_job(row: &sqlx::sqlite::SqliteRow) -> Result<Job, AppError> {
    Ok(Job {
        id: JobId::new(row.get::<i64, _>("id")),
        job_type: type_from(&row.get::<String, _>("type")),
        status: status_from(&row.get::<String, _>("status")),
        node_id: row.get::<Option<i64>, _>("node_id").map(NodeId::new),
        image_id: row.get::<Option<i64>, _>("image_id").map(ImageId::new),
        run_id: row.get::<Option<i64>, _>("run_id").map(RunId::new),
        labels: parse_labels(&row.get::<String, _>("labels"))?,
        created_at: UNIX_EPOCH + Duration::from_secs(row.get::<i64, _>("created_at") as u64),
    })
}

const COLS: &str = "id, type, status, node_id, image_id, run_id, labels, created_at";

#[async_trait]
impl JobQueue for SqliteJobQueue {
    async fn enqueue(
        &self,
        job_type: JobType,
        image_id: Option<ImageId>,
        run_id: Option<RunId>,
        labels: &[String],
    ) -> Result<Job, AppError> {
        let labels_json =
            serde_json::to_string(labels).map_err(|e| AppError::Port(e.to_string()))?;
        let created = now_epoch();
        let row = sqlx::query(
            "INSERT INTO jobs (type, status, node_id, image_id, run_id, labels, created_at) \
             VALUES (?, 'queued', NULL, ?, ?, ?, ?) RETURNING id",
        )
        .bind(job_type.as_str())
        .bind(image_id.map(|i| i.value()))
        .bind(run_id.map(|r| r.value()))
        .bind(labels_json)
        .bind(created)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(Job {
            id: JobId::new(row.get::<i64, _>("id")),
            job_type,
            status: JobStatus::Queued,
            node_id: None,
            image_id,
            run_id,
            labels: labels.to_vec(),
            created_at: UNIX_EPOCH + Duration::from_secs(created as u64),
        })
    }

    async fn claim(&self, node: NodeId, labels: &[String]) -> Result<Option<Job>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        let sql =
            format!("SELECT {COLS} FROM jobs WHERE status = 'queued' ORDER BY created_at, id");
        let rows = sqlx::query(&sql)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        let mut chosen: Option<Job> = None;
        for row in &rows {
            let job = row_to_job(row)?;
            if job.labels.iter().all(|l| labels.contains(l)) {
                chosen = Some(job);
                break;
            }
        }
        let Some(mut job) = chosen else {
            return Ok(None);
        };

        sqlx::query("UPDATE jobs SET status = 'assigned', node_id = ? WHERE id = ?")
            .bind(node.value())
            .bind(job.id.value())
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        job.status = JobStatus::Assigned;
        job.node_id = Some(node);
        Ok(Some(job))
    }

    async fn update(&self, id: JobId, status: JobStatus) -> Result<(), AppError> {
        sqlx::query("UPDATE jobs SET status = ? WHERE id = ?")
            .bind(status.as_str())
            .bind(id.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn find(&self, id: JobId) -> Result<Option<Job>, AppError> {
        let sql = format!("SELECT {COLS} FROM jobs WHERE id = ?");
        let row = sqlx::query(&sql)
            .bind(id.value())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        row.as_ref().map(row_to_job).transpose()
    }

    async fn requeue_assigned_to(&self, nodes: &[NodeId]) -> Result<u64, AppError> {
        if nodes.is_empty() {
            return Ok(0);
        }
        let placeholders = vec!["?"; nodes.len()].join(",");
        let sql = format!(
            "UPDATE jobs SET status = 'queued', node_id = NULL \
             WHERE status IN ('assigned', 'running') AND node_id IN ({placeholders})"
        );
        let mut query = sqlx::query(&sql);
        for n in nodes {
            query = query.bind(n.value());
        }
        let result = query
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(result.rows_affected())
    }

    async fn find_active_by_image(&self, image: ImageId) -> Result<Option<Job>, AppError> {
        let sql = format!(
            "SELECT {COLS} FROM jobs WHERE image_id = ? \
             AND status IN ('queued', 'assigned', 'running') ORDER BY id LIMIT 1"
        );
        let row = sqlx::query(&sql)
            .bind(image.value())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        row.as_ref().map(row_to_job).transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    async fn queue() -> (SqliteJobQueue, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        (SqliteJobQueue::new(pool), dir)
    }

    #[tokio::test]
    async fn claim_picks_oldest_matching_labels() {
        let (q, _d) = queue().await;
        q.enqueue(
            JobType::Build,
            Some(ImageId::new(1)),
            None,
            &["gpu".to_string()],
        )
        .await
        .unwrap();
        let cpu = q
            .enqueue(
                JobType::Build,
                Some(ImageId::new(2)),
                None,
                &["cpu".to_string()],
            )
            .await
            .unwrap();

        let node = NodeId::new(5);
        let claimed = q
            .claim(node, &["cpu".to_string()])
            .await
            .unwrap()
            .expect("cpu-задание");
        assert_eq!(claimed.id, cpu.id);
        assert_eq!(claimed.status, JobStatus::Assigned);
        assert_eq!(claimed.node_id, Some(node));
        // gpu-задание не выдаётся cpu-узлу.
        assert!(q.claim(node, &["cpu".to_string()]).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn claim_twice_does_not_double_assign() {
        let (q, _d) = queue().await;
        let job = q
            .enqueue(JobType::Build, Some(ImageId::new(1)), None, &[])
            .await
            .unwrap();
        let first = q.claim(NodeId::new(1), &[]).await.unwrap();
        let second = q.claim(NodeId::new(2), &[]).await.unwrap();
        assert_eq!(first.unwrap().id, job.id);
        assert!(second.is_none());
    }

    #[tokio::test]
    async fn requeue_returns_jobs_of_given_nodes() {
        let (q, _d) = queue().await;
        q.enqueue(JobType::Build, Some(ImageId::new(1)), None, &[])
            .await
            .unwrap();
        let node = NodeId::new(7);
        let claimed = q.claim(node, &[]).await.unwrap().unwrap();
        let n = q.requeue_assigned_to(&[node]).await.unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            q.find(claimed.id).await.unwrap().unwrap().status,
            JobStatus::Queued
        );
    }

    #[tokio::test]
    async fn update_changes_status() {
        let (q, _d) = queue().await;
        let job = q
            .enqueue(JobType::Build, Some(ImageId::new(1)), None, &[])
            .await
            .unwrap();
        q.update(job.id, JobStatus::Done).await.unwrap();
        assert_eq!(
            q.find(job.id).await.unwrap().unwrap().status,
            JobStatus::Done
        );
    }

    #[tokio::test]
    async fn find_active_by_image_returns_queued_or_assigned_job() {
        let (q, _d) = queue().await;
        assert!(q
            .find_active_by_image(ImageId::new(1))
            .await
            .unwrap()
            .is_none());

        let job = q
            .enqueue(JobType::Build, Some(ImageId::new(1)), None, &[])
            .await
            .unwrap();
        let found = q
            .find_active_by_image(ImageId::new(1))
            .await
            .unwrap()
            .expect("задание в очереди");
        assert_eq!(found.id, job.id);

        q.update(job.id, JobStatus::Done).await.unwrap();
        assert!(q
            .find_active_by_image(ImageId::new(1))
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn enqueue_run_job_round_trips_run_id() {
        let (q, _d) = queue().await;
        let job = q
            .enqueue(JobType::Run, None, Some(RunId::new(42)), &[])
            .await
            .unwrap();
        let found = q.find(job.id).await.unwrap().unwrap();
        assert_eq!(found.job_type, JobType::Run);
        assert_eq!(found.run_id, Some(RunId::new(42)));
        assert_eq!(found.image_id, None);
    }
}
