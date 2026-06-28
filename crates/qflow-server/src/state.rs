//! Состояние приложения: собранные use-case'ы поверх портов.

use qflow_application::artifacts::{
    DeleteArtifact, DeleteVersion, GetArtifact, GetVersion, ListAliases, ListArtifacts,
    ListVersions, PutBlob, RegisterArtifact, RegisterVersion, RemoveVersionAlias, ResolveAlias,
    ServeArtifactFileByName, ServeVersionFile, SetVersionAlias,
};
use qflow_application::auth::{Authenticate, Login, Logout, RegisterUser};
use qflow_application::bus::AuthorizeBus;
use qflow_application::events::EventPublisher;
use qflow_application::images::{CancelImageBuild, DeleteImage, EnsureImage, ResolveBuildContext};
use qflow_application::ports::{
    ArtifactRepository, BlobStore, Clock, Hasher, ImageRepository, JobQueue, NodeRegistry,
    PasswordHasher, ProjectRepository, RepoGateway, RepoRepository, RunRepository, TaskRepository,
    TokenDenylist, TokenService, UserRepository,
};
use qflow_application::projects::{CreateProject, DeleteProject, GetProject, ListProjects};
use qflow_application::repos::{
    DisconnectRepo, GetRepo, GetRepoTree, ListRepos, RegisterRepo, SyncRepo,
};
use qflow_application::run_files::{ListRunFiles, ReadRunFile};
use qflow_application::runs::{
    CreateRun, DeleteRun, GetRun, GetRunLogs, ListRunInputs, ListRunOutputs, ListRuns, PauseRun,
    ResolveRunExecution, RestartRun, ResumeRun, StopRun,
};
use qflow_application::scheduler::{
    ClaimJob, Heartbeat, RegisterNode, ReportJobStatus, RequeueStaleJobs,
};
use qflow_application::sdk::{
    GetRunContext, InitiateNestedRun, RegisterOutputVersion, RegisterRunInput,
};
use qflow_application::tasks::{DeleteTask, GetTask, ListTasks, RegisterTask, ResyncRepoTasks};
use qflow_infrastructure::{BroadcastPublisher, BusRegistry, FsRunFileStore, SessionRegistry};
use std::sync::Arc;

/// Разделяемое состояние HTTP-приложения. Содержит use-case'ы, построенные
/// из портов; конкретные адаптеры сюда не проникают (см. [`crate::serve`]).
/// Исключение — `registry`: runtime-состояние активных WS-сессий.
#[derive(Clone)]
pub struct AppState {
    pub register: Arc<RegisterUser>,
    pub login: Arc<Login>,
    pub logout: Arc<Logout>,
    pub authenticate: Arc<Authenticate>,
    pub create_project: Arc<CreateProject>,
    pub list_projects: Arc<ListProjects>,
    pub get_project: Arc<GetProject>,
    pub delete_project: Arc<DeleteProject>,
    pub register_repo: Arc<RegisterRepo>,
    pub list_repos: Arc<ListRepos>,
    pub get_repo: Arc<GetRepo>,
    pub get_repo_tree: Arc<GetRepoTree>,
    pub sync_repo: Arc<SyncRepo>,
    pub disconnect_repo: Arc<DisconnectRepo>,
    pub register_task: Arc<RegisterTask>,
    pub get_task: Arc<GetTask>,
    pub delete_task: Arc<DeleteTask>,
    pub list_tasks: Arc<ListTasks>,
    pub resync_repo_tasks: Arc<ResyncRepoTasks>,
    pub register_artifact: Arc<RegisterArtifact>,
    pub get_artifact: Arc<GetArtifact>,
    pub list_artifacts: Arc<ListArtifacts>,
    pub put_blob: Arc<PutBlob>,
    pub register_version: Arc<RegisterVersion>,
    pub get_version: Arc<GetVersion>,
    pub list_versions: Arc<ListVersions>,
    pub serve_version_file: Arc<ServeVersionFile>,
    pub serve_artifact_file_by_name: Arc<ServeArtifactFileByName>,
    pub set_version_alias: Arc<SetVersionAlias>,
    pub remove_version_alias: Arc<RemoveVersionAlias>,
    pub list_aliases: Arc<ListAliases>,
    pub resolve_alias: Arc<ResolveAlias>,
    pub delete_artifact: Arc<DeleteArtifact>,
    pub delete_version: Arc<DeleteVersion>,
    pub ensure_image: Arc<EnsureImage>,
    pub delete_image: Arc<DeleteImage>,
    pub cancel_image_build: Arc<CancelImageBuild>,
    pub create_run: Arc<CreateRun>,
    pub delete_run: Arc<DeleteRun>,
    pub get_run: Arc<GetRun>,
    pub list_runs: Arc<ListRuns>,
    pub get_run_logs: Arc<GetRunLogs>,
    pub read_run_file: Arc<ReadRunFile>,
    pub list_run_files: Arc<ListRunFiles>,
    pub list_run_outputs: Arc<ListRunOutputs>,
    pub list_run_inputs: Arc<ListRunInputs>,
    pub register_run_input: Arc<RegisterRunInput>,
    pub stop_run: Arc<StopRun>,
    pub restart_run: Arc<RestartRun>,
    pub pause_run: Arc<PauseRun>,
    pub resume_run: Arc<ResumeRun>,
    pub resolve_run_execution: Arc<ResolveRunExecution>,
    pub resolve_build_context: Arc<ResolveBuildContext>,
    pub initiate_nested_run: Arc<InitiateNestedRun>,
    pub get_run_context: Arc<GetRunContext>,
    pub register_output_version: Arc<RegisterOutputVersion>,
    pub register_node: Arc<RegisterNode>,
    pub heartbeat: Arc<Heartbeat>,
    pub claim_job: Arc<ClaimJob>,
    pub report_job_status: Arc<ReportJobStatus>,
    pub requeue_stale: Arc<RequeueStaleJobs>,
    /// Порт CAS — для проверки наличия объекта (`HEAD /blobs/{hash}`).
    pub blobs: Arc<dyn BlobStore>,
    /// Порт образов — для `GET /images/{id}` и выдачи сборочных входов узлу.
    pub images: Arc<dyn ImageRepository>,
    /// Репозиторий артефактов — для разрешения VersionId в имя+номер.
    pub artifacts: Arc<dyn ArtifactRepository>,
    pub registry: Arc<SessionRegistry>,
    /// Событийная шина — для WS `/events`.
    pub events: Arc<BroadcastPublisher>,
    /// Межзадачная шина — для WS `/bus`.
    pub bus: Arc<BusRegistry>,
    pub authorize_bus: Arc<AuthorizeBus>,
}

impl AppState {
    /// Собирает use-case'ы из портов (единая точка связывания зависимостей).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        users: Arc<dyn UserRepository>,
        hasher: Arc<dyn PasswordHasher>,
        tokens: Arc<dyn TokenService>,
        denylist: Arc<dyn TokenDenylist>,
        projects: Arc<dyn ProjectRepository>,
        repos: Arc<dyn RepoRepository>,
        tasks: Arc<dyn TaskRepository>,
        gateway: Arc<dyn RepoGateway>,
        artifacts: Arc<dyn ArtifactRepository>,
        blobs: Arc<dyn BlobStore>,
        images: Arc<dyn ImageRepository>,
        runs: Arc<dyn RunRepository>,
        jobs: Arc<dyn JobQueue>,
        nodes: Arc<dyn NodeRegistry>,
        content_hasher: Arc<dyn Hasher>,
        clock: Arc<dyn Clock>,
        registry: Arc<SessionRegistry>,
        events: Arc<BroadcastPublisher>,
        bus: Arc<BusRegistry>,
        oci_registry: String,
        run_files_dir: String,
    ) -> Self {
        let events_pub: Arc<dyn EventPublisher> = events.clone();
        let authorize_bus = Arc::new(AuthorizeBus::new(projects.clone()));
        // EnsureImage переиспользуется напрямую (GET /tasks/:id/images) и внутри
        // CreateRun — собираем один экземпляр и делим его.
        let ensure_image = Arc::new(EnsureImage::new(
            tasks.clone(),
            images.clone(),
            jobs.clone(),
            repos.clone(),
            gateway.clone(),
            content_hasher,
            oci_registry,
            events_pub.clone(),
        ));
        // CreateRun и RegisterVersion переиспользуются как напрямую (ручной путь),
        // так и из SDK-обёрток (InitiateNestedRun / RegisterOutputVersion).
        let create_run = Arc::new(CreateRun::new(
            tasks.clone(),
            runs.clone(),
            jobs.clone(),
            repos.clone(),
            gateway.clone(),
            ensure_image.clone(),
            events_pub.clone(),
        ));
        let register_version = Arc::new(RegisterVersion::new(
            artifacts.clone(),
            blobs.clone(),
            events_pub.clone(),
        ));
        // GetTask — чистое чтение из хранилища (горячий путь GET /tasks/:id без
        // раунд-трипа к сессии CLI). Перечитывание рабочего дерева вынесено в
        // ResyncRepoTasks, который запускается по Sync от CLI.
        let get_task = Arc::new(GetTask::new(tasks.clone()));
        // Каталог вывода запусков: тот же корень, что монтируется в контейнеры
        // (см. ResolveRunExecution выше) — сервер раздаёт записанные файлы.
        let run_files: Arc<dyn qflow_application::ports::RunFileStore> =
            Arc::new(FsRunFileStore::new(&run_files_dir));
        Self {
            register: Arc::new(RegisterUser::new(users.clone(), hasher.clone())),
            login: Arc::new(Login::new(users, hasher, tokens.clone())),
            logout: Arc::new(Logout::new(denylist.clone())),
            authenticate: Arc::new(Authenticate::new(tokens.clone(), denylist)),
            create_project: Arc::new(CreateProject::new(projects.clone())),
            list_projects: Arc::new(ListProjects::new(projects.clone())),
            get_project: Arc::new(GetProject::new(projects.clone())),
            delete_project: Arc::new(DeleteProject::new(projects.clone())),
            register_repo: Arc::new(RegisterRepo::new(repos.clone(), events_pub.clone())),
            list_repos: Arc::new(ListRepos::new(repos.clone())),
            get_repo: Arc::new(GetRepo::new(repos.clone())),
            get_repo_tree: Arc::new(GetRepoTree::new(repos.clone(), gateway.clone())),
            sync_repo: Arc::new(SyncRepo::new(repos.clone())),
            disconnect_repo: Arc::new(DisconnectRepo::new(repos.clone(), events_pub.clone())),
            register_task: Arc::new(RegisterTask::new(
                tasks.clone(),
                repos.clone(),
                gateway.clone(),
                events_pub.clone(),
            )),
            get_task,
            delete_task: Arc::new(DeleteTask::new(tasks.clone(), images.clone(), runs.clone())),
            list_tasks: Arc::new(ListTasks::new(tasks.clone())),
            resync_repo_tasks: Arc::new(ResyncRepoTasks::new(
                tasks.clone(),
                repos.clone(),
                gateway.clone(),
                events_pub.clone(),
            )),
            register_artifact: Arc::new(RegisterArtifact::new(
                artifacts.clone(),
                events_pub.clone(),
            )),
            get_artifact: Arc::new(GetArtifact::new(artifacts.clone())),
            list_artifacts: Arc::new(ListArtifacts::new(artifacts.clone())),
            put_blob: Arc::new(PutBlob::new(blobs.clone(), artifacts.clone())),
            register_version: register_version.clone(),
            get_version: Arc::new(GetVersion::new(artifacts.clone())),
            list_versions: Arc::new(ListVersions::new(artifacts.clone())),
            serve_version_file: Arc::new(ServeVersionFile::new(artifacts.clone(), blobs.clone())),
            serve_artifact_file_by_name: Arc::new(ServeArtifactFileByName::new(
                projects,
                artifacts.clone(),
                blobs.clone(),
            )),
            set_version_alias: Arc::new(SetVersionAlias::new(
                artifacts.clone(),
                events_pub.clone(),
            )),
            remove_version_alias: Arc::new(RemoveVersionAlias::new(
                artifacts.clone(),
                events_pub.clone(),
            )),
            list_aliases: Arc::new(ListAliases::new(artifacts.clone())),
            resolve_alias: Arc::new(ResolveAlias::new(artifacts.clone())),
            delete_artifact: Arc::new(DeleteArtifact::new(artifacts.clone())),
            delete_version: Arc::new(DeleteVersion::new(artifacts.clone())),
            ensure_image: ensure_image.clone(),
            delete_image: Arc::new(DeleteImage::new(images.clone(), runs.clone())),
            cancel_image_build: Arc::new(CancelImageBuild::new(
                images.clone(),
                jobs.clone(),
                events_pub.clone(),
            )),
            create_run: create_run.clone(),
            delete_run: Arc::new(DeleteRun::new(runs.clone())),
            get_run: Arc::new(GetRun::new(runs.clone())),
            list_runs: Arc::new(ListRuns::new(runs.clone())),
            get_run_logs: Arc::new(GetRunLogs::new(runs.clone())),
            read_run_file: Arc::new(ReadRunFile::new(run_files.clone())),
            list_run_files: Arc::new(ListRunFiles::new(run_files)),
            list_run_outputs: Arc::new(ListRunOutputs::new(runs.clone())),
            list_run_inputs: Arc::new(ListRunInputs::new(runs.clone())),
            register_run_input: Arc::new(RegisterRunInput::new(artifacts.clone(), runs.clone())),
            stop_run: Arc::new(StopRun::new(
                runs.clone(),
                clock.clone(),
                events_pub.clone(),
            )),
            restart_run: Arc::new(RestartRun::new(runs.clone(), create_run.clone())),
            pause_run: Arc::new(PauseRun::new(runs.clone(), events_pub.clone())),
            resume_run: Arc::new(ResumeRun::new(runs.clone(), events_pub.clone())),
            resolve_run_execution: Arc::new(ResolveRunExecution::new(
                runs.clone(),
                tasks.clone(),
                images.clone(),
                tokens,
                run_files_dir.clone(),
            )),
            resolve_build_context: Arc::new(ResolveBuildContext::new(
                images.clone(),
                tasks.clone(),
                gateway.clone(),
            )),
            initiate_nested_run: Arc::new(InitiateNestedRun::new(runs.clone(), create_run)),
            get_run_context: Arc::new(GetRunContext::new(runs.clone(), tasks)),
            register_output_version: Arc::new(RegisterOutputVersion::new(
                register_version,
                runs.clone(),
            )),
            register_node: Arc::new(RegisterNode::new(nodes.clone())),
            heartbeat: Arc::new(Heartbeat::new(nodes.clone())),
            claim_job: Arc::new(ClaimJob::new(jobs.clone())),
            report_job_status: Arc::new(ReportJobStatus::new(
                jobs.clone(),
                images.clone(),
                runs,
                clock.clone(),
                events_pub.clone(),
            )),
            requeue_stale: Arc::new(RequeueStaleJobs::new(nodes, jobs, clock)),
            blobs,
            images,
            artifacts,
            registry,
            events,
            bus,
            authorize_bus,
        }
    }
}
