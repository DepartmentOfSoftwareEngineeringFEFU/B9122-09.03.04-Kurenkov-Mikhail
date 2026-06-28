//! Use-case'ы задач: регистрация по `qflow.yaml`, получение, список.
//!
//! `RegisterTask` читает файл конфигурации из рабочего дерева через порт
//! [`RepoGateway`], парсит его ([`crate::config_parse`]), валидирует доменные
//! инварианты и сохраняет через [`TaskRepository`]. Provenance задачи —
//! `repo.current_commit` (обновляется CLI на каждом Sync). Зависит только от
//! портов и домена.

use crate::config_parse::parse_task_config;
use crate::error::AppError;
use crate::events::{AppEvent, EventPublisher};
use crate::ports::{ImageRepository, RepoGateway, RepoRepository, RunRepository, TaskRepository};
use qflow_domain::ids::{ProjectId, RepoId, TaskId};
use qflow_domain::task::Task;
use std::sync::Arc;

/// Регистрация задачи из `qflow.yaml` рабочего дерева подключённого репозитория.
pub struct RegisterTask {
    tasks: Arc<dyn TaskRepository>,
    repos: Arc<dyn RepoRepository>,
    gateway: Arc<dyn RepoGateway>,
    events: Arc<dyn EventPublisher>,
}

impl RegisterTask {
    pub fn new(
        tasks: Arc<dyn TaskRepository>,
        repos: Arc<dyn RepoRepository>,
        gateway: Arc<dyn RepoGateway>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            tasks,
            repos,
            gateway,
            events,
        }
    }

    pub async fn execute(
        &self,
        project: ProjectId,
        repo: RepoId,
        config_path: &str,
    ) -> Result<Task, AppError> {
        let content = self
            .gateway
            .file_in_workdir(repo, config_path)
            .await?
            .ok_or_else(|| {
                AppError::InvalidConfig(format!("файл '{config_path}' не найден в рабочем дереве"))
            })?;

        let config = parse_task_config(&content)?;
        config.validate()?;

        // Provenance: текущий коммит репозитория на момент регистрации.
        let repository = self
            .repos
            .find(repo)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("репозиторий {}", repo.value())))?;

        let task = self
            .tasks
            .create(
                project,
                repo,
                &repository.current_commit,
                config_path,
                &config,
            )
            .await?;
        self.events.publish(AppEvent::TaskRegistered(task.clone()));
        Ok(task)
    }
}

/// Получение задачи по идентификатору (отсутствует → [`AppError::NotFound`]).
///
/// Перед возвратом перечитывает `qflow.yaml` из рабочего дерева репозитория
/// (`task.config_path`). Если файла нет, либо парсинг/валидация не прошли —
/// тихо возвращает сохранённую задачу как есть (прототип, не валим запрос).
/// Если распарсенный конфиг отличается от сохранённого — обновляет задачу
/// (`TaskRepository::update`) и публикует [`AppEvent::TaskChanged`].
///
/// ЧИСТОЕ ЧТЕНИЕ из [`TaskRepository`] — без обращения к рабочему дереву.
/// Свежесть конфига обеспечивает [`ResyncRepoTasks`] по `Sync` от CLI
/// (наблюдатель рабочего дерева), а не этот горячий путь чтения: иначе каждое
/// открытие задачи платило бы синхронным раунд-трипом к сессии CLI (до таймаута
/// при зависшей сессии).
pub struct GetTask {
    tasks: Arc<dyn TaskRepository>,
}

impl GetTask {
    pub fn new(tasks: Arc<dyn TaskRepository>) -> Self {
        Self { tasks }
    }

    pub async fn execute(&self, id: TaskId) -> Result<Task, AppError> {
        self.tasks
            .find(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("задача {}", id.value())))
    }
}

/// Список задач проекта.
pub struct ListTasks {
    tasks: Arc<dyn TaskRepository>,
}

impl ListTasks {
    pub fn new(tasks: Arc<dyn TaskRepository>) -> Self {
        Self { tasks }
    }

    pub async fn execute(&self, project: ProjectId) -> Result<Vec<Task>, AppError> {
        self.tasks.list_by_project(project).await
    }
}

/// Пересинхронизация конфигов всех задач репозитория. Вызывается по `Sync` от
/// CLI при изменении рабочего дерева. Перечитывает `qflow.yaml` каждой задачи из
/// рабочего дерева и публикует [`AppEvent::TaskChanged`] только при фактическом
/// изменении конфига — поэтому повторные `Sync` без изменений не порождают
/// событий. Это ЕДИНСТВЕННЫЙ путь, читающий рабочее дерево (горячий путь чтения
/// [`GetTask`] от него освобождён).
pub struct ResyncRepoTasks {
    tasks: Arc<dyn TaskRepository>,
    repos: Arc<dyn RepoRepository>,
    gateway: Arc<dyn RepoGateway>,
    events: Arc<dyn EventPublisher>,
}

impl ResyncRepoTasks {
    pub fn new(
        tasks: Arc<dyn TaskRepository>,
        repos: Arc<dyn RepoRepository>,
        gateway: Arc<dyn RepoGateway>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            tasks,
            repos,
            gateway,
            events,
        }
    }

    pub async fn execute(&self, repo: RepoId) -> Result<(), AppError> {
        for task in self.tasks.list_by_repo(repo).await? {
            // Сбой одной задачи не должен срывать пересинхронизацию остальных.
            let _ = self.resync_one(task).await;
        }
        Ok(())
    }

    /// Перечитывает конфиг одной задачи; при фактическом изменении обновляет
    /// хранилище и публикует [`AppEvent::TaskChanged`].
    async fn resync_one(&self, task: Task) -> Result<(), AppError> {
        let content = match self
            .gateway
            .file_in_workdir(task.repo_id, &task.config_path)
            .await
        {
            Ok(Some(content)) => content,
            _ => return Ok(()),
        };

        let new_config = match parse_task_config(&content).and_then(|config| {
            config.validate()?;
            Ok(config)
        }) {
            Ok(config) => config,
            Err(_) => return Ok(()),
        };

        if new_config == task.config {
            return Ok(());
        }

        let repository =
            self.repos.find(task.repo_id).await?.ok_or_else(|| {
                AppError::NotFound(format!("репозиторий {}", task.repo_id.value()))
            })?;

        let updated = self
            .tasks
            .update(task.id, &repository.current_commit, &new_config)
            .await?;
        self.events.publish(AppEvent::TaskChanged(updated));
        Ok(())
    }
}

/// Удаляет задачу, если у неё нет образов и запусков (иначе — `Conflict`).
pub struct DeleteTask {
    tasks: Arc<dyn TaskRepository>,
    images: Arc<dyn ImageRepository>,
    runs: Arc<dyn RunRepository>,
}

impl DeleteTask {
    pub fn new(
        tasks: Arc<dyn TaskRepository>,
        images: Arc<dyn ImageRepository>,
        runs: Arc<dyn RunRepository>,
    ) -> Self {
        Self {
            tasks,
            images,
            runs,
        }
    }

    pub async fn execute(&self, id: TaskId) -> Result<(), AppError> {
        if self.tasks.find(id).await?.is_none() {
            return Err(AppError::NotFound(format!("задача {}", id.value())));
        }
        if !self.images.list_by_task(id).await?.is_empty() {
            return Err(AppError::Conflict(format!(
                "у задачи {} есть образы",
                id.value()
            )));
        }
        if !self.runs.list_by_task(id).await?.is_empty() {
            return Err(AppError::Conflict(format!(
                "у задачи {} есть запуски",
                id.value()
            )));
        }
        self.tasks.delete(id).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::InMemoryEventPublisher;
    use async_trait::async_trait;
    use qflow_domain::task::TaskConfig;
    use std::sync::Mutex;

    #[derive(Default)]
    struct InMemoryTasks {
        rows: Mutex<Vec<Task>>,
    }

    #[async_trait]
    impl TaskRepository for InMemoryTasks {
        async fn create(
            &self,
            project: ProjectId,
            repo: RepoId,
            commit: &str,
            config_path: &str,
            config: &TaskConfig,
        ) -> Result<Task, AppError> {
            let mut rows = self.rows.lock().unwrap();
            if rows
                .iter()
                .any(|t| t.project_id == project && t.config.name == config.name)
            {
                return Err(AppError::Conflict(format!(
                    "задача '{}' занята",
                    config.name
                )));
            }
            let task = Task {
                id: TaskId::new(rows.len() as i64 + 1),
                project_id: project,
                repo_id: repo,
                commit: commit.to_string(),
                config_path: config_path.to_string(),
                config: config.clone(),
            };
            rows.push(task.clone());
            Ok(task)
        }

        async fn update(
            &self,
            id: TaskId,
            commit: &str,
            config: &TaskConfig,
        ) -> Result<Task, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let row = rows
                .iter_mut()
                .find(|t| t.id == id)
                .ok_or_else(|| AppError::NotFound(format!("задача {}", id.value())))?;
            row.commit = commit.to_string();
            row.config = config.clone();
            Ok(row.clone())
        }

        async fn find(&self, id: TaskId) -> Result<Option<Task>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|t| t.id == id)
                .cloned())
        }

        async fn list_by_project(&self, project: ProjectId) -> Result<Vec<Task>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|t| t.project_id == project)
                .cloned()
                .collect())
        }

        async fn list_by_repo(&self, repo: RepoId) -> Result<Vec<Task>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|t| t.repo_id == repo)
                .cloned()
                .collect())
        }

        async fn delete(&self, id: TaskId) -> Result<bool, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let before = rows.len();
            rows.retain(|t| t.id != id);
            Ok(rows.len() != before)
        }
    }

    /// Фейковый шлюз: отдаёт заданное содержимое файла (или его отсутствие);
    /// содержимое можно менять между вызовами (`set_content`), имитируя
    /// изменение `qflow.yaml` в рабочем дереве.
    struct FakeGateway {
        content: Mutex<Option<String>>,
    }

    impl FakeGateway {
        fn new(content: Option<&str>) -> Self {
            Self {
                content: Mutex::new(content.map(|s| s.to_string())),
            }
        }

        fn set_content(&self, content: Option<&str>) {
            *self.content.lock().unwrap() = content.map(|s| s.to_string());
        }
    }

    #[async_trait]
    impl RepoGateway for FakeGateway {
        async fn file_in_workdir(
            &self,
            _repo: RepoId,
            _path: &str,
        ) -> Result<Option<String>, AppError> {
            Ok(self.content.lock().unwrap().clone())
        }
        async fn has_uncommitted_changes(&self, _repo: RepoId) -> Result<bool, AppError> {
            Ok(false)
        }
        async fn list_commits(&self, _repo: RepoId) -> Result<Vec<String>, AppError> {
            Ok(vec![])
        }
        async fn tree_in_workdir(&self, _repo: RepoId) -> Result<Vec<(String, Vec<u8>)>, AppError> {
            Ok(vec![])
        }
    }

    /// Фейковое хранилище репозиториев: один репозиторий с фиксированным current_commit.
    struct FakeRepos {
        current_commit: String,
    }

    #[async_trait]
    impl RepoRepository for FakeRepos {
        async fn create(
            &self,
            _owner: qflow_domain::ids::UserId,
            _name: &str,
            _root_path: &str,
            _current_commit: &str,
        ) -> Result<qflow_domain::repository::Repository, AppError> {
            unimplemented!()
        }
        async fn list(
            &self,
            _owner: qflow_domain::ids::UserId,
        ) -> Result<Vec<qflow_domain::repository::Repository>, AppError> {
            unimplemented!()
        }
        async fn find(
            &self,
            id: RepoId,
        ) -> Result<Option<qflow_domain::repository::Repository>, AppError> {
            Ok(Some(qflow_domain::repository::Repository {
                id,
                owner: qflow_domain::ids::UserId::new(1),
                name: "r".into(),
                root_path: "/tmp/r".into(),
                current_commit: self.current_commit.clone(),
                status: qflow_domain::repository::RepoStatus::Connected,
            }))
        }
        async fn update_commit(&self, _id: RepoId, _commit: &str) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn set_status(
            &self,
            _id: RepoId,
            _status: qflow_domain::repository::RepoStatus,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
    }

    /// Фейковое хранилище образов: `list_by_task` отдаёт по одному фиктивному
    /// образу для задач, добавленных через `add`.
    #[derive(Default)]
    struct FakeImages {
        by_task: Mutex<Vec<TaskId>>,
    }

    impl FakeImages {
        fn add(&self, task: TaskId) {
            self.by_task.lock().unwrap().push(task);
        }
    }

    #[async_trait]
    impl ImageRepository for FakeImages {
        async fn find_by_key(
            &self,
            _t: TaskId,
            _p: &str,
            _h: &qflow_domain::ids::ContextHash,
        ) -> Result<Option<qflow_domain::image::Image>, AppError> {
            unimplemented!()
        }
        async fn create(
            &self,
            _t: TaskId,
            _p: &str,
            _h: &qflow_domain::ids::ContextHash,
            _c: &str,
            _r: &str,
            _cf: &str,
            _a: &std::collections::BTreeMap<String, String>,
        ) -> Result<qflow_domain::image::Image, AppError> {
            unimplemented!()
        }
        async fn set_status(
            &self,
            _id: qflow_domain::ids::ImageId,
            _s: qflow_domain::image::ImageStatus,
            _r: Option<&str>,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn find(
            &self,
            _id: qflow_domain::ids::ImageId,
        ) -> Result<Option<qflow_domain::image::Image>, AppError> {
            unimplemented!()
        }
        async fn list_by_task(
            &self,
            task: TaskId,
        ) -> Result<Vec<qflow_domain::image::Image>, AppError> {
            use qflow_domain::ids::{ContextHash, ImageId};
            use qflow_domain::image::{Image, ImageStatus};
            Ok(self
                .by_task
                .lock()
                .unwrap()
                .iter()
                .filter(|&&t| t == task)
                .map(|&t| Image {
                    id: ImageId::new(1),
                    uuid: "img-uuid-1".into(),
                    task_id: t,
                    task_image_number: 1,
                    profile_name: "release".into(),
                    context_hash: ContextHash::new("h"),
                    image_ref: None,
                    commit: "c0".into(),
                    status: ImageStatus::Ready,
                    started_at: None,
                    finished_at: None,
                })
                .collect())
        }
        async fn append_logs(
            &self,
            _id: qflow_domain::ids::ImageId,
            _l: &[String],
        ) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn logs(&self, _id: qflow_domain::ids::ImageId) -> Result<Vec<String>, AppError> {
            unimplemented!()
        }
        async fn build_inputs(
            &self,
            _id: qflow_domain::ids::ImageId,
        ) -> Result<Option<(String, std::collections::BTreeMap<String, String>, String)>, AppError>
        {
            unimplemented!()
        }
        async fn set_alias(
            &self,
            _t: TaskId,
            _n: &str,
            _i: qflow_domain::ids::ImageId,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn remove_alias(&self, _t: TaskId, _n: &str) -> Result<bool, AppError> {
            unimplemented!()
        }
        async fn resolve_alias(
            &self,
            _t: TaskId,
            _n: &str,
        ) -> Result<Option<qflow_domain::ids::ImageId>, AppError> {
            unimplemented!()
        }
        async fn list_aliases(
            &self,
            _t: TaskId,
        ) -> Result<Vec<(String, qflow_domain::ids::ImageId)>, AppError> {
            unimplemented!()
        }
        async fn delete(&self, _id: qflow_domain::ids::ImageId) -> Result<bool, AppError> {
            unimplemented!()
        }
    }

    /// Фейковое хранилище запусков: `list_by_task` отдаёт по одному фиктивному
    /// запуску для задач, добавленных через `add`.
    #[derive(Default)]
    struct FakeRuns {
        by_task: Mutex<Vec<TaskId>>,
    }

    impl FakeRuns {
        fn add(&self, task: TaskId) {
            self.by_task.lock().unwrap().push(task);
        }
    }

    #[async_trait]
    impl RunRepository for FakeRuns {
        #[allow(clippy::too_many_arguments)]
        async fn create(
            &self,
            _task: TaskId,
            _image_id: Option<qflow_domain::ids::ImageId>,
            _profile: &str,
            _commit: &str,
            _is_dirty: bool,
            _is_reproducible: bool,
            _parameters: &std::collections::BTreeMap<String, qflow_domain::parameter::ParamValue>,
            _labels: &[String],
            _initiator: Option<qflow_domain::run::Initiator>,
        ) -> Result<qflow_domain::run::Run, AppError> {
            unimplemented!()
        }
        async fn add_output(
            &self,
            _run: qflow_domain::ids::RunId,
            _version: qflow_domain::ids::VersionId,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn list_outputs(
            &self,
            _run: qflow_domain::ids::RunId,
        ) -> Result<Vec<qflow_domain::ids::VersionId>, AppError> {
            unimplemented!()
        }
        async fn add_input(
            &self,
            _run: qflow_domain::ids::RunId,
            _version: qflow_domain::ids::VersionId,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn list_inputs(
            &self,
            _run: qflow_domain::ids::RunId,
        ) -> Result<Vec<qflow_domain::ids::VersionId>, AppError> {
            unimplemented!()
        }
        async fn find(
            &self,
            _id: qflow_domain::ids::RunId,
        ) -> Result<Option<qflow_domain::run::Run>, AppError> {
            unimplemented!()
        }
        async fn list_by_task(
            &self,
            task: TaskId,
        ) -> Result<Vec<qflow_domain::run::Run>, AppError> {
            use qflow_domain::ids::RunId;
            use qflow_domain::run::{Run, RunStatus};
            Ok(self
                .by_task
                .lock()
                .unwrap()
                .iter()
                .filter(|&&t| t == task)
                .map(|&t| Run {
                    id: RunId::new(1),
                    uuid: "uuid-1".into(),
                    task_id: t,
                    task_run_number: 1,
                    image_id: None,
                    profile_name: "release".into(),
                    commit: "c0".into(),
                    is_dirty: false,
                    is_reproducible: true,
                    initiator: None,
                    status: RunStatus::Created,
                    parameters: Default::default(),
                    labels: Vec::new(),
                    started_at: None,
                    finished_at: None,
                })
                .collect())
        }
        async fn set_status(
            &self,
            _id: qflow_domain::ids::RunId,
            _status: qflow_domain::run::RunStatus,
            _started_at: Option<std::time::SystemTime>,
            _finished_at: Option<std::time::SystemTime>,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn append_logs(
            &self,
            _id: qflow_domain::ids::RunId,
            _lines: &[String],
        ) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn logs(&self, _id: qflow_domain::ids::RunId) -> Result<Vec<String>, AppError> {
            unimplemented!()
        }
        async fn pending_for_image(
            &self,
            _image_id: qflow_domain::ids::ImageId,
        ) -> Result<Vec<qflow_domain::run::Run>, AppError> {
            unimplemented!()
        }
        async fn delete(&self, _id: qflow_domain::ids::RunId) -> Result<bool, AppError> {
            unimplemented!()
        }
    }

    fn register(content: Option<&str>) -> (RegisterTask, Arc<InMemoryTasks>) {
        let (uc, tasks, _, _, _) = register_with_events(content);
        (uc, tasks)
    }

    fn register_with_events(
        content: Option<&str>,
    ) -> (
        RegisterTask,
        Arc<InMemoryTasks>,
        Arc<FakeRepos>,
        Arc<FakeGateway>,
        Arc<InMemoryEventPublisher>,
    ) {
        let tasks = Arc::new(InMemoryTasks::default());
        let repos = Arc::new(FakeRepos {
            current_commit: "c0".into(),
        });
        let gateway = Arc::new(FakeGateway::new(content));
        let events = Arc::new(InMemoryEventPublisher::default());
        (
            RegisterTask::new(
                tasks.clone(),
                repos.clone(),
                gateway.clone(),
                events.clone(),
            ),
            tasks,
            repos,
            gateway,
            events,
        )
    }

    fn get_task_uc(tasks: Arc<InMemoryTasks>) -> GetTask {
        GetTask::new(tasks)
    }

    fn resync_uc(
        tasks: Arc<InMemoryTasks>,
        repos: Arc<FakeRepos>,
        gateway: Arc<FakeGateway>,
        events: Arc<InMemoryEventPublisher>,
    ) -> ResyncRepoTasks {
        ResyncRepoTasks::new(tasks, repos, gateway, events)
    }

    const VALID: &str = "name: strategies/train\nprofiles:\n  - name: dev\n    mounts:\n      - source: .\n        target: /app\n";

    #[test]
    fn registers_task_from_config() {
        let (uc, tasks, _repos, _gateway, events) = register_with_events(Some(VALID));
        let task = pollster::block_on(uc.execute(ProjectId::new(1), RepoId::new(2), "qflow.yaml"))
            .unwrap();
        assert_eq!(task.config.name, "strategies/train");
        assert_eq!(task.commit, "c0");
        assert_eq!(tasks.rows.lock().unwrap().len(), 1);
        let published = events.events.lock().unwrap();
        assert_eq!(published.len(), 1);
        match &published[0] {
            AppEvent::TaskRegistered(t) => assert_eq!(t.id, task.id),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn missing_file_is_invalid_config() {
        let (uc, _) = register(None);
        let err = pollster::block_on(uc.execute(ProjectId::new(1), RepoId::new(2), "qflow.yaml"))
            .unwrap_err();
        assert!(matches!(err, AppError::InvalidConfig(_)));
    }

    #[test]
    fn malformed_config_is_invalid() {
        let (uc, _) = register(Some("name: [oops"));
        let err = pollster::block_on(uc.execute(ProjectId::new(1), RepoId::new(2), "qflow.yaml"))
            .unwrap_err();
        assert!(matches!(err, AppError::InvalidConfig(_)));
    }

    #[test]
    fn duplicate_profile_rejected_by_validation() {
        let yaml = "name: t\nprofiles:\n  - name: dev\n  - name: dev\n";
        let (uc, _) = register(Some(yaml));
        let err = pollster::block_on(uc.execute(ProjectId::new(1), RepoId::new(2), "qflow.yaml"))
            .unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
    }

    #[test]
    fn get_and_list_round_trip() {
        let (uc, tasks, _repos, _gateway, _events) = register_with_events(Some(VALID));
        let created =
            pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml"))
                .unwrap();
        let got = pollster::block_on(get_task_uc(tasks.clone()).execute(created.id)).unwrap();
        assert_eq!(got.id, created.id);
        let listed = pollster::block_on(ListTasks::new(tasks).execute(ProjectId::new(7))).unwrap();
        assert_eq!(listed.len(), 1);
    }

    #[test]
    fn get_missing_is_not_found() {
        let tasks = Arc::new(InMemoryTasks::default());
        let err = pollster::block_on(get_task_uc(tasks).execute(TaskId::new(9))).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    /// Регрессия (баг «долго грузит окно задачи»): `GetTask` — ЧИСТОЕ чтение, не
    /// ходит в рабочее дерево даже при изменившемся там конфиге. Свежесть —
    /// забота `ResyncRepoTasks` по `Sync`, а не горячего пути чтения.
    #[test]
    fn get_task_is_pure_read_and_ignores_workdir() {
        const CHANGED: &str = "name: strategies/train\ndescription: changed\nprofiles:\n  - name: dev\n    mounts:\n      - source: .\n        target: /app\n";

        let (uc, tasks, _repos, gateway, events) = register_with_events(Some(VALID));
        let created =
            pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml"))
                .unwrap();
        gateway.set_content(Some(CHANGED));

        let got = pollster::block_on(get_task_uc(tasks.clone()).execute(created.id)).unwrap();

        // Конфиг рабочего дерева изменился, но GetTask вернул сохранённый.
        assert_eq!(got.config, created.config);
        assert_eq!(tasks.rows.lock().unwrap()[0].config, created.config);
        // Никаких TaskChanged — только TaskRegistered от регистрации.
        assert_eq!(events.events.lock().unwrap().len(), 1);
    }

    // --- ResyncRepoTasks (пересинхронизация по Sync) ---

    /// Конфиг в рабочем дереве изменился: пересинхронизация публикует `TaskChanged`.
    #[test]
    fn resync_repo_tasks_publishes_task_changed_on_config_change() {
        const CHANGED: &str = "name: strategies/train\ndescription: changed\nprofiles:\n  - name: dev\n    mounts:\n      - source: .\n        target: /app\n";
        let (uc, tasks, repos, gateway, events) = register_with_events(Some(VALID));
        let created =
            pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml"))
                .unwrap();
        gateway.set_content(Some(CHANGED));

        let resync = resync_uc(tasks.clone(), repos, gateway, events.clone());
        pollster::block_on(resync.execute(RepoId::new(2))).unwrap();

        let published = events.events.lock().unwrap();
        assert_eq!(published.len(), 2); // TaskRegistered + TaskChanged
        match &published[1] {
            AppEvent::TaskChanged(t) => {
                assert_eq!(t.id, created.id);
                assert_eq!(t.config.description, Some("changed".to_string()));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        // Хранилище тоже обновлено.
        assert_eq!(
            tasks.rows.lock().unwrap()[0].config.description,
            Some("changed".to_string())
        );
    }

    /// Конфиг не менялся: повторный Sync не порождает событий (защита от флуда).
    #[test]
    fn resync_repo_tasks_silent_when_unchanged() {
        let (uc, tasks, repos, gateway, events) = register_with_events(Some(VALID));
        pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml")).unwrap();

        let resync = resync_uc(tasks.clone(), repos, gateway, events.clone());
        pollster::block_on(resync.execute(RepoId::new(2))).unwrap();

        let published = events.events.lock().unwrap();
        assert_eq!(published.len(), 1); // только TaskRegistered
    }

    /// Файл `qflow.yaml` пропал из рабочего дерева: ресинк тих, без ошибки и
    /// без `TaskChanged`, задача остаётся прежней.
    #[test]
    fn resync_repo_tasks_silent_when_file_missing() {
        let (uc, tasks, repos, gateway, events) = register_with_events(Some(VALID));
        let created =
            pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml"))
                .unwrap();
        gateway.set_content(None);

        let resync = resync_uc(tasks.clone(), repos, gateway, events.clone());
        pollster::block_on(resync.execute(RepoId::new(2))).unwrap();

        assert_eq!(tasks.rows.lock().unwrap()[0].config, created.config);
        assert_eq!(events.events.lock().unwrap().len(), 1);
    }

    // --- DeleteTask ---

    #[test]
    fn delete_removes_task_without_images_or_runs() {
        let (uc, tasks, _repos, _gateway, _events) = register_with_events(Some(VALID));
        let created =
            pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml"))
                .unwrap();

        let delete = DeleteTask::new(
            tasks.clone(),
            Arc::new(FakeImages::default()),
            Arc::new(FakeRuns::default()),
        );
        pollster::block_on(delete.execute(created.id)).unwrap();

        assert!(pollster::block_on(get_task_uc(tasks).execute(created.id)).is_err());
    }

    #[test]
    fn delete_missing_task_is_not_found() {
        let tasks = Arc::new(InMemoryTasks::default());
        let delete = DeleteTask::new(
            tasks,
            Arc::new(FakeImages::default()),
            Arc::new(FakeRuns::default()),
        );
        let err = pollster::block_on(delete.execute(TaskId::new(99))).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn delete_with_images_is_conflict() {
        let (uc, tasks, _repos, _gateway, _events) = register_with_events(Some(VALID));
        let created =
            pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml"))
                .unwrap();

        let images = Arc::new(FakeImages::default());
        images.add(created.id);
        let delete = DeleteTask::new(tasks.clone(), images, Arc::new(FakeRuns::default()));
        let err = pollster::block_on(delete.execute(created.id)).unwrap_err();

        assert!(matches!(err, AppError::Conflict(_)));
        assert!(pollster::block_on(get_task_uc(tasks).execute(created.id)).is_ok());
    }

    #[test]
    fn delete_with_runs_is_conflict() {
        let (uc, tasks, _repos, _gateway, _events) = register_with_events(Some(VALID));
        let created =
            pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml"))
                .unwrap();

        let runs = Arc::new(FakeRuns::default());
        runs.add(created.id);
        let delete = DeleteTask::new(tasks.clone(), Arc::new(FakeImages::default()), runs);
        let err = pollster::block_on(delete.execute(created.id)).unwrap_err();

        assert!(matches!(err, AppError::Conflict(_)));
        assert!(pollster::block_on(get_task_uc(tasks).execute(created.id)).is_ok());
    }

    #[test]
    fn register_duplicate_task_name_is_conflict() {
        let (uc, _tasks, _repos, _gateway, _events) = register_with_events(Some(VALID));
        pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml")).unwrap();
        let err = pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml"))
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[test]
    fn resync_silent_when_new_config_is_invalid() {
        const CHANGED: &str = "name: strategies/train\ndescription: changed\nprofiles:\n  - name: dev\n    mounts:\n      - source: .\n        target: /app\n";
        let (uc, tasks, repos, gateway, events) = register_with_events(Some(VALID));
        pollster::block_on(uc.execute(ProjectId::new(7), RepoId::new(2), "qflow.yaml")).unwrap();

        // First verify resync works with a valid changed config.
        gateway.set_content(Some(CHANGED));
        let resync = resync_uc(
            tasks.clone(),
            repos.clone(),
            gateway.clone(),
            events.clone(),
        );
        pollster::block_on(resync.execute(RepoId::new(2))).unwrap();
        assert_eq!(events.events.lock().unwrap().len(), 2); // TaskRegistered + TaskChanged

        // Now the file becomes invalid YAML → resync_one returns Ok(()) silently.
        gateway.set_content(Some("name: [broken yaml"));
        let resync2 = resync_uc(tasks.clone(), repos, gateway, events.clone());
        pollster::block_on(resync2.execute(RepoId::new(2))).unwrap();
        // No additional event published.
        assert_eq!(events.events.lock().unwrap().len(), 2);
    }
}
