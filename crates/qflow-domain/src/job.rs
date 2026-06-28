//! Задание планировщика — единица работы слоя исполнения (раздел 3.6).
//!
//! Очередь заданий персистентна (таблица в СУБД), узлы забирают задания
//! опросом (`claim`).

use crate::ids::{ImageId, JobId, NodeId, RunId};
use std::time::SystemTime;

/// Тип задания.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobType {
    Build,
    Run,
}

impl JobType {
    pub fn as_str(self) -> &'static str {
        match self {
            JobType::Build => "build",
            JobType::Run => "run",
        }
    }
}

/// Статус задания в очереди.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Assigned,
    Running,
    Done,
    Failed,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Queued => "queued",
            JobStatus::Assigned => "assigned",
            JobStatus::Running => "running",
            JobStatus::Done => "done",
            JobStatus::Failed => "failed",
        }
    }
}

/// Задание планировщика: тип, статус, узел-исполнитель, цель и требуемые метки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: JobId,
    pub job_type: JobType,
    pub status: JobStatus,
    pub node_id: Option<NodeId>,
    pub image_id: Option<ImageId>,
    /// Запуск, к которому привязано run-задание (`None` для build-задания).
    pub run_id: Option<RunId>,
    pub labels: Vec<String>,
    pub created_at: SystemTime,
}
