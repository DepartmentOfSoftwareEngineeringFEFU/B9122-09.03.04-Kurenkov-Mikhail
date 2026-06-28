//! Use-case'ы исполнения запусков: создание запуска с валидацией параметров и
//! обеспечением образа, управление жизненным циклом (stop/pause/resume), выдача
//! контекста исполнения узлу, чтение запусков и журналов.
//!
//! Авто-цепочка build→run: если образ ещё собирается, запуск остаётся `Created`, а
//! run-задание ставится в очередь планировщиком по завершении сборки
//! (см. [`crate::scheduler::ReportJobStatus`]).

use crate::error::AppError;
use crate::events::{AppEvent, EventPublisher};
use crate::images::{EnsureImage, EnsureImageOutcome};
use crate::ports::{
    Clock, ImageRepository, JobQueue, RepoGateway, RepoRepository, RunRepository, TaskRepository,
    TokenService,
};
use qflow_domain::ids::{RunId, TaskId};
use qflow_domain::job::JobType;
use qflow_domain::parameter::ParamValue;
use qflow_domain::run::{Initiator, Run, RunStatus};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Создаёт запуск задачи: валидирует параметры, обеспечивает образ, фиксирует
/// контекст исполнения и (если образ готов) ставит run-задание в очередь.
pub struct CreateRun {
    tasks: Arc<dyn TaskRepository>,
    runs: Arc<dyn RunRepository>,
    jobs: Arc<dyn JobQueue>,
    repos: Arc<dyn RepoRepository>,
    gateway: Arc<dyn RepoGateway>,
    ensure_image: Arc<EnsureImage>,
    events: Arc<dyn EventPublisher>,
}

impl CreateRun {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tasks: Arc<dyn TaskRepository>,
        runs: Arc<dyn RunRepository>,
        jobs: Arc<dyn JobQueue>,
        repos: Arc<dyn RepoRepository>,
        gateway: Arc<dyn RepoGateway>,
        ensure_image: Arc<EnsureImage>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            tasks,
            runs,
            jobs,
            repos,
            gateway,
            ensure_image,
            events,
        }
    }

    pub async fn execute(
        &self,
        task_id: TaskId,
        profile_name: &str,
        parameters: BTreeMap<String, ParamValue>,
    ) -> Result<Run, AppError> {
        self.execute_with_initiator(task_id, profile_name, parameters, None)
            .await
    }

    /// Как [`Self::execute`], но фиксирует инициатора запуска: пользователя
    /// (ручное создание, [`Initiator::User`]) или родительский запуск конвейера
    /// ([`Initiator::Run`], см. [`crate::sdk::InitiateNestedRun`]).
    pub async fn execute_with_initiator(
        &self,
        task_id: TaskId,
        profile_name: &str,
        parameters: BTreeMap<String, ParamValue>,
        initiator: Option<Initiator>,
    ) -> Result<Run, AppError> {
        let task = self
            .tasks
            .find(task_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("задача {}", task_id.value())))?;
        let resolved = task.config.resolve(profile_name)?;
        let validated = task.config.parameters.validate(parameters)?;

        // Обеспечиваем образ (внутри — отказ при грязном дереве для воспроизводимого
        // профиля и постановка build-задания при необходимости).
        let outcome = self.ensure_image.execute(task_id, profile_name).await?;
        let (image, ready) = match outcome {
            EnsureImageOutcome::Reused(image) => (image, true),
            EnsureImageOutcome::Building { image, .. } => (image, false),
        };

        // Provenance: текущий коммит и чистота рабочего дерева на момент запуска.
        // Запуск воспроизводим, только если профиль без монтирований И дерево чистое.
        let repository =
            self.repos.find(task.repo_id).await?.ok_or_else(|| {
                AppError::NotFound(format!("репозиторий {}", task.repo_id.value()))
            })?;
        let is_dirty = self.gateway.has_uncommitted_changes(task.repo_id).await?;

        let labels = resolved.labels.clone().unwrap_or_default();
        let mut run = self
            .runs
            .create(
                task_id,
                Some(image.id),
                profile_name,
                &repository.current_commit,
                is_dirty,
                resolved.is_reproducible() && !is_dirty,
                &validated,
                &labels,
                initiator,
            )
            .await?;

        if ready {
            self.jobs
                .enqueue(JobType::Run, None, Some(run.id), &labels)
                .await?;
            self.runs
                .set_status(run.id, RunStatus::Queued, None, None)
                .await?;
            run.status = RunStatus::Queued;
        }
        self.events.publish(AppEvent::RunCreated(run.clone()));
        Ok(run)
    }
}

/// Перезапускает терминальный запуск: создаёт новый запуск той же задачи с теми же
/// профилем и параметрами. Делегирует [`CreateRun`] (образ переобеспечивается, run-задание
/// ставится по готовности). Незавершённый запуск перезапустить нельзя — конфликт.
pub struct RestartRun {
    runs: Arc<dyn RunRepository>,
    create_run: Arc<CreateRun>,
}

impl RestartRun {
    pub fn new(runs: Arc<dyn RunRepository>, create_run: Arc<CreateRun>) -> Self {
        Self { runs, create_run }
    }
    /// `initiator` — кто перезапустил (обычно [`Initiator::User`] из claims):
    /// фиксируется как инициатор нового запуска.
    pub async fn execute(&self, id: RunId, initiator: Option<Initiator>) -> Result<Run, AppError> {
        let original = load(&self.runs, id).await?;
        if !original.status.is_terminal() {
            return Err(AppError::Conflict(format!(
                "запуск {} не завершён — перезапуск недоступен",
                id.value()
            )));
        }
        self.create_run
            .execute_with_initiator(
                original.task_id,
                &original.profile_name,
                original.parameters,
                initiator,
            )
            .await
    }
}

/// Завершает запуск отменой (stop).
pub struct StopRun {
    runs: Arc<dyn RunRepository>,
    clock: Arc<dyn Clock>,
    events: Arc<dyn EventPublisher>,
}

impl StopRun {
    pub fn new(
        runs: Arc<dyn RunRepository>,
        clock: Arc<dyn Clock>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            runs,
            clock,
            events,
        }
    }
    pub async fn execute(&self, id: RunId) -> Result<(), AppError> {
        let run = load(&self.runs, id).await?;
        run.status.transition(RunStatus::Cancelled)?;
        self.runs
            .set_status(id, RunStatus::Cancelled, None, Some(self.clock.now()))
            .await?;
        let run = load(&self.runs, id).await?;
        self.events.publish(AppEvent::RunChanged(run));
        Ok(())
    }
}

/// Приостанавливает исполняющийся запуск.
pub struct PauseRun {
    runs: Arc<dyn RunRepository>,
    events: Arc<dyn EventPublisher>,
}

impl PauseRun {
    pub fn new(runs: Arc<dyn RunRepository>, events: Arc<dyn EventPublisher>) -> Self {
        Self { runs, events }
    }
    pub async fn execute(&self, id: RunId) -> Result<(), AppError> {
        let run = load(&self.runs, id).await?;
        run.status.transition(RunStatus::Paused)?;
        self.runs
            .set_status(id, RunStatus::Paused, None, None)
            .await?;
        let run = load(&self.runs, id).await?;
        self.events.publish(AppEvent::RunChanged(run));
        Ok(())
    }
}

/// Возобновляет приостановленный запуск.
pub struct ResumeRun {
    runs: Arc<dyn RunRepository>,
    events: Arc<dyn EventPublisher>,
}

impl ResumeRun {
    pub fn new(runs: Arc<dyn RunRepository>, events: Arc<dyn EventPublisher>) -> Self {
        Self { runs, events }
    }
    pub async fn execute(&self, id: RunId) -> Result<(), AppError> {
        let run = load(&self.runs, id).await?;
        run.status.transition(RunStatus::Running)?;
        self.runs
            .set_status(id, RunStatus::Running, None, None)
            .await?;
        let run = load(&self.runs, id).await?;
        self.events.publish(AppEvent::RunChanged(run));
        Ok(())
    }
}

/// Возвращает запуск по идентификатору.
pub struct GetRun {
    runs: Arc<dyn RunRepository>,
}

impl GetRun {
    pub fn new(runs: Arc<dyn RunRepository>) -> Self {
        Self { runs }
    }
    pub async fn execute(&self, id: RunId) -> Result<Run, AppError> {
        load(&self.runs, id).await
    }
}

/// Возвращает запуски задачи.
pub struct ListRuns {
    runs: Arc<dyn RunRepository>,
}

impl ListRuns {
    pub fn new(runs: Arc<dyn RunRepository>) -> Self {
        Self { runs }
    }
    pub async fn execute(&self, task: TaskId) -> Result<Vec<Run>, AppError> {
        self.runs.list_by_task(task).await
    }
}

/// Возвращает идентификаторы версий, произведённых запуском (его выходы).
pub struct ListRunOutputs {
    runs: Arc<dyn RunRepository>,
}

impl ListRunOutputs {
    pub fn new(runs: Arc<dyn RunRepository>) -> Self {
        Self { runs }
    }
    pub async fn execute(&self, id: RunId) -> Result<Vec<qflow_domain::ids::VersionId>, AppError> {
        self.runs.list_outputs(id).await
    }
}

/// Возвращает идентификаторы версий, потреблённых запуском (его входы).
pub struct ListRunInputs {
    runs: Arc<dyn RunRepository>,
}

impl ListRunInputs {
    pub fn new(runs: Arc<dyn RunRepository>) -> Self {
        Self { runs }
    }
    pub async fn execute(&self, id: RunId) -> Result<Vec<qflow_domain::ids::VersionId>, AppError> {
        self.runs.list_inputs(id).await
    }
}

/// Возвращает журнал исполнения запуска.
pub struct GetRunLogs {
    runs: Arc<dyn RunRepository>,
}

impl GetRunLogs {
    pub fn new(runs: Arc<dyn RunRepository>) -> Self {
        Self { runs }
    }
    pub async fn execute(&self, id: RunId) -> Result<Vec<String>, AppError> {
        load(&self.runs, id).await?;
        self.runs.logs(id).await
    }
}

pub struct DeleteRun {
    runs: Arc<dyn RunRepository>,
}

impl DeleteRun {
    pub fn new(runs: Arc<dyn RunRepository>) -> Self {
        Self { runs }
    }
    pub async fn execute(&self, id: RunId) -> Result<(), AppError> {
        if !self.runs.delete(id).await? {
            return Err(AppError::NotFound("запуск не найден".into()));
        }
        Ok(())
    }
}

/// Контекст исполнения запуска для выдачи узлу.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunExecution {
    /// Глобальный uuid запуска: имя контейнера и каталога вывода на узле.
    pub run_uuid: String,
    pub image_ref: String,
    pub command: Option<Vec<String>>,
    pub workdir: Option<String>,
    pub env: BTreeMap<String, String>,
    pub mounts: Vec<(String, String)>,
    /// Токен, ограниченный контекстом запуска: прокидывается в контейнер для
    /// обращений кода задачи к SDK (глава3 §3.2.5).
    pub run_token: String,
}

/// Собирает контекст исполнения запуска (образ, команда, окружение, монтирования,
/// run-scoped токен) из зафиксированных параметров и эффективного профиля задачи.
pub struct ResolveRunExecution {
    runs: Arc<dyn RunRepository>,
    tasks: Arc<dyn TaskRepository>,
    images: Arc<dyn ImageRepository>,
    tokens: Arc<dyn TokenService>,
    /// Корень каталогов вывода запусков на хосте: `{run_files_dir}/{run_uuid}`
    /// монтируется в контейнер как [`RUN_OUTPUT_TARGET`].
    run_files_dir: String,
}

/// Точка монтирования каталога вывода запуска внутри контейнера. Код задачи
/// пишет файлы сюда (env `QFLOW_RUN_DIR`); сервер раздаёт их `GET /runs/{id}/file/{path}`.
pub const RUN_OUTPUT_TARGET: &str = "/qflow/out";

impl ResolveRunExecution {
    pub fn new(
        runs: Arc<dyn RunRepository>,
        tasks: Arc<dyn TaskRepository>,
        images: Arc<dyn ImageRepository>,
        tokens: Arc<dyn TokenService>,
        run_files_dir: impl Into<String>,
    ) -> Self {
        Self {
            runs,
            tasks,
            images,
            tokens,
            run_files_dir: run_files_dir.into(),
        }
    }

    pub async fn execute(&self, run_id: RunId) -> Result<RunExecution, AppError> {
        let run = load(&self.runs, run_id).await?;
        let task = self
            .tasks
            .find(run.task_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("задача {}", run.task_id.value())))?;
        let resolved = task.config.resolve(&run.profile_name)?;

        let image_id = run
            .image_id
            .ok_or_else(|| AppError::Conflict(format!("запуск {} без образа", run_id.value())))?;
        let image = self
            .images
            .find(image_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("образ {}", image_id.value())))?;
        let image_ref = image
            .image_ref
            .ok_or_else(|| AppError::Conflict(format!("образ {} без ссылки", image_id.value())))?;

        // Параметры запуска прокидываются как переменные окружения поверх env профиля.
        let mut env = resolved.env.clone();
        for (name, value) in &run.parameters {
            env.insert(name.clone(), param_to_string(value));
        }
        let mut mounts: Vec<(String, String)> = resolved
            .mounts
            .iter()
            .map(|m| (m.source.clone(), m.target.clone()))
            .collect();
        // Каталог вывода запуска: монтируем `{run_files_dir}/{run_uuid}` в контейнер,
        // код задачи пишет туда файлы (без сети), сервер раздаёт их из того же
        // каталога. Каталог именуется глобальным uuid запуска (стабилен, не зависит
        // от внутреннего id). Добавляем для всех профилей — рантайм-вывод не влияет
        // на воспроизводимость сборки.
        let run_dir = format!("{}/{}", self.run_files_dir, run.uuid);
        mounts.push((run_dir, RUN_OUTPUT_TARGET.to_string()));
        env.insert("QFLOW_RUN_DIR".to_string(), RUN_OUTPUT_TARGET.to_string());

        // Run-scoped токен для кода задачи: привязан к запуску и его проекту.
        let run_token = self.tokens.issue_run_scoped(run_id, task.project_id)?;

        Ok(RunExecution {
            run_uuid: run.uuid,
            image_ref,
            command: resolved.command.clone(),
            workdir: resolved.workdir.clone(),
            env,
            mounts,
            run_token,
        })
    }
}

/// Строковое представление значения параметра для передачи в окружение контейнера.
fn param_to_string(value: &ParamValue) -> String {
    match value {
        ParamValue::Int(i) => i.to_string(),
        ParamValue::Float(f) => f.to_string(),
        ParamValue::Bool(b) => b.to_string(),
        ParamValue::String(s) => s.clone(),
    }
}

async fn load(runs: &Arc<dyn RunRepository>, id: RunId) -> Result<Run, AppError> {
    runs.find(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("запуск {}", id.value())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::InMemoryEventPublisher;
    use crate::ports::{Hasher, ImageRepository, RepoGateway};
    use async_trait::async_trait;
    use qflow_domain::ids::{ContextHash, ImageId, JobId, NodeId, ProjectId, RepoId, UserId};
    use qflow_domain::image::{Image, ImageStatus};
    use qflow_domain::job::{Job, JobStatus};
    use qflow_domain::parameter::{ParamType, ParameterSchema, ParameterSpec};
    use qflow_domain::task::{BuildSpec, ProfileSpec, RunSpec, Task, TaskConfig};
    use std::sync::Mutex;
    use std::time::SystemTime;

    fn block<F: std::future::Future>(f: F) -> F::Output {
        pollster::block_on(f)
    }

    fn task() -> Task {
        Task {
            id: TaskId::new(1),
            project_id: ProjectId::new(1),
            repo_id: RepoId::new(1),
            commit: "c1".into(),
            config_path: "qflow.yaml".into(),
            config: TaskConfig {
                name: "strategies/train".into(),
                description: None,
                build: BuildSpec {
                    containerfile: Some("./Containerfile".into()),
                    context: Some(".".into()),
                    args: BTreeMap::new(),
                },
                run: RunSpec {
                    command: Some(vec!["python".into(), "train.py".into()]),
                    workdir: Some("/app".into()),
                    env: BTreeMap::new(),
                    labels: Some(vec!["cpu".into()]),
                },
                parameters: ParameterSchema {
                    params: vec![ParameterSpec {
                        name: "epochs".into(),
                        description: None,
                        ty: ParamType::Int,
                        min: Some(1.0),
                        max: Some(100.0),
                        default: Some(ParamValue::Int(10)),
                    }],
                },
                profiles: vec![ProfileSpec {
                    name: "release".into(),
                    build: BuildSpec::default(),
                    run: RunSpec::default(),
                    mounts: vec![],
                }],
                window: None,
            },
        }
    }

    #[derive(Clone)]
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
    struct InMemoryRuns {
        rows: Mutex<Vec<Run>>,
        logs: Mutex<Vec<(RunId, Vec<String>)>>,
        outputs: Mutex<Vec<(RunId, qflow_domain::ids::VersionId)>>,
        inputs: Mutex<Vec<(RunId, qflow_domain::ids::VersionId)>>,
    }
    #[async_trait]
    impl RunRepository for InMemoryRuns {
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
            let mut rows = self.rows.lock().unwrap();
            let n = rows.len() as i64 + 1;
            let run = Run {
                id: RunId::new(n),
                uuid: format!("uuid-{n}"),
                task_id: task,
                task_run_number: n,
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
            };
            rows.push(run.clone());
            Ok(run)
        }
        async fn add_output(
            &self,
            run: RunId,
            version: qflow_domain::ids::VersionId,
        ) -> Result<(), AppError> {
            self.outputs.lock().unwrap().push((run, version));
            Ok(())
        }
        async fn list_outputs(
            &self,
            run: RunId,
        ) -> Result<Vec<qflow_domain::ids::VersionId>, AppError> {
            Ok(self
                .outputs
                .lock()
                .unwrap()
                .iter()
                .filter(|(r, _)| *r == run)
                .map(|(_, v)| *v)
                .collect())
        }
        async fn add_input(
            &self,
            run: RunId,
            version: qflow_domain::ids::VersionId,
        ) -> Result<(), AppError> {
            self.inputs.lock().unwrap().push((run, version));
            Ok(())
        }
        async fn list_inputs(
            &self,
            run: RunId,
        ) -> Result<Vec<qflow_domain::ids::VersionId>, AppError> {
            Ok(self
                .inputs
                .lock()
                .unwrap()
                .iter()
                .filter(|(r, _)| *r == run)
                .map(|(_, v)| *v)
                .collect())
        }
        async fn find(&self, id: RunId) -> Result<Option<Run>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.id == id)
                .cloned())
        }
        async fn list_by_task(&self, task: TaskId) -> Result<Vec<Run>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.task_id == task)
                .cloned()
                .collect())
        }
        async fn set_status(
            &self,
            id: RunId,
            status: RunStatus,
            started_at: Option<SystemTime>,
            finished_at: Option<SystemTime>,
        ) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(r) = rows.iter_mut().find(|r| r.id == id) {
                r.status = status;
                if started_at.is_some() {
                    r.started_at = started_at;
                }
                if finished_at.is_some() {
                    r.finished_at = finished_at;
                }
            }
            Ok(())
        }
        async fn append_logs(&self, id: RunId, lines: &[String]) -> Result<(), AppError> {
            let mut logs = self.logs.lock().unwrap();
            if let Some(entry) = logs.iter_mut().find(|(rid, _)| *rid == id) {
                entry.1.extend_from_slice(lines);
            } else {
                logs.push((id, lines.to_vec()));
            }
            Ok(())
        }
        async fn logs(&self, id: RunId) -> Result<Vec<String>, AppError> {
            Ok(self
                .logs
                .lock()
                .unwrap()
                .iter()
                .find(|(rid, _)| *rid == id)
                .map(|(_, l)| l.clone())
                .unwrap_or_default())
        }
        async fn pending_for_image(&self, image_id: ImageId) -> Result<Vec<Run>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.image_id == Some(image_id) && r.status == RunStatus::Created)
                .cloned()
                .collect())
        }
        async fn delete(&self, id: RunId) -> Result<bool, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let before = rows.len();
            rows.retain(|r| r.id != id);
            Ok(rows.len() < before)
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
            run_id: Option<RunId>,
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
        async fn update(&self, _id: JobId, _s: JobStatus) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn find(&self, _id: JobId) -> Result<Option<Job>, AppError> {
            unimplemented!()
        }
        async fn requeue_assigned_to(&self, _n: &[NodeId]) -> Result<u64, AppError> {
            unimplemented!()
        }
        async fn find_active_by_image(&self, _i: ImageId) -> Result<Option<Job>, AppError> {
            unimplemented!()
        }
    }

    /// Образы: `find_by_key` управляется флагом готовности для выбора пути reuse|build.
    struct FakeImages {
        ready: bool,
        rows: Mutex<Vec<Image>>,
    }
    impl FakeImages {
        fn new(ready: bool) -> Self {
            Self {
                ready,
                rows: Mutex::new(Vec::new()),
            }
        }
        fn image(id: i64, status: ImageStatus) -> Image {
            Image {
                id: ImageId::new(id),
                uuid: format!("img-uuid-{id}"),
                task_id: TaskId::new(1),
                task_image_number: id,
                profile_name: "release".into(),
                context_hash: ContextHash::new("h"),
                image_ref: Some("qflow/1/release:abc".into()),
                commit: "c1".into(),
                status,
                started_at: None,
                finished_at: None,
            }
        }
    }
    #[async_trait]
    impl ImageRepository for FakeImages {
        async fn find_by_key(
            &self,
            _t: TaskId,
            _p: &str,
            _h: &ContextHash,
        ) -> Result<Option<Image>, AppError> {
            if self.ready {
                Ok(Some(Self::image(1, ImageStatus::Ready)))
            } else {
                Ok(None)
            }
        }
        async fn create(
            &self,
            _t: TaskId,
            _p: &str,
            _h: &ContextHash,
            _c: &str,
            _r: &str,
            _cf: &str,
            _a: &BTreeMap<String, String>,
        ) -> Result<Image, AppError> {
            let img = Self::image(2, ImageStatus::Pending);
            self.rows.lock().unwrap().push(img.clone());
            Ok(img)
        }
        async fn set_status(
            &self,
            _id: ImageId,
            _s: ImageStatus,
            _r: Option<&str>,
        ) -> Result<(), AppError> {
            Ok(())
        }
        async fn find(&self, id: ImageId) -> Result<Option<Image>, AppError> {
            Ok(Some(Self::image(id.value(), ImageStatus::Ready)))
        }
        async fn list_by_task(&self, _task: TaskId) -> Result<Vec<Image>, AppError> {
            Ok(Vec::new())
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
    struct FakeGateway {
        dirty: bool,
    }
    #[async_trait]
    impl RepoGateway for FakeGateway {
        async fn file_in_workdir(&self, _r: RepoId, _p: &str) -> Result<Option<String>, AppError> {
            Ok(Some("FROM scratch".into()))
        }
        async fn has_uncommitted_changes(&self, _r: RepoId) -> Result<bool, AppError> {
            Ok(self.dirty)
        }
        async fn list_commits(&self, _r: RepoId) -> Result<Vec<String>, AppError> {
            Ok(vec![])
        }
        async fn tree_in_workdir(&self, _r: RepoId) -> Result<Vec<(String, Vec<u8>)>, AppError> {
            Ok(vec![])
        }
    }

    /// Фейковое хранилище репозиториев: репозиторий с фиксированным коммитом.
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
            format!("{:016x}", bytes.len())
        }
    }

    struct FixedClock(SystemTime);
    impl Clock for FixedClock {
        fn now(&self) -> SystemTime {
            self.0
        }
    }

    fn ensure_image(ready: bool, jobs: Arc<InMemoryJobs>) -> Arc<EnsureImage> {
        Arc::new(EnsureImage::new(
            Arc::new(FakeTasks(task())),
            Arc::new(FakeImages::new(ready)),
            jobs,
            Arc::new(FakeRepos("c1")),
            Arc::new(FakeGateway::default()),
            Arc::new(FakeHasher),
            "",
            Arc::new(InMemoryEventPublisher::default()),
        ))
    }

    /// `CreateRun` с фейками; `dirty` — состояние рабочего дерева.
    fn create_run(
        runs: Arc<InMemoryRuns>,
        jobs: Arc<InMemoryJobs>,
        ready: bool,
        dirty: bool,
        events: Arc<dyn EventPublisher>,
    ) -> CreateRun {
        CreateRun::new(
            Arc::new(FakeTasks(task())),
            runs,
            jobs.clone(),
            Arc::new(FakeRepos("c1")),
            Arc::new(FakeGateway { dirty }),
            ensure_image(ready, jobs),
            events,
        )
    }

    #[test]
    fn create_run_with_ready_image_enqueues_run_job() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let runs = Arc::new(InMemoryRuns::default());
            let events = Arc::new(InMemoryEventPublisher::default());
            let uc = create_run(runs.clone(), jobs.clone(), true, false, events.clone());

            let run = uc
                .execute(TaskId::new(1), "release", BTreeMap::new())
                .await
                .unwrap();
            assert_eq!(run.status, RunStatus::Queued);
            // provenance: чистое дерево, профиль release воспроизводим
            assert_eq!(run.commit, "c1");
            assert!(!run.is_dirty);
            assert!(run.is_reproducible);
            // дефолт параметра применён
            assert_eq!(run.parameters.get("epochs"), Some(&ParamValue::Int(10)));
            // в очереди ровно одно run-задание
            let rows = jobs.rows.lock().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].job_type, JobType::Run);
            assert_eq!(rows[0].run_id, Some(run.id));
            drop(rows);
            // событие RunCreated с финальным статусом (Queued)
            let published = events.events.lock().unwrap();
            assert_eq!(published.len(), 1);
            match &published[0] {
                AppEvent::RunCreated(r) => {
                    assert_eq!(r.id, run.id);
                    assert_eq!(r.status, RunStatus::Queued);
                }
                other => panic!("unexpected event: {other:?}"),
            }
        });
    }

    #[test]
    fn create_run_records_user_initiator() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let runs = Arc::new(InMemoryRuns::default());
            let uc = create_run(
                runs,
                jobs,
                true,
                false,
                Arc::new(InMemoryEventPublisher::default()),
            );
            // Пользовательский запуск фиксирует инициатора-пользователя.
            let run = uc
                .execute_with_initiator(
                    TaskId::new(1),
                    "release",
                    BTreeMap::new(),
                    Some(Initiator::User(UserId::new(42))),
                )
                .await
                .unwrap();
            assert_eq!(run.initiator, Some(Initiator::User(UserId::new(42))));
        });
    }

    #[test]
    fn create_run_with_building_image_stays_created() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let runs = Arc::new(InMemoryRuns::default());
            let uc = create_run(
                runs.clone(),
                jobs.clone(),
                false,
                false,
                Arc::new(InMemoryEventPublisher::default()),
            );

            let run = uc
                .execute(TaskId::new(1), "release", BTreeMap::new())
                .await
                .unwrap();
            assert_eq!(run.status, RunStatus::Created);
            // build-задание поставлено EnsureImage, run-задание — нет
            let rows = jobs.rows.lock().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].job_type, JobType::Build);
        });
    }

    #[test]
    fn create_run_rejects_out_of_range_parameter() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let runs = Arc::new(InMemoryRuns::default());
            let uc = create_run(
                runs,
                jobs,
                true,
                false,
                Arc::new(InMemoryEventPublisher::default()),
            );
            let mut params = BTreeMap::new();
            params.insert("epochs".to_string(), ParamValue::Int(9999));
            let err = uc.execute(TaskId::new(1), "release", params).await;
            assert!(matches!(err, Err(AppError::Domain(_))));
        });
    }

    #[test]
    fn create_run_on_dirty_tree_records_dirty_and_not_reproducible() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let runs = Arc::new(InMemoryRuns::default());
            let uc = create_run(
                runs,
                jobs,
                true,
                true,
                Arc::new(InMemoryEventPublisher::default()),
            );

            let run = uc
                .execute(TaskId::new(1), "release", BTreeMap::new())
                .await
                .unwrap();
            // Грязное дерево не блокирует запуск, но фиксируется в provenance.
            assert!(run.is_dirty);
            assert!(!run.is_reproducible);
        });
    }

    #[test]
    fn pause_resume_stop_follow_state_machine() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let clock = Arc::new(FixedClock(SystemTime::now()));
            // создаём запуск в статусе Running вручную
            let run = runs
                .create(
                    TaskId::new(1),
                    Some(ImageId::new(1)),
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
            runs.set_status(run.id, RunStatus::Queued, None, None)
                .await
                .unwrap();
            runs.set_status(run.id, RunStatus::Running, None, None)
                .await
                .unwrap();

            let events = Arc::new(InMemoryEventPublisher::default());

            PauseRun::new(runs.clone(), events.clone())
                .execute(run.id)
                .await
                .unwrap();
            assert_eq!(
                runs.find(run.id).await.unwrap().unwrap().status,
                RunStatus::Paused
            );
            ResumeRun::new(runs.clone(), events.clone())
                .execute(run.id)
                .await
                .unwrap();
            assert_eq!(
                runs.find(run.id).await.unwrap().unwrap().status,
                RunStatus::Running
            );
            StopRun::new(runs.clone(), clock, events.clone())
                .execute(run.id)
                .await
                .unwrap();
            assert_eq!(
                runs.find(run.id).await.unwrap().unwrap().status,
                RunStatus::Cancelled
            );

            // RunChanged опубликован для каждого перехода с актуальным статусом
            let published = events.events.lock().unwrap();
            assert_eq!(published.len(), 3);
            let statuses: Vec<RunStatus> = published
                .iter()
                .map(|e| match e {
                    AppEvent::RunChanged(r) => r.status,
                    other => panic!("unexpected event: {other:?}"),
                })
                .collect();
            assert_eq!(
                statuses,
                vec![RunStatus::Paused, RunStatus::Running, RunStatus::Cancelled]
            );
        });
    }

    #[test]
    fn pause_rejected_when_not_running() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let run = runs
                .create(
                    TaskId::new(1),
                    Some(ImageId::new(1)),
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
            let events = Arc::new(InMemoryEventPublisher::default());
            // статус Created → Paused недопустим
            let err = PauseRun::new(runs.clone(), events.clone())
                .execute(run.id)
                .await;
            assert!(matches!(err, Err(AppError::Domain(_))));
            // событие не публикуется при ошибке
            assert!(events.events.lock().unwrap().is_empty());
        });
    }

    #[test]
    fn restart_terminal_run_creates_new_run() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let runs = Arc::new(InMemoryRuns::default());
            // исходный запуск в терминальном статусе (отменён)
            let original = runs
                .create(
                    TaskId::new(1),
                    Some(ImageId::new(1)),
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
            runs.set_status(original.id, RunStatus::Cancelled, None, None)
                .await
                .unwrap();

            let create = Arc::new(create_run(
                runs.clone(),
                jobs.clone(),
                true,
                false,
                Arc::new(InMemoryEventPublisher::default()),
            ));
            let uc = RestartRun::new(runs.clone(), create);
            // перезапуск инициирован пользователем — фиксируется как инициатор
            let restarted = uc
                .execute(original.id, Some(Initiator::User(UserId::new(7))))
                .await
                .unwrap();

            // новый запуск той же задачи и профиля; образ готов ⇒ Queued
            assert_ne!(restarted.id, original.id);
            assert_eq!(restarted.task_id, original.task_id);
            assert_eq!(restarted.profile_name, "release");
            assert_eq!(restarted.status, RunStatus::Queued);
            assert_eq!(restarted.initiator, Some(Initiator::User(UserId::new(7))));
        });
    }

    #[test]
    fn restart_rejected_for_non_terminal_run() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let runs = Arc::new(InMemoryRuns::default());
            // статус Created — не терминальный
            let original = runs
                .create(
                    TaskId::new(1),
                    Some(ImageId::new(1)),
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

            let create = Arc::new(create_run(
                runs.clone(),
                jobs.clone(),
                true,
                false,
                Arc::new(InMemoryEventPublisher::default()),
            ));
            let uc = RestartRun::new(runs.clone(), create);
            let err = uc.execute(original.id, None).await;
            assert!(matches!(err, Err(AppError::Conflict(_))));
        });
    }

    #[test]
    fn resolve_run_execution_injects_params_as_env() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let mut params = BTreeMap::new();
            params.insert("epochs".to_string(), ParamValue::Int(42));
            let run = runs
                .create(
                    TaskId::new(1),
                    Some(ImageId::new(1)),
                    "release",
                    "c1",
                    false,
                    true,
                    &params,
                    &[],
                    None,
                )
                .await
                .unwrap();

            let uc = ResolveRunExecution::new(
                runs,
                Arc::new(FakeTasks(task())),
                Arc::new(FakeImages::new(true)),
                Arc::new(FakeTokens),
                "/srv/runs",
            );
            let exec = uc.execute(run.id).await.unwrap();
            assert_eq!(exec.image_ref, "qflow/1/release:abc");
            assert_eq!(exec.command, Some(vec!["python".into(), "train.py".into()]));
            assert_eq!(exec.workdir, Some("/app".into()));
            assert_eq!(exec.env.get("epochs"), Some(&"42".to_string()));
            // Каталог вывода запуска монтируется в контейнер (даже для
            // воспроизводимого профиля: рантайм-вывод ≠ воспроизводимость сборки).
            // Каталог именуется глобальным uuid запуска (фейк выдаёт "uuid-1").
            assert!(exec
                .mounts
                .contains(&(format!("/srv/runs/{}", run.uuid), "/qflow/out".to_string())));
            assert_eq!(
                exec.env.get("QFLOW_RUN_DIR"),
                Some(&"/qflow/out".to_string())
            );
            // run-scoped токен выпущен для запуска и его проекта
            assert!(exec.run_token.contains("run:1:1"));
        });
    }

    #[test]
    fn delete_run_removes_existing() {
        let runs = Arc::new(InMemoryRuns::default());
        let delete = DeleteRun::new(runs.clone());
        let run = pollster::block_on(runs.create(
            TaskId::new(1),
            None,
            "dev",
            "abc",
            false,
            true,
            &BTreeMap::new(),
            &[],
            None,
        ))
        .unwrap();
        pollster::block_on(delete.execute(run.id)).unwrap();
        assert!(pollster::block_on(runs.find(run.id)).unwrap().is_none());
    }

    #[test]
    fn delete_run_not_found_returns_error() {
        let runs = Arc::new(InMemoryRuns::default());
        let delete = DeleteRun::new(runs.clone());
        let err = pollster::block_on(delete.execute(RunId::new(99))).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    /// Фейковый сервис токенов: кодирует scope в строку для проверки в тестах.
    struct FakeTokens;
    impl TokenService for FakeTokens {
        fn issue(&self, user_id: &qflow_domain::ids::UserId) -> Result<String, AppError> {
            Ok(format!("user:{}", user_id.value()))
        }
        fn issue_run_scoped(
            &self,
            run_id: RunId,
            project_id: qflow_domain::ids::ProjectId,
        ) -> Result<String, AppError> {
            Ok(format!("run:{}:{}", run_id.value(), project_id.value()))
        }
        fn verify(&self, _token: &str) -> Result<crate::auth::Claims, AppError> {
            unimplemented!()
        }
    }

    #[test]
    fn list_runs_returns_runs_for_task() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            runs.create(
                TaskId::new(5),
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
            runs.create(
                TaskId::new(5),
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
            runs.create(
                TaskId::new(9),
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

            let result = ListRuns::new(runs).execute(TaskId::new(5)).await.unwrap();
            assert_eq!(result.len(), 2);
        });
    }

    #[test]
    fn list_run_outputs_returns_versions() {
        block(async {
            use qflow_domain::ids::VersionId;
            let runs = Arc::new(InMemoryRuns::default());
            let run = runs
                .create(
                    TaskId::new(1),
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

            runs.add_output(run.id, VersionId::new(10)).await.unwrap();
            runs.add_output(run.id, VersionId::new(11)).await.unwrap();

            let outputs = ListRunOutputs::new(runs).execute(run.id).await.unwrap();
            assert_eq!(outputs, vec![VersionId::new(10), VersionId::new(11)]);
        });
    }

    #[test]
    fn list_run_inputs_returns_versions() {
        block(async {
            use qflow_domain::ids::VersionId;
            let runs = Arc::new(InMemoryRuns::default());
            let run = runs
                .create(
                    TaskId::new(1),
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

            runs.add_input(run.id, VersionId::new(20)).await.unwrap();

            let inputs = ListRunInputs::new(runs).execute(run.id).await.unwrap();
            assert_eq!(inputs, vec![VersionId::new(20)]);
        });
    }

    #[test]
    fn get_run_logs_accumulates_appended_lines() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let run = runs
                .create(
                    TaskId::new(1),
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

            runs.append_logs(run.id, &["line1".to_string()])
                .await
                .unwrap();
            // Second append hits the existing-entry branch in InMemoryRuns::append_logs.
            runs.append_logs(run.id, &["line2".to_string()])
                .await
                .unwrap();

            let logs = GetRunLogs::new(runs).execute(run.id).await.unwrap();
            assert_eq!(logs, vec!["line1", "line2"]);
        });
    }

    #[test]
    fn param_to_string_covers_all_variants() {
        assert_eq!(param_to_string(&ParamValue::Int(42)), "42");
        assert_eq!(param_to_string(&ParamValue::Float(2.5)), "2.5");
        assert_eq!(param_to_string(&ParamValue::Bool(true)), "true");
        assert_eq!(param_to_string(&ParamValue::Bool(false)), "false");
        assert_eq!(
            param_to_string(&ParamValue::String("hello".into())),
            "hello"
        );
    }
}
