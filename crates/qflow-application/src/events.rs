//! Событийная шина приложения.
//!
//! Use-case'ы публикуют [`AppEvent`] через порт [`EventPublisher`] после
//! успешных изменений. Публикация — синхронная, fire-and-forget: подписчиков
//! может не быть, ошибка не возвращается вызывающему use-case'у.

use qflow_domain::artifact::{Artifact, ArtifactVersion};
use qflow_domain::ids::{ArtifactId, ImageId, RepoId, RunId};
use qflow_domain::image::Image;
use qflow_domain::repository::Repository;
use qflow_domain::run::Run;
use qflow_domain::task::Task;
use std::sync::Mutex;

/// Событие домена для трансляции подписчикам (WS `/events` и пр.).
#[derive(Debug, Clone)]
pub enum AppEvent {
    RunCreated(Run),
    RunChanged(Run),
    RunLogs {
        run_id: RunId,
        lines: Vec<String>,
    },
    ImageChanged(Image),
    ImageLogs {
        image_id: ImageId,
        lines: Vec<String>,
    },
    TaskRegistered(Task),
    TaskChanged(Task),
    ArtifactCreated(Artifact),
    VersionRegistered {
        artifact: ArtifactId,
        version: ArtifactVersion,
    },
    AliasChanged {
        artifact: ArtifactId,
        name: String,
    },
    RepoConnected(Repository),
    RepoDisconnected(RepoId),
}

impl AppEvent {
    /// Топики, в которые попадает событие.
    pub fn topics(&self) -> Vec<String> {
        match self {
            AppEvent::RunCreated(run) => vec![format!("task/{}", run.task_id.value())],
            AppEvent::RunChanged(run) => vec![
                format!("run/{}", run.id.value()),
                format!("task/{}", run.task_id.value()),
            ],
            AppEvent::RunLogs { run_id, .. } => vec![format!("run/{}", run_id.value())],
            AppEvent::ImageChanged(image) => vec![
                format!("task/{}", image.task_id.value()),
                format!("image/{}", image.id.value()),
            ],
            AppEvent::ImageLogs { image_id, .. } => vec![format!("image/{}", image_id.value())],
            AppEvent::TaskRegistered(task) => vec![format!("project/{}", task.project_id.value())],
            AppEvent::TaskChanged(task) => vec![
                format!("project/{}", task.project_id.value()),
                format!("task/{}", task.id.value()),
            ],
            AppEvent::ArtifactCreated(artifact) => {
                vec![format!("project/{}", artifact.project_id.value())]
            }
            AppEvent::VersionRegistered { artifact, .. } => {
                vec![format!("artifact/{}", artifact.value())]
            }
            AppEvent::AliasChanged { artifact, .. } => {
                vec![format!("artifact/{}", artifact.value())]
            }
            AppEvent::RepoConnected(_) => vec!["repos".to_string()],
            AppEvent::RepoDisconnected(_) => vec!["repos".to_string()],
        }
    }
}

/// Порт публикации событий приложения. Реализации не должны блокировать
/// вызывающий use-case и не должны возвращать ошибку.
pub trait EventPublisher: Send + Sync {
    fn publish(&self, event: AppEvent);
}

/// Коллектор событий для тестов use-case'ов.
#[derive(Default)]
pub struct InMemoryEventPublisher {
    pub events: Mutex<Vec<AppEvent>>,
}

impl EventPublisher for InMemoryEventPublisher {
    fn publish(&self, event: AppEvent) {
        self.events.lock().unwrap().push(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qflow_domain::artifact::VersionAlias;
    use qflow_domain::ids::{ProjectId, TaskId, UserId, VersionId};
    use qflow_domain::image::ImageStatus;
    use qflow_domain::manifest::Manifest;
    use qflow_domain::parameter::ParameterSchema;
    use qflow_domain::repository::RepoStatus;
    use qflow_domain::run::RunStatus;
    use qflow_domain::task::{BuildSpec, RunSpec, TaskConfig};
    use std::collections::BTreeMap;

    fn sample_run() -> Run {
        Run {
            id: RunId::new(1),
            uuid: "uuid-1".into(),
            task_id: TaskId::new(2),
            task_run_number: 1,
            image_id: None,
            profile_name: "default".to_string(),
            commit: "abc".to_string(),
            is_dirty: false,
            is_reproducible: true,
            initiator: None,
            status: RunStatus::Queued,
            parameters: BTreeMap::new(),
            labels: Vec::new(),
            started_at: None,
            finished_at: None,
        }
    }

    fn sample_image() -> Image {
        Image {
            id: ImageId::new(3),
            uuid: "img-uuid-3".into(),
            task_id: TaskId::new(2),
            task_image_number: 3,
            profile_name: "default".to_string(),
            context_hash: qflow_domain::ids::ContextHash::new("deadbeef"),
            image_ref: None,
            commit: "abc".to_string(),
            status: ImageStatus::Pending,
            started_at: None,
            finished_at: None,
        }
    }

    fn sample_task() -> Task {
        Task {
            id: TaskId::new(2),
            project_id: ProjectId::new(7),
            repo_id: RepoId::new(1),
            commit: "abc".to_string(),
            config_path: "qflow.yaml".to_string(),
            config: TaskConfig {
                name: "strategies/train".to_string(),
                description: None,
                build: BuildSpec::default(),
                run: RunSpec::default(),
                parameters: ParameterSchema::default(),
                profiles: Vec::new(),
                window: None,
            },
        }
    }

    fn sample_artifact() -> Artifact {
        Artifact {
            id: ArtifactId::new(5),
            project_id: ProjectId::new(7),
            name: "model".to_string(),
        }
    }

    fn sample_version() -> ArtifactVersion {
        ArtifactVersion {
            id: VersionId::new(9),
            artifact_id: ArtifactId::new(5),
            number: 1,
            manifest: Manifest::default(),
            metadata: BTreeMap::new(),
        }
    }

    fn sample_repo() -> Repository {
        Repository {
            id: RepoId::new(4),
            owner: UserId::new(1),
            name: "repo".to_string(),
            root_path: "/repo".to_string(),
            current_commit: "abc".to_string(),
            status: RepoStatus::Connected,
        }
    }

    #[test]
    fn run_created_topic_is_task() {
        let event = AppEvent::RunCreated(sample_run());
        assert_eq!(event.topics(), vec!["task/2".to_string()]);
    }

    #[test]
    fn run_changed_topics_are_run_and_task() {
        let event = AppEvent::RunChanged(sample_run());
        assert_eq!(
            event.topics(),
            vec!["run/1".to_string(), "task/2".to_string()]
        );
    }

    #[test]
    fn run_logs_topic_is_run() {
        let event = AppEvent::RunLogs {
            run_id: RunId::new(1),
            lines: vec!["log".to_string()],
        };
        assert_eq!(event.topics(), vec!["run/1".to_string()]);
    }

    #[test]
    fn image_changed_topics_are_task_and_image() {
        let event = AppEvent::ImageChanged(sample_image());
        assert_eq!(
            event.topics(),
            vec!["task/2".to_string(), "image/3".to_string()]
        );
    }

    #[test]
    fn image_logs_topic_is_image() {
        let event = AppEvent::ImageLogs {
            image_id: ImageId::new(3),
            lines: vec!["log".to_string()],
        };
        assert_eq!(event.topics(), vec!["image/3".to_string()]);
    }

    #[test]
    fn task_registered_topic_is_project() {
        let event = AppEvent::TaskRegistered(sample_task());
        assert_eq!(event.topics(), vec!["project/7".to_string()]);
    }

    #[test]
    fn task_changed_topics_are_project_and_task() {
        let event = AppEvent::TaskChanged(sample_task());
        assert_eq!(
            event.topics(),
            vec!["project/7".to_string(), "task/2".to_string()]
        );
    }

    #[test]
    fn artifact_created_topic_is_project() {
        let event = AppEvent::ArtifactCreated(sample_artifact());
        assert_eq!(event.topics(), vec!["project/7".to_string()]);
    }

    #[test]
    fn version_registered_topic_is_artifact() {
        let event = AppEvent::VersionRegistered {
            artifact: ArtifactId::new(5),
            version: sample_version(),
        };
        assert_eq!(event.topics(), vec!["artifact/5".to_string()]);
    }

    #[test]
    fn alias_changed_topic_is_artifact() {
        let event = AppEvent::AliasChanged {
            artifact: ArtifactId::new(5),
            name: VersionAlias {
                name: "latest".to_string(),
                number: 1,
                is_system: true,
            }
            .name,
        };
        assert_eq!(event.topics(), vec!["artifact/5".to_string()]);
    }

    #[test]
    fn repo_connected_topic_is_repos() {
        let event = AppEvent::RepoConnected(sample_repo());
        assert_eq!(event.topics(), vec!["repos".to_string()]);
    }

    #[test]
    fn repo_disconnected_topic_is_repos() {
        let event = AppEvent::RepoDisconnected(RepoId::new(4));
        assert_eq!(event.topics(), vec!["repos".to_string()]);
    }

    #[test]
    fn in_memory_publisher_collects_events() {
        let publisher = InMemoryEventPublisher::default();
        publisher.publish(AppEvent::RepoDisconnected(RepoId::new(4)));
        assert_eq!(publisher.events.lock().unwrap().len(), 1);
    }
}
