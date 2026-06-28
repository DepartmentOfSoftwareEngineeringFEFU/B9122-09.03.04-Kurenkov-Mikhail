//! Use-case обеспечения образа: вычисление ключа переиспользования и
//! решение «переиспользовать готовый образ | поставить задание на сборку».
//!
//! Ключ считается от фактического содержимого рабочего дерева
//! (`hash(containerfile + args + tree)`), поэтому правка кода без коммита
//! естественно даёт новый ключ, а отсутствие правок — переиспользование.
//!
//! Гонка ensure↔claim принята для прототипа: между вычислением ключа здесь и
//! выдачей контекста узлу ([`ResolveBuildContext`] при claim) рабочее дерево
//! могло измениться — тогда собранный образ не соответствует своему ключу и
//! будет пересобран при следующем ensure.

use crate::error::AppError;
use crate::events::{AppEvent, EventPublisher};
use crate::ports::{
    Hasher, ImageRepository, JobQueue, RepoGateway, RepoRepository, TaskRepository,
};
use qflow_domain::build::BuildContext;
use qflow_domain::ids::{ContextHash, ImageId, TaskId};
use qflow_domain::image::{Image, ImageStatus};
use qflow_domain::job::{Job, JobStatus, JobType};
use qflow_domain::paths;
use std::sync::Arc;

/// Исход обеспечения образа.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnsureImageOutcome {
    /// Готовый образ переиспользован (сборка не нужна).
    Reused(Image),
    /// Образ ещё не готов: либо только что создан и поставлено задание на сборку
    /// (`job = Some`), либо найден уже собираемый образ с тем же ключом и
    /// переиспользован без дублирующего задания (`job = None`).
    Building { image: Image, job: Option<Job> },
}

/// Обеспечивает образ для задачи и профиля.
pub struct EnsureImage {
    tasks: Arc<dyn TaskRepository>,
    images: Arc<dyn ImageRepository>,
    jobs: Arc<dyn JobQueue>,
    repos: Arc<dyn RepoRepository>,
    gateway: Arc<dyn RepoGateway>,
    hasher: Arc<dyn Hasher>,
    /// Хост OCI-реестра — префикс ссылки образа (например `localhost:5000`).
    /// Пустая строка ⇒ ссылка без хоста (локальный образ без push/pull).
    registry: String,
    events: Arc<dyn EventPublisher>,
}

impl EnsureImage {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tasks: Arc<dyn TaskRepository>,
        images: Arc<dyn ImageRepository>,
        jobs: Arc<dyn JobQueue>,
        repos: Arc<dyn RepoRepository>,
        gateway: Arc<dyn RepoGateway>,
        hasher: Arc<dyn Hasher>,
        registry: impl Into<String>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            tasks,
            images,
            jobs,
            repos,
            gateway,
            hasher,
            registry: registry.into(),
            events,
        }
    }

    pub async fn execute(
        &self,
        task_id: TaskId,
        profile_name: &str,
    ) -> Result<EnsureImageOutcome, AppError> {
        let task = self
            .tasks
            .find(task_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("задача {}", task_id.value())))?;
        let resolved = task.config.resolve(profile_name)?;

        // Пути сборки в манифесте относительны каталогу qflow.yaml (задача может
        // лежать в подкаталоге монорепо), поэтому перебазируем их на корень.
        let base = paths::parent_dir(&task.config_path);
        let containerfile_path = resolved.containerfile.clone().ok_or_else(|| {
            AppError::InvalidConfig(format!("профиль '{profile_name}': не задан Containerfile"))
        })?;
        let containerfile = self
            .gateway
            .file_in_workdir(
                task.repo_id,
                &paths::join_normalized(base, &containerfile_path),
            )
            .await?
            .ok_or_else(|| {
                AppError::InvalidConfig(format!("Containerfile '{containerfile_path}' не найден"))
            })?;

        // Воспроизводимый профиль: код входит в контекст — ключ считается от
        // дерева каталога контекста (с срезанным префиксом). Для профиля с
        // монтированием дерево не нужно.
        let tree = if resolved.is_reproducible() {
            let prefix = paths::context_prefix(base, resolved.context.as_deref().unwrap_or("."));
            paths::scope_tree(&prefix, self.gateway.tree_in_workdir(task.repo_id).await?)
        } else {
            Vec::new()
        };
        let context = BuildContext::for_profile(&resolved, containerfile.clone(), tree);
        let context_hash = ContextHash::new(self.hasher.hash(&context.canonical_bytes()));

        if let Some(existing) = self
            .images
            .find_by_key(task_id, profile_name, &context_hash)
            .await?
        {
            // Готовый образ переиспользуется; ещё собираемый — тоже (задание уже в
            // очереди), чтобы повторное обеспечение (напр. перезапуск или второй
            // запуск той же задачи) не плодило дубль образа и сборки.
            return Ok(match existing.status {
                ImageStatus::Ready => EnsureImageOutcome::Reused(existing),
                _ => EnsureImageOutcome::Building {
                    image: existing,
                    job: None,
                },
            });
        }

        // Provenance: текущий коммит репозитория на момент обеспечения образа.
        let repository =
            self.repos.find(task.repo_id).await?.ok_or_else(|| {
                AppError::NotFound(format!("репозиторий {}", task.repo_id.value()))
            })?;
        // Создаём образ — глобальный uuid присваивает хранилище; ссылка реестра
        // строится из него (ссылка известна только после create, поэтому
        // проставляется вторым шагом).
        let mut image = self
            .images
            .create(
                task_id,
                profile_name,
                &context_hash,
                &repository.current_commit,
                "",
                &containerfile,
                &resolved.args,
            )
            .await?;
        // Образ хранится в реестре под тегом-uuid (глобально уникален). Без хоста
        // реестра podman push/pull ушли бы в docker.io — поэтому при заданном
        // реестре ссылка получает префикс хоста (`host/qflow/…:uuid`).
        let repo = format!("qflow/{}/{}:{}", task_id.value(), profile_name, image.uuid);
        let image_ref = if self.registry.is_empty() {
            repo
        } else {
            format!("{}/{}", self.registry, repo)
        };
        self.images
            .set_status(image.id, image.status, Some(&image_ref))
            .await?;
        image.image_ref = Some(image_ref);
        let labels = resolved.labels.clone().unwrap_or_default();
        let job = self
            .jobs
            .enqueue(JobType::Build, Some(image.id), None, &labels)
            .await?;
        self.events.publish(AppEvent::ImageChanged(image.clone()));
        Ok(EnsureImageOutcome::Building {
            image,
            job: Some(job),
        })
    }
}

/// Собирает сборочный контекст образа (рабочее дерево репозитория задачи) для выдачи узлу.
///
/// Узел получает контекст в момент `claim` build-задания: образ → задача → репозиторий,
/// дерево берётся из живой WS-сессии CLI (`RepoGateway::tree_in_workdir`).
/// Дерево на момент claim может отличаться от дерева на момент ensure —
/// гонка принята для прототипа (см. module-doc).
pub struct ResolveBuildContext {
    images: Arc<dyn ImageRepository>,
    tasks: Arc<dyn TaskRepository>,
    gateway: Arc<dyn RepoGateway>,
}

impl ResolveBuildContext {
    pub fn new(
        images: Arc<dyn ImageRepository>,
        tasks: Arc<dyn TaskRepository>,
        gateway: Arc<dyn RepoGateway>,
    ) -> Self {
        Self {
            images,
            tasks,
            gateway,
        }
    }

    /// Файлы сборочного контекста образа `image_id`.
    pub async fn execute(&self, image_id: ImageId) -> Result<Vec<(String, Vec<u8>)>, AppError> {
        let image = self
            .images
            .find(image_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("образ {}", image_id.value())))?;
        let task = self
            .tasks
            .find(image.task_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("задача {}", image.task_id.value())))?;
        // Узлу нужно поддерево каталога контекста (с срезанным префиксом), а не
        // весь репозиторий: задача может лежать в подкаталоге, а COPY — плоский.
        let resolved = task.config.resolve(&image.profile_name)?;
        let prefix = paths::context_prefix(
            paths::parent_dir(&task.config_path),
            resolved.context.as_deref().unwrap_or("."),
        );
        let tree = self.gateway.tree_in_workdir(task.repo_id).await?;
        Ok(paths::scope_tree(&prefix, tree))
    }
}

/// Удаляет образ, если на него не ссылается активный (нетерминальный) запуск.
pub struct DeleteImage {
    images: Arc<dyn ImageRepository>,
    runs: Arc<dyn crate::ports::RunRepository>,
}

impl DeleteImage {
    pub fn new(
        images: Arc<dyn ImageRepository>,
        runs: Arc<dyn crate::ports::RunRepository>,
    ) -> Self {
        Self { images, runs }
    }

    pub async fn execute(&self, id: ImageId) -> Result<(), AppError> {
        let image = self
            .images
            .find(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("образ {}", id.value())))?;
        // Активный запуск на этом образе блокирует удаление.
        let runs = self.runs.list_by_task(image.task_id).await?;
        if runs
            .iter()
            .any(|r| r.image_id == Some(id) && !r.status.is_terminal())
        {
            return Err(AppError::Conflict(format!(
                "образ {} используется активным запуском",
                id.value()
            )));
        }
        self.images.delete(id).await?;
        Ok(())
    }
}

/// Отменяет сборку образа: переводит активное задание и сам образ в `Failed`
/// (зеркало [`crate::runs::StopRun`] — у образов нет статуса `Cancelled`,
/// поэтому отменённая сборка неотличима от неуспешной).
pub struct CancelImageBuild {
    images: Arc<dyn ImageRepository>,
    jobs: Arc<dyn JobQueue>,
    events: Arc<dyn EventPublisher>,
}

impl CancelImageBuild {
    pub fn new(
        images: Arc<dyn ImageRepository>,
        jobs: Arc<dyn JobQueue>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            images,
            jobs,
            events,
        }
    }

    pub async fn execute(&self, id: ImageId) -> Result<(), AppError> {
        let image = self
            .images
            .find(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("образ {}", id.value())))?;
        if !matches!(image.status, ImageStatus::Pending | ImageStatus::Building) {
            return Err(AppError::Conflict(format!(
                "образ {} не собирается",
                id.value()
            )));
        }
        if let Some(job) = self.jobs.find_active_by_image(id).await? {
            self.jobs.update(job.id, JobStatus::Failed).await?;
        }
        self.images
            .set_status(id, ImageStatus::Failed, None)
            .await?;
        let image = self
            .images
            .find(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("образ {}", id.value())))?;
        self.events.publish(AppEvent::ImageChanged(image));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::InMemoryEventPublisher;
    use crate::ports::Clock;
    use async_trait::async_trait;
    use qflow_domain::ids::{ImageId, JobId, NodeId, ProjectId, RepoId};
    use qflow_domain::job::{JobStatus, JobType};
    use qflow_domain::parameter::ParameterSchema;
    use qflow_domain::profile::Mount;
    use qflow_domain::task::{BuildSpec, ProfileSpec, RunSpec, Task, TaskConfig};
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::time::SystemTime;

    /// Runtime-агностичный запуск async-теста (прикладной слой не привязан к tokio).
    fn block<F: std::future::Future>(f: F) -> F::Output {
        pollster::block_on(f)
    }

    // --- fake-адаптеры ---

    struct FakeTasks(Task);
    #[async_trait]
    impl TaskRepository for FakeTasks {
        async fn create(
            &self,
            _p: ProjectId,
            _r: RepoId,
            _c: &str,
            _cp: &str,
            _cfg: &TaskConfig,
        ) -> Result<Task, AppError> {
            unimplemented!()
        }
        async fn update(&self, _id: TaskId, _c: &str, _cfg: &TaskConfig) -> Result<Task, AppError> {
            unimplemented!()
        }
        async fn find(&self, _id: TaskId) -> Result<Option<Task>, AppError> {
            Ok(Some(self.0.clone()))
        }
        async fn list_by_project(&self, _p: ProjectId) -> Result<Vec<Task>, AppError> {
            unimplemented!()
        }
        async fn list_by_repo(&self, _r: RepoId) -> Result<Vec<Task>, AppError> {
            unimplemented!()
        }
        async fn delete(&self, _id: TaskId) -> Result<bool, AppError> {
            unimplemented!()
        }
    }

    #[derive(Default)]
    struct FakeGateway {
        containerfile: String,
        dirty: bool,
        tree: Vec<(String, Vec<u8>)>,
    }
    #[async_trait]
    impl RepoGateway for FakeGateway {
        async fn file_in_workdir(&self, _r: RepoId, _p: &str) -> Result<Option<String>, AppError> {
            Ok(Some(self.containerfile.clone()))
        }
        async fn has_uncommitted_changes(&self, _r: RepoId) -> Result<bool, AppError> {
            Ok(self.dirty)
        }
        async fn list_commits(&self, _r: RepoId) -> Result<Vec<String>, AppError> {
            unimplemented!()
        }
        async fn tree_in_workdir(&self, _r: RepoId) -> Result<Vec<(String, Vec<u8>)>, AppError> {
            Ok(self.tree.clone())
        }
    }

    /// Фейковое хранилище репозиториев: отдаёт репозиторий с фиксированным коммитом.
    struct FakeRepos(&'static str);
    #[async_trait]
    impl RepoRepository for FakeRepos {
        async fn create(
            &self,
            _o: qflow_domain::ids::UserId,
            _n: &str,
            _p: &str,
            _c: &str,
        ) -> Result<qflow_domain::repository::Repository, AppError> {
            unimplemented!()
        }
        async fn list(
            &self,
            _o: qflow_domain::ids::UserId,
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
                current_commit: self.0.to_string(),
                status: qflow_domain::repository::RepoStatus::Connected,
            }))
        }
        async fn update_commit(&self, _id: RepoId, _c: &str) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn set_status(
            &self,
            _id: RepoId,
            _s: qflow_domain::repository::RepoStatus,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
    }

    struct FakeHasher;
    impl Hasher for FakeHasher {
        fn hash(&self, bytes: &[u8]) -> String {
            // Детерминированный «хеш» — сумма с длиной (достаточно для теста коллизий).
            let sum: u64 = bytes.iter().map(|b| *b as u64).sum();
            format!("{:016x}{}", sum, bytes.len())
        }
    }

    #[derive(Default)]
    struct InMemoryImages {
        rows: Mutex<Vec<Image>>,
    }
    #[async_trait]
    impl ImageRepository for InMemoryImages {
        async fn find_by_key(
            &self,
            task: TaskId,
            profile: &str,
            hash: &ContextHash,
        ) -> Result<Option<Image>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|i| i.task_id == task && i.profile_name == profile && &i.context_hash == hash)
                .cloned())
        }
        async fn create(
            &self,
            task: TaskId,
            profile: &str,
            hash: &ContextHash,
            commit: &str,
            image_ref: &str,
            _cf: &str,
            _args: &BTreeMap<String, String>,
        ) -> Result<Image, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let n = rows.len() as i64 + 1;
            let image = Image {
                id: ImageId::new(n),
                uuid: format!("img-uuid-{n}"),
                task_id: task,
                task_image_number: n,
                profile_name: profile.to_string(),
                context_hash: hash.clone(),
                image_ref: Some(image_ref.to_string()),
                commit: commit.to_string(),
                status: ImageStatus::Pending,
                started_at: None,
                finished_at: None,
            };
            rows.push(image.clone());
            Ok(image)
        }
        async fn set_status(
            &self,
            id: ImageId,
            status: ImageStatus,
            image_ref: Option<&str>,
        ) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(i) = rows.iter_mut().find(|i| i.id == id) {
                i.status = status;
                if let Some(r) = image_ref {
                    i.image_ref = Some(r.to_string());
                }
            }
            Ok(())
        }
        async fn find(&self, id: ImageId) -> Result<Option<Image>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|i| i.id == id)
                .cloned())
        }
        async fn list_by_task(&self, task: TaskId) -> Result<Vec<Image>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|i| i.task_id == task)
                .cloned()
                .collect())
        }
        async fn append_logs(&self, _id: ImageId, _lines: &[String]) -> Result<(), AppError> {
            Ok(())
        }
        async fn logs(&self, _id: ImageId) -> Result<Vec<String>, AppError> {
            Ok(Vec::new())
        }
        async fn build_inputs(
            &self,
            _id: ImageId,
        ) -> Result<Option<(String, BTreeMap<String, String>, String)>, AppError> {
            Ok(None)
        }
        async fn set_alias(&self, _t: TaskId, _n: &str, _i: ImageId) -> Result<(), AppError> {
            Ok(())
        }
        async fn remove_alias(&self, _t: TaskId, _n: &str) -> Result<bool, AppError> {
            Ok(false)
        }
        async fn resolve_alias(&self, _t: TaskId, _n: &str) -> Result<Option<ImageId>, AppError> {
            Ok(None)
        }
        async fn list_aliases(&self, _t: TaskId) -> Result<Vec<(String, ImageId)>, AppError> {
            Ok(Vec::new())
        }
        async fn delete(&self, _id: ImageId) -> Result<bool, AppError> {
            Ok(false)
        }
    }

    #[derive(Default)]
    struct InMemoryJobs {
        rows: Mutex<Vec<Job>>,
    }
    #[async_trait]
    impl JobQueue for InMemoryJobs {
        async fn enqueue(
            &self,
            job_type: JobType,
            image_id: Option<ImageId>,
            run_id: Option<qflow_domain::ids::RunId>,
            labels: &[String],
        ) -> Result<Job, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let job = Job {
                id: JobId::new(rows.len() as i64 + 1),
                job_type,
                status: JobStatus::Queued,
                node_id: None,
                image_id,
                run_id,
                labels: labels.to_vec(),
                created_at: SystemTime::UNIX_EPOCH,
            };
            rows.push(job.clone());
            Ok(job)
        }
        async fn claim(&self, _n: NodeId, _l: &[String]) -> Result<Option<Job>, AppError> {
            unimplemented!()
        }
        async fn update(&self, id: JobId, status: JobStatus) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(job) = rows.iter_mut().find(|j| j.id == id) {
                job.status = status;
            }
            Ok(())
        }
        async fn find(&self, _id: JobId) -> Result<Option<Job>, AppError> {
            unimplemented!()
        }
        async fn requeue_assigned_to(&self, _n: &[NodeId]) -> Result<u64, AppError> {
            unimplemented!()
        }
        async fn find_active_by_image(&self, image: ImageId) -> Result<Option<Job>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|j| {
                    j.image_id == Some(image)
                        && matches!(
                            j.status,
                            JobStatus::Queued | JobStatus::Assigned | JobStatus::Running
                        )
                })
                .cloned())
        }
    }

    #[allow(dead_code)]
    struct FixedClock(SystemTime);
    impl Clock for FixedClock {
        fn now(&self) -> SystemTime {
            self.0
        }
    }

    // --- построение задачи под тест ---

    fn task_with(commit: &str) -> Task {
        let cfg = TaskConfig {
            name: "strategies/train".into(),
            description: None,
            build: BuildSpec {
                containerfile: Some("./Containerfile".into()),
                context: Some(".".into()),
                args: BTreeMap::new(),
            },
            run: RunSpec {
                labels: Some(vec!["cpu".into()]),
                ..RunSpec::default()
            },
            parameters: ParameterSchema::default(),
            profiles: vec![
                ProfileSpec {
                    name: "dev".into(),
                    build: BuildSpec::default(),
                    run: RunSpec::default(),
                    mounts: vec![Mount {
                        source: ".".into(),
                        target: "/app".into(),
                    }],
                },
                ProfileSpec {
                    name: "release".into(),
                    build: BuildSpec::default(),
                    run: RunSpec::default(),
                    mounts: vec![],
                },
            ],
            window: None,
        };
        Task {
            id: TaskId::new(7),
            project_id: ProjectId::new(1),
            repo_id: RepoId::new(1),
            commit: commit.to_string(),
            config_path: "qflow.yaml".into(),
            config: cfg,
        }
    }

    fn ensure(
        task: Task,
        gateway: FakeGateway,
        images: Arc<InMemoryImages>,
        jobs: Arc<InMemoryJobs>,
    ) -> EnsureImage {
        ensure_with_events(
            task,
            gateway,
            images,
            jobs,
            Arc::new(InMemoryEventPublisher::default()),
        )
    }

    fn ensure_with_events(
        task: Task,
        gateway: FakeGateway,
        images: Arc<InMemoryImages>,
        jobs: Arc<InMemoryJobs>,
        events: Arc<InMemoryEventPublisher>,
    ) -> EnsureImage {
        EnsureImage::new(
            Arc::new(FakeTasks(task)),
            images,
            jobs,
            Arc::new(FakeRepos("c1")),
            Arc::new(gateway),
            Arc::new(FakeHasher),
            "",
            events,
        )
    }

    #[test]
    fn builds_when_no_image_yet() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let events = Arc::new(InMemoryEventPublisher::default());
            let uc = ensure_with_events(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: vec![],
                },
                images.clone(),
                jobs.clone(),
                events.clone(),
            );
            let out = uc.execute(TaskId::new(7), "release").await.unwrap();
            match out {
                EnsureImageOutcome::Building { image, job } => {
                    assert_eq!(image.status, ImageStatus::Pending);
                    let job = job.expect("первое обеспечение ставит задание на сборку");
                    assert_eq!(job.job_type, JobType::Build);
                    assert_eq!(job.labels, vec!["cpu".to_string()]);
                }
                _ => panic!("ожидалась сборка"),
            }
            assert_eq!(jobs.rows.lock().unwrap().len(), 1);
            let published = events.events.lock().unwrap();
            assert_eq!(published.len(), 1);
            assert!(matches!(published[0], AppEvent::ImageChanged(_)));
        });
    }

    #[test]
    fn reuses_building_image_without_duplicate_job() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let events = Arc::new(InMemoryEventPublisher::default());
            let uc = ensure_with_events(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: vec![],
                },
                images.clone(),
                jobs.clone(),
                events.clone(),
            );
            // Первая сборка → образ Pending, задание поставлено.
            let first = uc.execute(TaskId::new(7), "release").await.unwrap();
            assert!(matches!(
                first,
                EnsureImageOutcome::Building { job: Some(_), .. }
            ));
            // Повторное обеспечение того же ещё собираемого образа: переиспользуем
            // без дублирующего задания на сборку.
            let again = uc.execute(TaskId::new(7), "release").await.unwrap();
            assert!(matches!(
                again,
                EnsureImageOutcome::Building { job: None, .. }
            ));
            assert_eq!(jobs.rows.lock().unwrap().len(), 1);
            // Только первое (создающее) обеспечение публикует ImageChanged.
            assert_eq!(events.events.lock().unwrap().len(), 1);
        });
    }

    #[test]
    fn reuses_ready_image_with_same_key() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let uc = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: vec![],
                },
                images.clone(),
                jobs.clone(),
            );
            // Первая сборка → образ Pending; пометим Ready.
            let first = uc.execute(TaskId::new(7), "release").await.unwrap();
            let id = match first {
                EnsureImageOutcome::Building { image, .. } => image.id,
                _ => panic!(),
            };
            images
                .set_status(id, ImageStatus::Ready, None)
                .await
                .unwrap();

            let again = uc.execute(TaskId::new(7), "release").await.unwrap();
            assert!(matches!(again, EnsureImageOutcome::Reused(_)));
            // Новое задание не поставлено.
            assert_eq!(jobs.rows.lock().unwrap().len(), 1);
        });
    }

    #[test]
    fn dev_profile_reuses_image_across_tree_changes() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let uc1 = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: vec![("train.py".into(), b"print(1)".to_vec())],
                },
                images.clone(),
                jobs.clone(),
            );
            let id = match uc1.execute(TaskId::new(7), "dev").await.unwrap() {
                EnsureImageOutcome::Building { image, .. } => image.id,
                _ => panic!(),
            };
            images
                .set_status(id, ImageStatus::Ready, None)
                .await
                .unwrap();

            // Код изменился и дерево грязное — для dev (код монтируется)
            // ключ не меняется, образ окружения переиспользуется.
            let uc2 = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: true,
                    tree: vec![("train.py".into(), b"print(2)".to_vec())],
                },
                images.clone(),
                jobs.clone(),
            );
            let out = uc2.execute(TaskId::new(7), "dev").await.unwrap();
            assert!(matches!(out, EnsureImageOutcome::Reused(_)));
        });
    }

    #[test]
    fn dirty_tree_does_not_block_reproducible_build() {
        block(async {
            let uc = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: true,
                    tree: vec![("train.py".into(), b"print(1)".to_vec())],
                },
                Arc::new(InMemoryImages::default()),
                Arc::new(InMemoryJobs::default()),
            );
            let out = uc.execute(TaskId::new(7), "release").await.unwrap();
            assert!(matches!(out, EnsureImageOutcome::Building { .. }));
        });
    }

    #[test]
    fn tree_change_triggers_new_build_and_unchanged_tree_reuses() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let tree1 = vec![("train.py".into(), b"print(1)".to_vec())];
            let uc1 = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: tree1.clone(),
                },
                images.clone(),
                jobs.clone(),
            );
            let id = match uc1.execute(TaskId::new(7), "release").await.unwrap() {
                EnsureImageOutcome::Building { image, .. } => image.id,
                _ => panic!(),
            };
            images
                .set_status(id, ImageStatus::Ready, None)
                .await
                .unwrap();

            // Правка файла без коммита → новый ключ → новая сборка.
            let uc2 = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: true,
                    tree: vec![("train.py".into(), b"print(2)".to_vec())],
                },
                images.clone(),
                jobs.clone(),
            );
            let out = uc2.execute(TaskId::new(7), "release").await.unwrap();
            assert!(matches!(out, EnsureImageOutcome::Building { .. }));

            // Возврат к исходному дереву → ключ совпал → переиспользование.
            let uc3 = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: tree1,
                },
                images.clone(),
                jobs.clone(),
            );
            let out = uc3.execute(TaskId::new(7), "release").await.unwrap();
            assert!(matches!(out, EnsureImageOutcome::Reused(_)));
        });
    }

    #[test]
    fn containerfile_change_triggers_new_build() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let uc1 = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: vec![],
                },
                images.clone(),
                jobs.clone(),
            );
            let id = match uc1.execute(TaskId::new(7), "release").await.unwrap() {
                EnsureImageOutcome::Building { image, .. } => image.id,
                _ => panic!(),
            };
            images
                .set_status(id, ImageStatus::Ready, None)
                .await
                .unwrap();

            let uc2 = ensure(
                task_with("c1"),
                FakeGateway {
                    containerfile: "FROM y".into(), // изменился Containerfile
                    dirty: false,
                    tree: vec![],
                },
                images.clone(),
                jobs.clone(),
            );
            let out = uc2.execute(TaskId::new(7), "release").await.unwrap();
            assert!(matches!(out, EnsureImageOutcome::Building { .. }));
            assert_eq!(jobs.rows.lock().unwrap().len(), 2);
        });
    }

    #[test]
    fn resolve_build_context_returns_workdir_tree() {
        block(async {
            // Контекст берётся из рабочего дерева репозитория задачи.
            let images = Arc::new(InMemoryImages::default());
            let hash = ContextHash::new("h".to_string());
            let image = images
                .create(
                    TaskId::new(7),
                    "release",
                    &hash,
                    "c1",
                    "qflow/7/release:h",
                    "FROM x",
                    &BTreeMap::new(),
                )
                .await
                .unwrap();
            let tree = vec![
                ("Containerfile".to_string(), b"FROM x".to_vec()),
                ("train.py".to_string(), b"print(1)".to_vec()),
            ];
            let uc = ResolveBuildContext::new(
                images,
                Arc::new(FakeTasks(task_with("c1"))),
                Arc::new(FakeGateway {
                    containerfile: String::new(),
                    dirty: false,
                    tree: tree.clone(),
                }),
            );
            assert_eq!(uc.execute(image.id).await.unwrap(), tree);
        });
    }

    /// Гейтвей, отдающий Containerfile только по ожидаемому пути (иначе `None`) —
    /// проверяет, что путь перебазируется на каталог `qflow.yaml`.
    struct PathGateway {
        expect: &'static str,
        containerfile: &'static str,
        tree: Vec<(String, Vec<u8>)>,
    }
    #[async_trait]
    impl RepoGateway for PathGateway {
        async fn file_in_workdir(&self, _r: RepoId, p: &str) -> Result<Option<String>, AppError> {
            Ok((p == self.expect).then(|| self.containerfile.to_string()))
        }
        async fn has_uncommitted_changes(&self, _r: RepoId) -> Result<bool, AppError> {
            Ok(false)
        }
        async fn list_commits(&self, _r: RepoId) -> Result<Vec<String>, AppError> {
            unimplemented!()
        }
        async fn tree_in_workdir(&self, _r: RepoId) -> Result<Vec<(String, Vec<u8>)>, AppError> {
            Ok(self.tree.clone())
        }
    }

    fn task_in(commit: &str, config_path: &str) -> Task {
        Task {
            config_path: config_path.into(),
            ..task_with(commit)
        }
    }

    #[test]
    fn subdir_task_resolves_containerfile_relative_to_config_dir() {
        block(async {
            // qflow.yaml в подкаталоге generator/ → './Containerfile' должен
            // искаться как 'generator/Containerfile', не в корне репозитория.
            let uc = EnsureImage::new(
                Arc::new(FakeTasks(task_in("c1", "generator/qflow.yaml"))),
                Arc::new(InMemoryImages::default()),
                Arc::new(InMemoryJobs::default()),
                Arc::new(FakeRepos("c1")),
                Arc::new(PathGateway {
                    expect: "generator/Containerfile",
                    containerfile: "FROM x",
                    tree: vec![],
                }),
                Arc::new(FakeHasher),
                "",
                Arc::new(InMemoryEventPublisher::default()),
            );
            let out = uc.execute(TaskId::new(7), "release").await.unwrap();
            assert!(matches!(out, EnsureImageOutcome::Building { .. }));
        });
    }

    #[test]
    fn subdir_task_scopes_build_context_tree() {
        block(async {
            // Контекст '.' для задачи в generator/ — это поддерево generator/,
            // с префиксом, срезанным под плоский COPY.
            let images = Arc::new(InMemoryImages::default());
            let hash = ContextHash::new("h".to_string());
            let image = images
                .create(
                    TaskId::new(7),
                    "release",
                    &hash,
                    "c1",
                    "ref",
                    "FROM x",
                    &BTreeMap::new(),
                )
                .await
                .unwrap();
            let whole = vec![
                ("generator/Cargo.toml".to_string(), b"a".to_vec()),
                ("generator/src/main.rs".to_string(), b"b".to_vec()),
                ("strategy/strategy.py".to_string(), b"c".to_vec()),
            ];
            let uc = ResolveBuildContext::new(
                images,
                Arc::new(FakeTasks(task_in("c1", "generator/qflow.yaml"))),
                Arc::new(FakeGateway {
                    containerfile: String::new(),
                    dirty: false,
                    tree: whole,
                }),
            );
            let scoped = uc.execute(image.id).await.unwrap();
            assert_eq!(
                scoped,
                vec![
                    ("Cargo.toml".to_string(), b"a".to_vec()),
                    ("src/main.rs".to_string(), b"b".to_vec()),
                ]
            );
        });
    }

    #[test]
    fn subdir_build_key_ignores_sibling_dirs() {
        block(async {
            // Воспроизводимый ключ задачи в generator/ считается от поддерева
            // generator/; правка соседнего strategy/ не пересобирает образ.
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let ensure_with = |tree: Vec<(String, Vec<u8>)>| {
                EnsureImage::new(
                    Arc::new(FakeTasks(task_in("c1", "generator/qflow.yaml"))),
                    images.clone(),
                    jobs.clone(),
                    Arc::new(FakeRepos("c1")),
                    Arc::new(PathGateway {
                        expect: "generator/Containerfile",
                        containerfile: "FROM x",
                        tree,
                    }),
                    Arc::new(FakeHasher),
                    "",
                    Arc::new(InMemoryEventPublisher::default()),
                )
            };
            let id = match ensure_with(vec![
                ("generator/src/main.rs".into(), b"code".to_vec()),
                ("strategy/strategy.py".into(), b"v1".to_vec()),
            ])
            .execute(TaskId::new(7), "release")
            .await
            .unwrap()
            {
                EnsureImageOutcome::Building { image, .. } => image.id,
                _ => panic!(),
            };
            images
                .set_status(id, ImageStatus::Ready, None)
                .await
                .unwrap();
            // Сосед strategy/ изменился, generator/ — нет → переиспользование.
            let out = ensure_with(vec![
                ("generator/src/main.rs".into(), b"code".to_vec()),
                ("strategy/strategy.py".into(), b"v2-changed".to_vec()),
            ])
            .execute(TaskId::new(7), "release")
            .await
            .unwrap();
            assert!(matches!(out, EnsureImageOutcome::Reused(_)));
        });
    }

    #[test]
    fn image_ref_is_prefixed_with_registry_host() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let uc = EnsureImage::new(
                Arc::new(FakeTasks(task_with("c1"))),
                images.clone(),
                jobs,
                Arc::new(FakeRepos("c1")),
                Arc::new(FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: vec![],
                }),
                Arc::new(FakeHasher),
                "localhost:5000",
                Arc::new(InMemoryEventPublisher::default()),
            );
            match uc.execute(TaskId::new(7), "release").await.unwrap() {
                EnsureImageOutcome::Building { image, .. } => {
                    let r = image.image_ref.unwrap();
                    assert!(
                        r.starts_with("localhost:5000/qflow/7/release:"),
                        "ссылка без хоста реестра: {r}"
                    );
                }
                _ => panic!("ожидалась сборка"),
            }
        });
    }

    #[test]
    fn cancel_build_marks_image_and_job_failed() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let events = Arc::new(InMemoryEventPublisher::default());
            let image = images
                .create(
                    TaskId::new(7),
                    "release",
                    &ContextHash::new("h".to_string()),
                    "c1",
                    "ref",
                    "FROM x",
                    &BTreeMap::new(),
                )
                .await
                .unwrap();
            let job = jobs
                .enqueue(JobType::Build, Some(image.id), None, &[])
                .await
                .unwrap();

            let uc = CancelImageBuild::new(images.clone(), jobs.clone(), events.clone());
            uc.execute(image.id).await.unwrap();

            assert_eq!(
                images.find(image.id).await.unwrap().unwrap().status,
                ImageStatus::Failed
            );
            assert_eq!(
                jobs.rows
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|j| j.id == job.id)
                    .unwrap()
                    .status,
                JobStatus::Failed
            );
            let published = events.events.lock().unwrap();
            assert!(matches!(published.last(), Some(AppEvent::ImageChanged(_))));
        });
    }

    #[test]
    fn cancel_ready_image_is_conflict() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let events = Arc::new(InMemoryEventPublisher::default());
            let image = images
                .create(
                    TaskId::new(7),
                    "release",
                    &ContextHash::new("h".to_string()),
                    "c1",
                    "ref",
                    "FROM x",
                    &BTreeMap::new(),
                )
                .await
                .unwrap();
            images
                .set_status(image.id, ImageStatus::Ready, None)
                .await
                .unwrap();

            let uc = CancelImageBuild::new(images, jobs, events);
            let err = uc.execute(image.id).await.unwrap_err();
            assert!(matches!(err, AppError::Conflict(_)));
        });
    }

    #[test]
    fn cancel_missing_image_is_not_found() {
        block(async {
            let images = Arc::new(InMemoryImages::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let events = Arc::new(InMemoryEventPublisher::default());

            let uc = CancelImageBuild::new(images, jobs, events);
            let err = uc.execute(ImageId::new(99)).await.unwrap_err();
            assert!(matches!(err, AppError::NotFound(_)));
        });
    }

    struct FakeReposNone;
    #[async_trait]
    impl RepoRepository for FakeReposNone {
        async fn create(
            &self,
            _o: qflow_domain::ids::UserId,
            _n: &str,
            _p: &str,
            _c: &str,
        ) -> Result<qflow_domain::repository::Repository, AppError> {
            unimplemented!()
        }
        async fn list(
            &self,
            _o: qflow_domain::ids::UserId,
        ) -> Result<Vec<qflow_domain::repository::Repository>, AppError> {
            unimplemented!()
        }
        async fn find(
            &self,
            _id: RepoId,
        ) -> Result<Option<qflow_domain::repository::Repository>, AppError> {
            Ok(None)
        }
        async fn update_commit(&self, _id: RepoId, _c: &str) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn set_status(
            &self,
            _id: RepoId,
            _s: qflow_domain::repository::RepoStatus,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
    }

    fn task_no_containerfile() -> Task {
        Task {
            config: TaskConfig {
                build: BuildSpec {
                    containerfile: None,
                    context: None,
                    args: BTreeMap::new(),
                },
                ..task_with("c1").config
            },
            ..task_with("c1")
        }
    }

    #[test]
    fn ensure_image_fails_when_profile_has_no_containerfile() {
        block(async {
            let uc = EnsureImage::new(
                Arc::new(FakeTasks(task_no_containerfile())),
                Arc::new(InMemoryImages::default()),
                Arc::new(InMemoryJobs::default()),
                Arc::new(FakeRepos("c1")),
                Arc::new(FakeGateway::default()),
                Arc::new(FakeHasher),
                "",
                Arc::new(InMemoryEventPublisher::default()),
            );
            let err = uc.execute(TaskId::new(7), "release").await.unwrap_err();
            assert!(matches!(err, AppError::InvalidConfig(_)));
        });
    }

    #[test]
    fn ensure_image_fails_when_containerfile_not_in_workdir() {
        block(async {
            // PathGateway returns None for any path other than its `expect`.
            let uc = EnsureImage::new(
                Arc::new(FakeTasks(task_with("c1"))),
                Arc::new(InMemoryImages::default()),
                Arc::new(InMemoryJobs::default()),
                Arc::new(FakeRepos("c1")),
                Arc::new(PathGateway {
                    expect: "NONEXISTENT",
                    containerfile: "FROM x",
                    tree: vec![],
                }),
                Arc::new(FakeHasher),
                "",
                Arc::new(InMemoryEventPublisher::default()),
            );
            let err = uc.execute(TaskId::new(7), "release").await.unwrap_err();
            assert!(matches!(err, AppError::InvalidConfig(_)));
        });
    }

    #[test]
    fn ensure_image_fails_when_repo_not_found() {
        block(async {
            let uc = EnsureImage::new(
                Arc::new(FakeTasks(task_with("c1"))),
                Arc::new(InMemoryImages::default()),
                Arc::new(InMemoryJobs::default()),
                Arc::new(FakeReposNone),
                Arc::new(FakeGateway {
                    containerfile: "FROM x".into(),
                    dirty: false,
                    tree: vec![],
                }),
                Arc::new(FakeHasher),
                "",
                Arc::new(InMemoryEventPublisher::default()),
            );
            let err = uc.execute(TaskId::new(7), "release").await.unwrap_err();
            assert!(matches!(err, AppError::NotFound(_)));
        });
    }
}
