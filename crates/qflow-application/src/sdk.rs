//! Use-case'ы программного интерфейса кода задачи (SDK).
//!
//! Код задачи исполняется в контейнере с run-scoped токеном и обращается к
//! платформе: читает свой контекст, регистрирует выходные версии артефактов
//! (с привязкой к запуску) и инициирует вложенные запуски (конвейеры) с
//! автоматической установкой инициатора и проверкой отсутствия цикла
//! (глава3 §3.4.13, §3.7.3, §3.7.4).

use crate::artifacts::{RegisterOutcome, RegisterVersion};
use crate::error::AppError;
use crate::ports::{ArtifactRepository, RunRepository, TaskRepository};
use crate::runs::CreateRun;
use qflow_domain::ids::{ArtifactId, ProjectId, RunId, TaskId};
use qflow_domain::manifest::Manifest;
use qflow_domain::parameter::ParamValue;
use qflow_domain::run::{detect_initiation_cycle, Initiator};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Контекст текущего запуска для кода задачи.
#[derive(Debug, Clone, PartialEq)]
pub struct RunContext {
    pub run_id: RunId,
    pub task_id: TaskId,
    pub project_id: ProjectId,
    pub profile: String,
    pub parameters: BTreeMap<String, ParamValue>,
}

/// Возвращает контекст запуска (параметры, проект, задача) по его идентификатору.
pub struct GetRunContext {
    runs: Arc<dyn RunRepository>,
    tasks: Arc<dyn TaskRepository>,
}

impl GetRunContext {
    pub fn new(runs: Arc<dyn RunRepository>, tasks: Arc<dyn TaskRepository>) -> Self {
        Self { runs, tasks }
    }

    pub async fn execute(&self, run_id: RunId) -> Result<RunContext, AppError> {
        let run = self
            .runs
            .find(run_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("запуск {}", run_id.value())))?;
        let task = self
            .tasks
            .find(run.task_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("задача {}", run.task_id.value())))?;
        Ok(RunContext {
            run_id: run.id,
            task_id: run.task_id,
            project_id: task.project_id,
            profile: run.profile_name,
            parameters: run.parameters,
        })
    }
}

/// Регистрирует версию артефакта от имени запуска, привязывая её к запуску как
/// выход (run output). Оркеструет [`RegisterVersion`] и `RunRepository::add_output`.
pub struct RegisterOutputVersion {
    register: Arc<RegisterVersion>,
    runs: Arc<dyn RunRepository>,
}

impl RegisterOutputVersion {
    pub fn new(register: Arc<RegisterVersion>, runs: Arc<dyn RunRepository>) -> Self {
        Self { register, runs }
    }

    pub async fn execute(
        &self,
        run_id: RunId,
        artifact: ArtifactId,
        manifest: Manifest,
        metadata: BTreeMap<String, String>,
    ) -> Result<RegisterOutcome, AppError> {
        let outcome = self.register.execute(artifact, manifest, metadata).await?;
        let version = match &outcome {
            RegisterOutcome::Created(v) | RegisterOutcome::Unchanged(v) => v,
        };
        self.runs.add_output(run_id, version.id).await?;
        Ok(outcome)
    }
}

/// Регистрирует потреблённую версию артефакта как вход запуска.
/// Разрешает версию по (artifact, number) и привязывает её к запуску.
pub struct RegisterRunInput {
    artifacts: Arc<dyn ArtifactRepository>,
    runs: Arc<dyn RunRepository>,
}

impl RegisterRunInput {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>, runs: Arc<dyn RunRepository>) -> Self {
        Self { artifacts, runs }
    }

    pub async fn execute(
        &self,
        run_id: RunId,
        artifact: ArtifactId,
        number: i64,
    ) -> Result<(), AppError> {
        let version = self
            .artifacts
            .get_version(artifact, number)
            .await?
            .ok_or_else(|| {
                AppError::NotFound(format!("версия {} артефакта {}", number, artifact.value()))
            })?;
        self.runs.add_input(run_id, version.id).await
    }
}

/// Инициирует вложенный запуск из кода задачи: инициатор = текущий (родительский)
/// запуск, с проверкой отсутствия цикла инициации.
pub struct InitiateNestedRun {
    runs: Arc<dyn RunRepository>,
    create_run: Arc<CreateRun>,
}

impl InitiateNestedRun {
    pub fn new(runs: Arc<dyn RunRepository>, create_run: Arc<CreateRun>) -> Self {
        Self { runs, create_run }
    }

    pub async fn execute(
        &self,
        parent_run_id: RunId,
        task_id: TaskId,
        profile_name: &str,
        parameters: BTreeMap<String, ParamValue>,
    ) -> Result<qflow_domain::run::Run, AppError> {
        // Поднимаемся по цепочке инициаторов от родителя; повтор id ⇒ цикл.
        let mut chain = Vec::new();
        let mut cur = Some(parent_run_id);
        while let Some(id) = cur {
            let repeat = chain.contains(&id);
            chain.push(id);
            if repeat {
                break;
            }
            cur = self
                .runs
                .find(id)
                .await?
                .ok_or_else(|| AppError::NotFound(format!("запуск {}", id.value())))?
                .initiator
                .and_then(Initiator::run_id);
        }
        detect_initiation_cycle(&chain)?;

        self.create_run
            .execute_with_initiator(
                task_id,
                profile_name,
                parameters,
                Some(Initiator::Run(parent_run_id)),
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::EnsureImage;
    use crate::ports::{BlobStore, Hasher, ImageRepository, JobQueue, RepoGateway};
    use async_trait::async_trait;
    use qflow_domain::artifact::{Artifact, ArtifactVersion, Blob, VersionAlias};
    use qflow_domain::ids::{ContextHash, ImageId, JobId, NodeId, ProjectId, RepoId, VersionId};
    use qflow_domain::image::{Image, ImageStatus};
    use qflow_domain::job::{Job, JobStatus, JobType};
    use qflow_domain::manifest::ManifestEntry;
    use qflow_domain::parameter::{ParamType, ParameterSchema, ParameterSpec};
    use qflow_domain::run::{Run, RunStatus};
    use qflow_domain::task::{BuildSpec, ProfileSpec, RunSpec, Task, TaskConfig};
    use std::sync::Mutex;
    use std::time::SystemTime;

    fn block<F: std::future::Future>(f: F) -> F::Output {
        pollster::block_on(f)
    }

    fn task() -> Task {
        Task {
            id: TaskId::new(1),
            project_id: ProjectId::new(2),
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
                    command: Some(vec!["python".into()]),
                    workdir: None,
                    env: BTreeMap::new(),
                    labels: None,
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
        outputs: Mutex<Vec<(RunId, VersionId)>>,
        inputs: Mutex<Vec<(RunId, VersionId)>>,
    }
    impl InMemoryRuns {
        fn seed(&self, initiator: Option<RunId>) -> RunId {
            let mut rows = self.rows.lock().unwrap();
            let id = RunId::new(rows.len() as i64 + 1);
            rows.push(Run {
                id,
                uuid: format!("uuid-{}", id.value()),
                task_id: TaskId::new(1),
                task_run_number: id.value(),
                image_id: Some(ImageId::new(1)),
                profile_name: "release".into(),
                commit: "c1".into(),
                is_dirty: false,
                is_reproducible: true,
                initiator: initiator.map(Initiator::Run),
                status: RunStatus::Running,
                parameters: BTreeMap::from([("epochs".to_string(), ParamValue::Int(7))]),
                labels: vec![],
                started_at: None,
                finished_at: None,
            });
            id
        }
        /// Заводит цикл инициации напрямую (порча данных) для проверки защиты.
        fn set_initiator(&self, id: RunId, initiator: RunId) {
            let mut rows = self.rows.lock().unwrap();
            rows.iter_mut().find(|r| r.id == id).unwrap().initiator =
                Some(Initiator::Run(initiator));
        }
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
        async fn find(&self, id: RunId) -> Result<Option<Run>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.id == id)
                .cloned())
        }
        async fn list_by_task(&self, _t: TaskId) -> Result<Vec<Run>, AppError> {
            unimplemented!()
        }
        async fn set_status(
            &self,
            id: RunId,
            status: RunStatus,
            _s: Option<SystemTime>,
            _f: Option<SystemTime>,
        ) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(r) = rows.iter_mut().find(|r| r.id == id) {
                r.status = status;
            }
            Ok(())
        }
        async fn append_logs(&self, _id: RunId, _l: &[String]) -> Result<(), AppError> {
            Ok(())
        }
        async fn logs(&self, _id: RunId) -> Result<Vec<String>, AppError> {
            Ok(vec![])
        }
        async fn pending_for_image(&self, _i: ImageId) -> Result<Vec<Run>, AppError> {
            Ok(vec![])
        }
        async fn delete(&self, _id: RunId) -> Result<bool, AppError> {
            unimplemented!()
        }
        async fn add_output(&self, run: RunId, version: VersionId) -> Result<(), AppError> {
            self.outputs.lock().unwrap().push((run, version));
            Ok(())
        }
        async fn list_outputs(&self, run: RunId) -> Result<Vec<VersionId>, AppError> {
            Ok(self
                .outputs
                .lock()
                .unwrap()
                .iter()
                .filter(|(r, _)| *r == run)
                .map(|(_, v)| *v)
                .collect())
        }
        async fn add_input(&self, run: RunId, version: VersionId) -> Result<(), AppError> {
            self.inputs.lock().unwrap().push((run, version));
            Ok(())
        }
        async fn list_inputs(&self, run: RunId) -> Result<Vec<VersionId>, AppError> {
            Ok(self
                .inputs
                .lock()
                .unwrap()
                .iter()
                .filter(|(r, _)| *r == run)
                .map(|(_, v)| *v)
                .collect())
        }
    }

    // --- фейки для CreateRun (нужны InitiateNestedRun) ---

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

    struct FakeImages;
    #[async_trait]
    impl ImageRepository for FakeImages {
        async fn find_by_key(
            &self,
            _t: TaskId,
            _p: &str,
            _h: &ContextHash,
        ) -> Result<Option<Image>, AppError> {
            Ok(Some(Image {
                id: ImageId::new(1),
                uuid: "img-uuid-1".into(),
                task_id: TaskId::new(1),
                task_image_number: 1,
                profile_name: "release".into(),
                context_hash: ContextHash::new("h"),
                image_ref: Some("qflow/1/release:abc".into()),
                commit: "c1".into(),
                status: ImageStatus::Ready,
                started_at: None,
                finished_at: None,
            }))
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
            unimplemented!()
        }
        async fn set_status(
            &self,
            _id: ImageId,
            _s: ImageStatus,
            _r: Option<&str>,
        ) -> Result<(), AppError> {
            Ok(())
        }
        async fn find(&self, _id: ImageId) -> Result<Option<Image>, AppError> {
            unimplemented!()
        }
        async fn list_by_task(&self, _t: TaskId) -> Result<Vec<Image>, AppError> {
            Ok(Vec::new())
        }
        async fn append_logs(&self, _id: ImageId, _l: &[String]) -> Result<(), AppError> {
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

    struct FakeGateway;
    #[async_trait]
    impl RepoGateway for FakeGateway {
        async fn file_in_workdir(&self, _r: RepoId, _p: &str) -> Result<Option<String>, AppError> {
            Ok(Some("FROM scratch".into()))
        }
        async fn has_uncommitted_changes(&self, _r: RepoId) -> Result<bool, AppError> {
            Ok(false)
        }
        async fn list_commits(&self, _r: RepoId) -> Result<Vec<String>, AppError> {
            Ok(vec![])
        }
        async fn tree_in_workdir(&self, _r: RepoId) -> Result<Vec<(String, Vec<u8>)>, AppError> {
            Ok(vec![])
        }
    }

    /// Фейковое хранилище репозиториев: репозиторий с фиксированным коммитом.
    struct FakeRepos;
    #[async_trait]
    impl crate::ports::RepoRepository for FakeRepos {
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
                current_commit: "c1".into(),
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

    fn create_run(runs: Arc<InMemoryRuns>, jobs: Arc<InMemoryJobs>) -> Arc<CreateRun> {
        let ensure = Arc::new(EnsureImage::new(
            Arc::new(FakeTasks(task())),
            Arc::new(FakeImages),
            jobs.clone(),
            Arc::new(FakeRepos),
            Arc::new(FakeGateway),
            Arc::new(FakeHasher),
            "",
            Arc::new(crate::events::InMemoryEventPublisher::default()),
        ));
        Arc::new(CreateRun::new(
            Arc::new(FakeTasks(task())),
            runs,
            jobs,
            Arc::new(FakeRepos),
            Arc::new(FakeGateway),
            ensure,
            Arc::new(crate::events::InMemoryEventPublisher::default()),
        ))
    }

    // --- фейки для RegisterOutputVersion ---

    #[derive(Default)]
    struct InMemoryArtifacts {
        versions: Mutex<Vec<ArtifactVersion>>,
    }
    #[async_trait]
    impl crate::ports::ArtifactRepository for InMemoryArtifacts {
        async fn create_artifact(&self, _p: ProjectId, _n: &str) -> Result<Artifact, AppError> {
            unimplemented!()
        }
        async fn find_artifact(&self, id: ArtifactId) -> Result<Option<Artifact>, AppError> {
            Ok(Some(Artifact {
                id,
                project_id: ProjectId::new(2),
                name: "model".into(),
            }))
        }
        async fn find_artifact_by_name(
            &self,
            _p: ProjectId,
            _n: &str,
        ) -> Result<Option<Artifact>, AppError> {
            unimplemented!()
        }
        async fn list_artifacts(&self, _p: ProjectId) -> Result<Vec<Artifact>, AppError> {
            unimplemented!()
        }
        async fn record_blob(&self, _b: &Blob) -> Result<(), AppError> {
            Ok(())
        }
        async fn last_version(
            &self,
            artifact: ArtifactId,
        ) -> Result<Option<ArtifactVersion>, AppError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .iter()
                .filter(|v| v.artifact_id == artifact)
                .max_by_key(|v| v.number)
                .cloned())
        }
        async fn insert_version(
            &self,
            artifact: ArtifactId,
            number: i64,
            manifest: &Manifest,
            metadata: &BTreeMap<String, String>,
        ) -> Result<ArtifactVersion, AppError> {
            let mut v = self.versions.lock().unwrap();
            let version = ArtifactVersion {
                id: VersionId::new(v.len() as i64 + 1),
                artifact_id: artifact,
                number,
                manifest: manifest.clone(),
                metadata: metadata.clone(),
            };
            v.push(version.clone());
            Ok(version)
        }
        async fn get_version(
            &self,
            a: ArtifactId,
            n: i64,
        ) -> Result<Option<ArtifactVersion>, AppError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .iter()
                .find(|v| v.artifact_id == a && v.number == n)
                .cloned())
        }
        async fn list_versions(&self, _a: ArtifactId) -> Result<Vec<ArtifactVersion>, AppError> {
            unimplemented!()
        }
        async fn set_alias(
            &self,
            _a: ArtifactId,
            _n: &str,
            _num: i64,
            _s: bool,
        ) -> Result<(), AppError> {
            Ok(())
        }
        async fn remove_alias(&self, _a: ArtifactId, _n: &str) -> Result<bool, AppError> {
            unimplemented!()
        }
        async fn resolve_alias(&self, _a: ArtifactId, _n: &str) -> Result<Option<i64>, AppError> {
            unimplemented!()
        }
        async fn list_aliases(&self, _a: ArtifactId) -> Result<Vec<VersionAlias>, AppError> {
            unimplemented!()
        }
        async fn delete(&self, _a: ArtifactId) -> Result<bool, AppError> {
            unimplemented!()
        }
        async fn delete_version(&self, _a: ArtifactId, _n: i64) -> Result<bool, AppError> {
            unimplemented!()
        }
        async fn find_version_ref(
            &self,
            version: VersionId,
        ) -> Result<Option<(ArtifactId, String, i64)>, AppError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .iter()
                .find(|v| v.id == version)
                .map(|v| (v.artifact_id, "model".to_string(), v.number)))
        }
    }

    #[derive(Default)]
    struct InMemoryBlobs {
        objects: Mutex<std::collections::HashSet<String>>,
    }
    #[async_trait]
    impl crate::ports::BlobStore for InMemoryBlobs {
        async fn put(&self, bytes: Vec<u8>) -> Result<qflow_domain::ids::ContentHash, AppError> {
            let h = format!("{:016x}", bytes.len());
            self.objects.lock().unwrap().insert(h.clone());
            Ok(qflow_domain::ids::ContentHash::new(h))
        }
        async fn has(&self, hash: &qflow_domain::ids::ContentHash) -> Result<bool, AppError> {
            Ok(self.objects.lock().unwrap().contains(hash.as_str()))
        }
        async fn get(&self, _h: &qflow_domain::ids::ContentHash) -> Result<Vec<u8>, AppError> {
            unimplemented!()
        }
    }

    #[test]
    fn get_run_context_returns_project_and_params() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let id = runs.seed(None);
            let uc = GetRunContext::new(runs, Arc::new(FakeTasks(task())));
            let ctx = uc.execute(id).await.unwrap();
            assert_eq!(ctx.project_id, ProjectId::new(2));
            assert_eq!(ctx.task_id, TaskId::new(1));
            assert_eq!(ctx.parameters.get("epochs"), Some(&ParamValue::Int(7)));
        });
    }

    #[test]
    fn register_output_binds_version_to_run() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let run_id = runs.seed(None);
            let blobs = Arc::new(InMemoryBlobs::default());
            let arts = Arc::new(InMemoryArtifacts::default());
            // загружаем blob, чтобы RegisterVersion прошёл проверку наличия
            let hash = blobs.put(b"weights".to_vec()).await.unwrap();
            let register = Arc::new(RegisterVersion::new(
                arts.clone(),
                blobs.clone(),
                Arc::new(crate::events::InMemoryEventPublisher::default()),
            ));
            let uc = RegisterOutputVersion::new(register, runs.clone());

            let manifest = Manifest::new(vec![ManifestEntry {
                path: "w.bin".into(),
                hash,
                size: 7,
            }]);
            let outcome = uc
                .execute(run_id, ArtifactId::new(1), manifest, BTreeMap::new())
                .await
                .unwrap();
            assert!(matches!(outcome, RegisterOutcome::Created(_)));
            assert_eq!(
                runs.list_outputs(run_id).await.unwrap(),
                vec![VersionId::new(1)]
            );
        });
    }

    #[test]
    fn initiate_nested_sets_initiator() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let parent = runs.seed(None);
            let jobs = Arc::new(InMemoryJobs::default());
            let uc = InitiateNestedRun::new(runs.clone(), create_run(runs.clone(), jobs));
            let child = uc
                .execute(parent, TaskId::new(1), "release", BTreeMap::new())
                .await
                .unwrap();
            assert_eq!(child.initiator, Some(Initiator::Run(parent)));
        });
    }

    #[test]
    fn initiate_nested_rejects_cycle() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let a = runs.seed(None);
            let b = runs.seed(Some(a));
            runs.set_initiator(a, b); // a→b→a — цикл в данных
            let jobs = Arc::new(InMemoryJobs::default());
            let uc = InitiateNestedRun::new(runs.clone(), create_run(runs.clone(), jobs));
            let err = uc
                .execute(a, TaskId::new(1), "release", BTreeMap::new())
                .await;
            assert!(matches!(
                err,
                Err(AppError::Domain(qflow_domain::DomainError::InitiationCycle))
            ));
        });
    }

    #[test]
    fn register_run_input_binds_version_to_run() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let run_id = runs.seed(None);
            let blobs = Arc::new(InMemoryBlobs::default());
            let arts = Arc::new(InMemoryArtifacts::default());
            // Вставляем версию напрямую, чтобы get_version нашла её.
            let hash = blobs.put(b"data".to_vec()).await.unwrap();
            let register = Arc::new(RegisterVersion::new(
                arts.clone(),
                blobs.clone(),
                Arc::new(crate::events::InMemoryEventPublisher::default()),
            ));
            register
                .execute(
                    ArtifactId::new(1),
                    Manifest::new(vec![ManifestEntry {
                        path: "d.bin".into(),
                        hash,
                        size: 4,
                    }]),
                    BTreeMap::new(),
                )
                .await
                .unwrap();
            let uc = RegisterRunInput::new(arts, runs.clone());
            uc.execute(run_id, ArtifactId::new(1), 1).await.unwrap();
            assert_eq!(
                runs.list_inputs(run_id).await.unwrap(),
                vec![VersionId::new(1)]
            );
        });
    }

    #[test]
    fn register_run_input_version_not_found_returns_error() {
        block(async {
            let runs = Arc::new(InMemoryRuns::default());
            let run_id = runs.seed(None);
            let arts = Arc::new(InMemoryArtifacts::default());
            // No versions inserted → get_version returns None → NotFound.
            let uc = RegisterRunInput::new(arts, runs);
            let err = uc
                .execute(run_id, ArtifactId::new(1), 99)
                .await
                .unwrap_err();
            assert!(matches!(err, AppError::NotFound(_)));
        });
    }

    #[test]
    fn register_version_twice_with_same_content_is_unchanged() {
        block(async {
            let blobs = Arc::new(InMemoryBlobs::default());
            let arts = Arc::new(InMemoryArtifacts::default());
            let hash = blobs.put(b"weights".to_vec()).await.unwrap();
            let register = RegisterVersion::new(
                arts.clone(),
                blobs.clone(),
                Arc::new(crate::events::InMemoryEventPublisher::default()),
            );
            let manifest = Manifest::new(vec![ManifestEntry {
                path: "w.bin".into(),
                hash,
                size: 7,
            }]);
            // First registration creates version 1.
            let first = register
                .execute(ArtifactId::new(1), manifest.clone(), BTreeMap::new())
                .await
                .unwrap();
            assert!(matches!(first, RegisterOutcome::Created(_)));
            // Second registration with identical manifest hits last_version filter → Unchanged.
            let second = register
                .execute(ArtifactId::new(1), manifest, BTreeMap::new())
                .await
                .unwrap();
            assert!(matches!(second, RegisterOutcome::Unchanged(_)));
        });
    }
}
