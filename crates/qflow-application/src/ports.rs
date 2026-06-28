//! Порты — интерфейсы к внешнему миру. Реализуются в `qflow-infrastructure`.

use crate::auth::Claims;
use crate::error::AppError;
use async_trait::async_trait;
use qflow_domain::artifact::{Artifact, ArtifactVersion, Blob, VersionAlias};
use qflow_domain::ids::{
    ArtifactId, ContentHash, ContextHash, ImageId, JobId, NodeId, ProjectId, RepoId, RunId, TaskId,
    UserId, VersionId,
};
use qflow_domain::image::{Image, ImageStatus};
use qflow_domain::job::{Job, JobStatus, JobType};
use qflow_domain::manifest::Manifest;
use qflow_domain::node::Node;
use qflow_domain::parameter::ParamValue;
use qflow_domain::project::Project;
use qflow_domain::repository::{RepoStatus, Repository};
use qflow_domain::run::{Initiator, Run, RunStatus};
use qflow_domain::task::{Task, TaskConfig};
use qflow_domain::user::User;
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

/// Источник времени (инъектируется ради тестируемости и воспроизводимости).
pub trait Clock: Send + Sync {
    fn now(&self) -> SystemTime;
}

/// Хеширование и проверка паролей (CPU-операция, без IO — синхронный порт).
pub trait PasswordHasher: Send + Sync {
    /// Возвращает солёный хэш пароля.
    fn hash(&self, password: &str) -> Result<String, AppError>;
    /// Проверяет пароль против ранее сохранённого хэша.
    fn verify(&self, password: &str, hash: &str) -> Result<bool, AppError>;
}

/// Выпуск и проверка токенов (синхронный порт).
pub trait TokenService: Send + Sync {
    /// Выпускает пользовательский токен (со сроком жизни и уникальным `jti`).
    fn issue(&self, user_id: &UserId) -> Result<String, AppError>;
    /// Выпускает токен, ограниченный контекстом запуска (глава3 §3.2.5):
    /// привязан к проекту и идентификатору запуска, для кода задачи в контейнере.
    fn issue_run_scoped(&self, run_id: RunId, project_id: ProjectId) -> Result<String, AppError>;
    /// Проверяет подпись и срок действия токена, возвращает его claims.
    fn verify(&self, token: &str) -> Result<Claims, AppError>;
}

/// Хранилище пользователей.
#[async_trait]
pub trait UserRepository: Send + Sync {
    /// Создаёт пользователя; нарушение уникальности имени → [`AppError::Conflict`].
    async fn create(&self, username: &str, password_hash: &str) -> Result<User, AppError>;
    /// Ищет пользователя по имени.
    async fn find_by_username(&self, username: &str) -> Result<Option<User>, AppError>;
}

/// Хранилище проектов.
#[async_trait]
pub trait ProjectRepository: Send + Sync {
    /// Создаёт проект; нарушение уникальности имени → [`AppError::Conflict`].
    async fn create(&self, name: &str) -> Result<Project, AppError>;
    /// Возвращает все проекты.
    async fn list(&self) -> Result<Vec<Project>, AppError>;
    /// Ищет проект по идентификатору.
    async fn find(&self, id: ProjectId) -> Result<Option<Project>, AppError>;
    /// Удаляет проект; возвращает `true`, если проект существовал.
    async fn delete(&self, id: ProjectId) -> Result<bool, AppError>;
}

/// Хранилище подключённых репозиториев (по одному владельцу — несколько).
#[async_trait]
pub trait RepoRepository: Send + Sync {
    /// Создаёт репозиторий; дубль `(owner,name)` или `(owner,root_path)` → [`AppError::Conflict`].
    async fn create(
        &self,
        owner: UserId,
        name: &str,
        root_path: &str,
        current_commit: &str,
    ) -> Result<Repository, AppError>;
    /// Возвращает репозитории владельца.
    async fn list(&self, owner: UserId) -> Result<Vec<Repository>, AppError>;
    /// Ищет репозиторий по идентификатору.
    async fn find(&self, id: RepoId) -> Result<Option<Repository>, AppError>;
    /// Обновляет текущий коммит репозитория.
    async fn update_commit(&self, id: RepoId, commit: &str) -> Result<(), AppError>;
    /// Меняет статус сессии репозитория.
    async fn set_status(&self, id: RepoId, status: RepoStatus) -> Result<(), AppError>;
}

/// Хранилище задач (конфигураций `qflow.yaml`, привязанных к проекту и коммиту).
#[async_trait]
pub trait TaskRepository: Send + Sync {
    /// Сохраняет задачу; дубль `(project, name)` → [`AppError::Conflict`].
    #[allow(clippy::too_many_arguments)]
    async fn create(
        &self,
        project: ProjectId,
        repo: RepoId,
        commit: &str,
        config_path: &str,
        config: &TaskConfig,
    ) -> Result<Task, AppError>;
    /// Перезаписывает конфигурацию существующей задачи (имя/описание/параметры/
    /// профили/окно/build/run) и provenance-коммит.
    async fn update(&self, id: TaskId, commit: &str, config: &TaskConfig)
        -> Result<Task, AppError>;
    /// Ищет задачу по идентификатору.
    async fn find(&self, id: TaskId) -> Result<Option<Task>, AppError>;
    /// Возвращает задачи проекта.
    async fn list_by_project(&self, project: ProjectId) -> Result<Vec<Task>, AppError>;
    /// Возвращает задачи репозитория (для пересинхронизации конфигов по Sync).
    async fn list_by_repo(&self, repo: RepoId) -> Result<Vec<Task>, AppError>;
    /// Удаляет задачу (её параметры/профили/окно каскадно). `true`, если задача
    /// существовала.
    async fn delete(&self, id: TaskId) -> Result<bool, AppError>;
}

/// Доступ к содержимому репозитория через активную сессию CLI.
///
/// Реализуется адаптером `CliRepoGateway` поверх WS-сессии. Все операции
/// работают с **рабочим деревом** репозитория (без привязки к коммиту);
/// коммит фиксируется отдельно как provenance (`repo.current_commit`).
#[async_trait]
pub trait RepoGateway: Send + Sync {
    /// Содержимое файла рабочего дерева (`None`, если файла нет).
    async fn file_in_workdir(&self, repo: RepoId, path: &str) -> Result<Option<String>, AppError>;
    /// Есть ли незафиксированные изменения в рабочем дереве.
    async fn has_uncommitted_changes(&self, repo: RepoId) -> Result<bool, AppError>;
    /// Список коммитов (от свежего к старому).
    async fn list_commits(&self, repo: RepoId) -> Result<Vec<String>, AppError>;
    /// Всё рабочее дерево файлов — сборочный контекст образа.
    async fn tree_in_workdir(&self, repo: RepoId) -> Result<Vec<(String, Vec<u8>)>, AppError>;
}

/// Список отозванных токенов (denylist) — серверная инвалидация при logout.
#[async_trait]
pub trait TokenDenylist: Send + Sync {
    /// Помечает токен (`jti`) отозванным до момента его истечения.
    async fn revoke(&self, jti: &str, expires_at: SystemTime) -> Result<(), AppError>;
    /// Проверяет, отозван ли токен.
    async fn is_revoked(&self, jti: &str) -> Result<bool, AppError>;
}

/// Криптографическое хеширование содержимого.
///
/// Используется для контентной адресации артефактов и для ключа переиспользования
/// образа (хеш сборочного контекста).
pub trait Hasher: Send + Sync {
    /// Возвращает hex-представление хеша переданных байт.
    fn hash(&self, bytes: &[u8]) -> String;
}

/// Контентно-адресуемое хранилище (CAS) объектов (blob'ов).
///
/// Объект идентифицируется хешем содержимого: хранится в единственном экземпляре
/// (дедупликация), чтение проверяет целостность.
#[async_trait]
pub trait BlobStore: Send + Sync {
    /// Кладёт содержимое; вычисляет и возвращает его контентный адрес.
    /// Повторная запись того же содержимого идемпотентна (дедупликация).
    async fn put(&self, bytes: Vec<u8>) -> Result<ContentHash, AppError>;
    /// Есть ли объект с данным хешем.
    async fn has(&self, hash: &ContentHash) -> Result<bool, AppError>;
    /// Читает содержимое по хешу, перепроверяя целостность.
    async fn get(&self, hash: &ContentHash) -> Result<Vec<u8>, AppError>;
}

/// Хранилище артефактов, их версий, манифестов, метаданных и алиасов.
#[async_trait]
pub trait ArtifactRepository: Send + Sync {
    /// Создаёт артефакт; дубль `(project, name)` → [`AppError::Conflict`].
    async fn create_artifact(&self, project: ProjectId, name: &str) -> Result<Artifact, AppError>;
    /// Ищет артефакт по идентификатору.
    async fn find_artifact(&self, id: ArtifactId) -> Result<Option<Artifact>, AppError>;
    /// Ищет артефакт проекта по имени.
    async fn find_artifact_by_name(
        &self,
        project: ProjectId,
        name: &str,
    ) -> Result<Option<Artifact>, AppError>;
    /// Возвращает артефакты проекта.
    async fn list_artifacts(&self, project: ProjectId) -> Result<Vec<Artifact>, AppError>;

    /// Идемпотентно фиксирует метаданные объекта CAS `(hash, size)`.
    async fn record_blob(&self, blob: &Blob) -> Result<(), AppError>;

    /// Последняя (с наибольшим номером) версия артефакта, если есть.
    async fn last_version(&self, artifact: ArtifactId)
        -> Result<Option<ArtifactVersion>, AppError>;
    /// Транзакционно вставляет новую версию с заданным номером и переназначает
    /// системный алиас `latest`. Уникальность `(artifact, number)` гарантируется БД.
    async fn insert_version(
        &self,
        artifact: ArtifactId,
        number: i64,
        manifest: &Manifest,
        metadata: &BTreeMap<String, String>,
    ) -> Result<ArtifactVersion, AppError>;
    /// Версия по номеру.
    async fn get_version(
        &self,
        artifact: ArtifactId,
        number: i64,
    ) -> Result<Option<ArtifactVersion>, AppError>;
    /// История версий артефакта (по возрастанию номера).
    async fn list_versions(&self, artifact: ArtifactId) -> Result<Vec<ArtifactVersion>, AppError>;

    /// Назначает алиас версии (создаёт или переназначает).
    async fn set_alias(
        &self,
        artifact: ArtifactId,
        name: &str,
        number: i64,
        is_system: bool,
    ) -> Result<(), AppError>;
    /// Удаляет алиас; `true`, если он существовал.
    async fn remove_alias(&self, artifact: ArtifactId, name: &str) -> Result<bool, AppError>;
    /// Разрешает алиас в номер версии.
    async fn resolve_alias(
        &self,
        artifact: ArtifactId,
        name: &str,
    ) -> Result<Option<i64>, AppError>;
    /// Список алиасов артефакта.
    async fn list_aliases(&self, artifact: ArtifactId) -> Result<Vec<VersionAlias>, AppError>;

    /// Удаляет артефакт со всеми версиями/манифестами/алиасами; blob'ы CAS
    /// остаются (прототип не делает GC). `true`, если артефакт существовал.
    async fn delete(&self, artifact: ArtifactId) -> Result<bool, AppError>;
    /// Удаляет конкретную версию артефакта (с её манифестом/метаданными/алиасами).
    /// `true`, если версия существовала.
    async fn delete_version(&self, artifact: ArtifactId, number: i64) -> Result<bool, AppError>;

    /// Разрешает глобальный PK версии в `(artifact_id, artifact_name, number)`.
    /// Возвращает `None`, если версия не найдена.
    async fn find_version_ref(
        &self,
        version: VersionId,
    ) -> Result<Option<(ArtifactId, String, i64)>, AppError>;
}

/// Хранилище образов: учёт по ключу переиспользования, статусы, алиасы и
/// сохранённые сборочные входы (для выдачи узлу).
#[async_trait]
pub trait ImageRepository: Send + Sync {
    /// Ищет образ задачи и профиля по ключу переиспользования (хешу контекста).
    async fn find_by_key(
        &self,
        task: TaskId,
        profile: &str,
        context_hash: &ContextHash,
    ) -> Result<Option<Image>, AppError>;
    /// Создаёт образ в статусе `Pending` с целевой ссылкой и сохранёнными
    /// сборочными входами (Containerfile + args). Уникальность —
    /// `(task, profile, context_hash)`.
    #[allow(clippy::too_many_arguments)]
    async fn create(
        &self,
        task: TaskId,
        profile: &str,
        context_hash: &ContextHash,
        commit: &str,
        image_ref: &str,
        containerfile: &str,
        args: &BTreeMap<String, String>,
    ) -> Result<Image, AppError>;
    /// Меняет статус образа (и, при готовности, фиксирует ссылку в реестре).
    async fn set_status(
        &self,
        id: ImageId,
        status: ImageStatus,
        image_ref: Option<&str>,
    ) -> Result<(), AppError>;
    /// Образ по идентификатору.
    async fn find(&self, id: ImageId) -> Result<Option<Image>, AppError>;
    /// Образы задачи (по возрастанию идентификатора).
    async fn list_by_task(&self, task: TaskId) -> Result<Vec<Image>, AppError>;
    /// Дописывает строки журнала сборки образа.
    async fn append_logs(&self, id: ImageId, lines: &[String]) -> Result<(), AppError>;
    /// Возвращает журнал сборки образа.
    async fn logs(&self, id: ImageId) -> Result<Vec<String>, AppError>;
    /// Сохранённые сборочные входы образа: `(containerfile, args, image_ref)`.
    async fn build_inputs(
        &self,
        id: ImageId,
    ) -> Result<Option<(String, BTreeMap<String, String>, String)>, AppError>;
    /// Назначает (создаёт/переназначает) системный алиас образа в пределах задачи.
    async fn set_alias(&self, task: TaskId, name: &str, image: ImageId) -> Result<(), AppError>;
    /// Удаляет алиас образа в пределах задачи; `true`, если он существовал.
    async fn remove_alias(&self, task: TaskId, name: &str) -> Result<bool, AppError>;
    /// Разрешает алиас образа задачи в идентификатор образа.
    async fn resolve_alias(&self, task: TaskId, name: &str) -> Result<Option<ImageId>, AppError>;
    /// Системные алиасы задачи: пары `(имя, образ)` по возрастанию имени. Нужны,
    /// чтобы показать, какие алиасы указывают на каждый образ.
    async fn list_aliases(&self, task: TaskId) -> Result<Vec<(String, ImageId)>, AppError>;
    /// Удаляет образ (его алиасы каскадно). `true`, если образ существовал.
    async fn delete(&self, id: ImageId) -> Result<bool, AppError>;
}

/// Хранилище запусков задач: создание с зафиксированным контекстом, статусы,
/// журнал исполнения, выборка ожидающих образа (для авто-цепочки build→run).
#[async_trait]
pub trait RunRepository: Send + Sync {
    /// Создаёт запуск в статусе `Created` с обеспечиваемым образом и параметрами.
    /// `initiator` — кто создал запуск: пользователь (ручное создание) или
    /// родительский запуск конвейера (вложенный запуск из кода задачи).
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
    ) -> Result<Run, AppError>;
    /// Привязывает произведённую версию артефакта к запуску (выход запуска).
    async fn add_output(&self, run: RunId, version: VersionId) -> Result<(), AppError>;
    /// Версии артефактов, произведённые запуском.
    async fn list_outputs(&self, run: RunId) -> Result<Vec<VersionId>, AppError>;
    /// Привязывает потреблённую версию артефакта к запуску (вход запуска).
    async fn add_input(&self, run: RunId, version: VersionId) -> Result<(), AppError>;
    /// Версии артефактов, потреблённые запуском (его входы).
    async fn list_inputs(&self, run: RunId) -> Result<Vec<VersionId>, AppError>;
    /// Запуск по идентификатору.
    async fn find(&self, id: RunId) -> Result<Option<Run>, AppError>;
    /// Запуски задачи (по возрастанию идентификатора).
    async fn list_by_task(&self, task: TaskId) -> Result<Vec<Run>, AppError>;
    /// Меняет статус запуска, фиксируя при необходимости отметки времени.
    async fn set_status(
        &self,
        id: RunId,
        status: RunStatus,
        started_at: Option<SystemTime>,
        finished_at: Option<SystemTime>,
    ) -> Result<(), AppError>;
    /// Дописывает строки журнала исполнения.
    async fn append_logs(&self, id: RunId, lines: &[String]) -> Result<(), AppError>;
    /// Возвращает журнал исполнения запуска.
    async fn logs(&self, id: RunId) -> Result<Vec<String>, AppError>;
    /// Запуски в статусе `Created`, ожидающие готовности указанного образа
    /// (для постановки run-задания после успешной сборки).
    async fn pending_for_image(&self, image_id: ImageId) -> Result<Vec<Run>, AppError>;
    /// Удаляет запуск по идентификатору. Возвращает `false`, если запуск не найден.
    async fn delete(&self, id: RunId) -> Result<bool, AppError>;
}

/// Каталог вывода запуска: код задачи пишет файлы в смонтированный
/// `{run_files_dir}/{run_uuid}` (env `QFLOW_RUN_DIR`), сервер раздаёт их только на
/// чтение по `GET /runs/{id}/file/{path}`. Каталог именуется глобальным uuid
/// запуска (не внутренним id). Запись делает сам контейнер через
/// bind-монтирование — порт нужен только для чтения/перечисления на сервере.
#[async_trait]
pub trait RunFileStore: Send + Sync {
    /// Содержимое файла `path` в каталоге запуска `run_uuid` (или `None`, если
    /// отсутствует). Реализация обязана отвергать абсолютные пути и компоненты `..`.
    async fn read(&self, run_uuid: &str, path: &str) -> Result<Option<Vec<u8>>, AppError>;
    /// Относительные пути файлов в каталоге запуска `run_uuid` (по возрастанию).
    async fn list(&self, run_uuid: &str) -> Result<Vec<String>, AppError>;
}

/// Персистентная очередь заданий (раздел 3.6): постановка, атомарная выдача узлу
/// (`claim`) по меткам, обновление статуса, возврат протухших заданий в очередь.
#[async_trait]
pub trait JobQueue: Send + Sync {
    /// Ставит задание в очередь (статус `Queued`). Для build-задания задаётся
    /// `image_id`, для run-задания — `run_id`.
    async fn enqueue(
        &self,
        job_type: JobType,
        image_id: Option<ImageId>,
        run_id: Option<RunId>,
        labels: &[String],
    ) -> Result<Job, AppError>;
    /// Атомарно выдаёт узлу старейшее `Queued`-задание, чьи метки ⊆ меток узла,
    /// помечая его `Assigned` за этим узлом. `None`, если подходящих нет.
    async fn claim(&self, node: NodeId, labels: &[String]) -> Result<Option<Job>, AppError>;
    /// Обновляет статус задания.
    async fn update(&self, id: JobId, status: JobStatus) -> Result<(), AppError>;
    /// Задание по идентификатору.
    async fn find(&self, id: JobId) -> Result<Option<Job>, AppError>;
    /// Возвращает в очередь (`Queued`) активные задания, закреплённые за
    /// указанными (протухшими) узлами. Возвращает число возвращённых заданий.
    async fn requeue_assigned_to(&self, nodes: &[NodeId]) -> Result<u64, AppError>;
    /// Активное (`Queued`/`Assigned`/`Running`) задание сборки данного образа, если есть.
    async fn find_active_by_image(&self, image: ImageId) -> Result<Option<Job>, AppError>;
}

/// Реестр узлов слоя исполнения: регистрация, активность (heartbeat), список,
/// выявление протухших.
#[async_trait]
pub trait NodeRegistry: Send + Sync {
    /// Регистрирует узел (или обновляет метки существующего по имени).
    async fn register(&self, name: &str, labels: &[String]) -> Result<Node, AppError>;
    /// Фиксирует активность узла.
    async fn heartbeat(&self, id: NodeId) -> Result<(), AppError>;
    /// Все известные узлы.
    async fn list(&self) -> Result<Vec<Node>, AppError>;
    /// Идентификаторы узлов, протухших к моменту `now` при пороге `ttl`.
    async fn stale(&self, now: SystemTime, ttl: Duration) -> Result<Vec<NodeId>, AppError>;
}

/// Запрос на сборку образа (вход адаптера `ContainerRuntime`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRequest {
    pub containerfile: String,
    pub args: BTreeMap<String, String>,
    /// Файлы сборочного контекста: `(путь, содержимое)`. В упрощённом прототипе
    /// для воспроизводимого профиля может быть пустым.
    pub context_files: Vec<(String, Vec<u8>)>,
    /// Целевая ссылка собираемого образа.
    pub image_ref: String,
}

/// Результат сборки.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuildOutput {
    pub logs: Vec<String>,
}

/// Запрос на запуск контейнера из готового образа (вход адаптера `ContainerRuntime`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// Ссылка готового образа в реестре.
    pub image_ref: String,
    /// Точка входа (переопределяет CMD образа), если задана.
    pub command: Option<Vec<String>>,
    pub workdir: Option<String>,
    pub env: BTreeMap<String, String>,
    /// Монтирования `(source, target)` (для профиля разработки).
    pub mounts: Vec<(String, String)>,
    /// Имя контейнера (для последующих stop/pause/resume).
    pub container_name: String,
}

/// Результат исполнения контейнера.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunOutput {
    pub success: bool,
    pub logs: Vec<String>,
}

/// Приёмник построчного вывода сборки/запуска. Адаптер `ContainerRuntime`
/// дёргает [`LogSink::line`] по мере поступления строк, узел батчит их и шлёт
/// серверу инкрементальными `running`-отчётами. В тестах/локально — [`NullSink`].
pub trait LogSink: Send + Sync {
    /// Принимает очередную строку журнала.
    fn line(&self, line: &str);
}

/// Приёмник-заглушка: вывод никуда не пишется (когда стрим не нужен).
pub struct NullSink;
impl LogSink for NullSink {
    fn line(&self, _line: &str) {}
}

/// Среда выполнения контейнеров (реализуется Podman-адаптером на узле).
#[async_trait]
pub trait ContainerRuntime: Send + Sync {
    /// Собирает образ по запросу, построчно отдавая журнал в `sink`;
    /// возвращает полный журнал сборки.
    async fn build(&self, req: BuildRequest, sink: &dyn LogSink) -> Result<BuildOutput, AppError>;
    /// Исполняет контейнер до завершения, построчно отдавая журнал в `sink`;
    /// возвращает успех и полный журнал.
    async fn run(&self, req: RunRequest, sink: &dyn LogSink) -> Result<RunOutput, AppError>;
    /// Останавливает контейнер по имени.
    async fn stop(&self, container_name: &str) -> Result<(), AppError>;
    /// Приостанавливает контейнер по имени.
    async fn pause(&self, container_name: &str) -> Result<(), AppError>;
    /// Возобновляет приостановленный контейнер по имени.
    async fn resume(&self, container_name: &str) -> Result<(), AppError>;
}

/// OCI-реестр образов (push/pull/exists через внешний инструмент).
#[async_trait]
pub trait ImageRegistry: Send + Sync {
    async fn push(&self, image_ref: &str) -> Result<(), AppError>;
    async fn pull(&self, image_ref: &str) -> Result<(), AppError>;
    async fn exists(&self, image_ref: &str) -> Result<bool, AppError>;
}
