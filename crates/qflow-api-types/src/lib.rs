//! Общие DTO HTTP API (запросы/ответы) — единый источник истины контракта
//! для `qflow-server` (delivery) и `qflow-client`. Только сериализация, без логики.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginResponse {
    pub token: String,
}

/// Единый формат тела ошибки HTTP API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProjectRequest {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectResponse {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRepoRequest {
    pub name: String,
    pub root_path: String,
    pub current_commit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoResponse {
    pub id: i64,
    pub name: String,
    pub root_path: String,
    pub current_commit: String,
    pub status: String,
}

/// Регистрация задачи: сервер читает `config_path` из рабочего дерева
/// репозитория через активную сессию CLI, парсит и валидирует.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterTaskRequest {
    pub repo_id: i64,
    pub config_path: String,
}

/// Представление параметра запуска в ответе задачи.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParameterView {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub ty: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Обязателен ли параметр (нет значения по умолчанию).
    pub required: bool,
    /// Значение по умолчанию — фронт предзаполняет им форму запуска.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<ParamValueDto>,
}

/// Окно задачи в ответе API: ESM-модуль web-компонента и имя custom element.
/// Host динамически импортирует `url` и монтирует `element`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowView {
    pub url: String,
    pub element: String,
}

/// Представление задачи в ответе API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskResponse {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub profiles: Vec<String>,
    pub parameters: Vec<ParameterView>,
    /// Конфигурация окна задачи, если задана в `qflow.yaml`.
    #[serde(default)]
    pub window: Option<WindowView>,
}

// --- Артефакты, версии, блобы, алиасы ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateArtifactRequest {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactResponse {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
}

/// Запись манифеста версии: путь файла, хеш содержимого, размер в байтах.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestEntryDto {
    pub path: String,
    pub hash: String,
    pub size: i64,
}

/// Регистрация версии: манифест (пути→хеши предварительно загруженных blob'ов)
/// и произвольные метаданные.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterVersionRequest {
    pub entries: Vec<ManifestEntryDto>,
    #[serde(default)]
    pub metadata: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionResponse {
    pub id: i64,
    pub number: i64,
    pub entries: Vec<ManifestEntryDto>,
    pub metadata: std::collections::BTreeMap<String, String>,
}

/// Ответ на загрузку blob'а: его контентный адрес.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlobResponse {
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetAliasRequest {
    pub name: String,
    pub number: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AliasResponse {
    pub name: String,
    pub number: i64,
    pub is_system: bool,
}

/// Запрос назначения алиаса образа (имя; цель — образ из пути).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetImageAliasRequest {
    pub name: String,
}

// --- Образы, задания, узлы ---

/// Запрос обеспечения образа задачи для профиля.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnsureImageRequest {
    pub profile: String,
}

/// Представление образа.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageResponse {
    pub id: i64,
    /// Глобальный идентификатор образа (UUID v4).
    #[serde(default)]
    pub uuid: String,
    pub task_id: i64,
    /// Порядковый номер образа в пределах задачи (отображаемый).
    #[serde(default)]
    pub task_image_number: i64,
    pub profile: String,
    pub context_hash: String,
    pub image_ref: Option<String>,
    pub commit: String,
    pub status: String,
    /// Системные алиасы, указывающие на образ (напр. `latest-release`).
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Начало сборки (epoch-секунды), если началась.
    pub started_at: Option<i64>,
    /// Завершение сборки (epoch-секунды), если терминальна.
    pub finished_at: Option<i64>,
}

/// Журнал сборки образа (построчно).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageLogsResponse {
    pub lines: Vec<String>,
}

/// Регистрация узла слоя исполнения.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterNodeRequest {
    pub name: String,
    #[serde(default)]
    pub labels: Vec<String>,
}

/// Представление узла.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeResponse {
    pub id: i64,
    pub name: String,
    pub labels: Vec<String>,
}

/// Запрос узла на выдачу задания (с его метками).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimJobRequest {
    #[serde(default)]
    pub labels: Vec<String>,
}

/// Выданное узлу задание со всем необходимым для исполнения.
///
/// Для build-задания значимы `containerfile`/`build_args`; для run-задания —
/// `run_id`/`command`/`workdir`/`env`/`mounts` (`image_ref` в обоих случаях —
/// ссылка образа: цель сборки либо образ для запуска).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimedJobDto {
    pub job_id: i64,
    pub job_type: String,
    pub image_id: Option<i64>,
    /// Сборочные входы (для build-задания).
    pub containerfile: String,
    pub build_args: std::collections::BTreeMap<String, String>,
    pub image_ref: String,
    /// Контекст исполнения (для run-задания).
    #[serde(default)]
    pub run_id: Option<i64>,
    /// Глобальный uuid запуска: имя контейнера и каталога вывода на узле.
    #[serde(default)]
    pub run_uuid: Option<String>,
    #[serde(default)]
    pub command: Option<Vec<String>>,
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub mounts: Vec<(String, String)>,
    /// Токен, ограниченный контекстом запуска (для run-задания): прокидывается
    /// узлом в контейнер для обращений кода задачи к SDK.
    #[serde(default)]
    pub run_token: Option<String>,
    /// Сборочный контекст (для build-задания): файлы дерева коммита, которые
    /// узел кладёт рядом с Containerfile перед `podman build`.
    #[serde(default)]
    pub context_files: Vec<(String, Vec<u8>)>,
}

/// Ответ на запрос выдачи: задание или его отсутствие.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimJobResponse {
    pub job: Option<ClaimedJobDto>,
}

/// Отчёт узла о статусе задания.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportJobStatusRequest {
    /// Один из: `running` | `done` | `failed`.
    pub status: String,
    /// Ссылка собранного образа (при `done` build-задания).
    pub image_ref: Option<String>,
    /// Журнал исполнения run-задания (при `done`/`failed`).
    #[serde(default)]
    pub logs: Vec<String>,
}

// --- Запуски ---

/// Значение параметра запуска (untagged: распознаётся по форме JSON).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ParamValueDto {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
}

/// Создание запуска: профиль и значения параметров.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRunRequest {
    pub profile: String,
    #[serde(default)]
    pub parameters: std::collections::BTreeMap<String, ParamValueDto>,
}

/// Ссылка на версию артефакта в контексте запуска: глобальный PK версии
/// плюс человекочитаемые имя артефакта и номер версии.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunArtifactRef {
    pub version_id: i64,
    pub artifact_name: String,
    pub number: i64,
}

/// Инициатор запуска для отображения в контексте: пользователь (ручное создание)
/// или родительский запуск конвейера. `kind` — `"user"` либо `"run"`; `id` —
/// идентификатор пользователя или запуска соответственно.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InitiatorView {
    pub kind: String,
    pub id: i64,
}

/// Представление запуска в ответе API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunView {
    pub id: i64,
    /// Глобальный идентификатор запуска (UUID v4).
    #[serde(default)]
    pub uuid: String,
    pub task_id: i64,
    /// Порядковый номер запуска в пределах задачи (отображаемый).
    #[serde(default)]
    pub task_run_number: i64,
    pub image_id: Option<i64>,
    pub profile: String,
    pub commit: String,
    pub status: String,
    /// Были ли незафиксированные изменения рабочего дерева на момент запуска.
    #[serde(default)]
    pub is_dirty: bool,
    pub is_reproducible: bool,
    pub parameters: std::collections::BTreeMap<String, ParamValueDto>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    /// Инициатор запуска (пользователь или родительский запуск), если известен.
    #[serde(default)]
    pub initiator: Option<InitiatorView>,
    /// Версии артефактов, произведённых запуском (с именем и номером).
    #[serde(default)]
    pub outputs: Vec<RunArtifactRef>,
    /// Версии артефактов, потреблённых запуском (с именем и номером).
    #[serde(default)]
    pub inputs: Vec<RunArtifactRef>,
}

/// Запрос на регистрацию входного артефакта запуска.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterInputRequest {
    pub artifact_id: i64,
    pub number: i64,
}

/// Журнал исполнения запуска.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunLogsResponse {
    pub lines: Vec<String>,
}

/// Контекст текущего запуска для кода задачи (`GET /sdk/context`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SdkContextResponse {
    pub run_id: i64,
    pub task_id: i64,
    pub project_id: i64,
    pub profile: String,
    pub parameters: std::collections::BTreeMap<String, ParamValueDto>,
}

// --- Протокол WS-сессии репозитория (`/repos/{id}/session`) ---

/// Операция, запрашиваемая сервером у CLI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "op")]
pub enum GatewayOp {
    /// Содержимое файла рабочего дерева.
    FileInWorkdir {
        path: String,
    },
    HasUncommittedChanges,
    ListCommits,
    /// Всё рабочее дерево файлов — сборочный контекст для образа.
    TreeInWorkdir,
}

/// Результат операции, возвращаемый CLI серверу.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "result")]
pub enum GatewayResult {
    File {
        content: Option<String>,
    },
    Dirty {
        dirty: bool,
    },
    Commits {
        commits: Vec<String>,
    },
    /// Файлы дерева коммита: пары (относительный путь, содержимое в байтах).
    Tree {
        files: Vec<(String, Vec<u8>)>,
    },
    Error {
        message: String,
    },
}

/// Сообщение CLI → сервер.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum SessionClientMsg {
    Sync {
        current_commit: String,
        paths: Vec<String>,
    },
    Response {
        request_id: u64,
        result: GatewayResult,
    },
}

/// Сообщение сервер → CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum SessionServerMsg {
    Request { request_id: u64, op: GatewayOp },
}

// --- Протокол WS `/events` ---

/// Сообщение клиент → сервер: подписка/отписка от топиков событий.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum EventClientMsg {
    Subscribe { topics: Vec<String> },
    Unsubscribe { topics: Vec<String> },
}

/// Событие домена в форме, передаваемой по WS `/events`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum EventDto {
    RunCreated {
        run: RunView,
    },
    RunChanged {
        run: RunView,
    },
    RunLogs {
        run_id: i64,
        lines: Vec<String>,
    },
    ImageChanged {
        image: ImageResponse,
    },
    ImageLogs {
        image_id: i64,
        lines: Vec<String>,
    },
    TaskRegistered {
        task: TaskResponse,
    },
    TaskChanged {
        task: TaskResponse,
    },
    ArtifactCreated {
        artifact: ArtifactResponse,
    },
    VersionRegistered {
        artifact_id: i64,
        version: VersionResponse,
    },
    AliasChanged {
        artifact_id: i64,
        alias: AliasResponse,
    },
    RepoConnected {
        repo: RepoResponse,
    },
    RepoDisconnected {
        id: i64,
    },
}

/// Сообщение сервер → клиент: событие в топике, на который оформлена подписка.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum EventServerMsg {
    Event { topic: String, event: EventDto },
}

// --- Протокол WS `/bus` ---

/// Сообщение клиент → сервер: подписка/публикация в межзадачной шине.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum BusClientMsg {
    Subscribe {
        topics: Vec<String>,
    },
    Unsubscribe {
        topics: Vec<String>,
    },
    Publish {
        topic: String,
        payload: serde_json::Value,
    },
}

/// Сообщение сервер → клиент: сообщение в топике или ошибка публикации.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum BusServerMsg {
    Message {
        topic: String,
        payload: serde_json::Value,
        run_id: Option<i64>,
        ts: i64,
    },
    Error {
        message: String,
    },
}

#[cfg(test)]
mod events_protocol_tests {
    use super::*;

    #[test]
    fn subscribe_round_trips_via_json() {
        let msg = EventClientMsg::Subscribe {
            topics: vec!["task/1".to_string(), "run/2".to_string()],
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert_eq!(json, r#"{"type":"Subscribe","topics":["task/1","run/2"]}"#);
        let back: EventClientMsg = serde_json::from_str(&json).unwrap();
        match back {
            EventClientMsg::Subscribe { topics } => {
                assert_eq!(topics, vec!["task/1".to_string(), "run/2".to_string()])
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn unsubscribe_round_trips_via_json() {
        let msg = EventClientMsg::Unsubscribe {
            topics: vec!["repos".to_string()],
        };
        let json = serde_json::to_string(&msg).unwrap();
        let back: EventClientMsg = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, EventClientMsg::Unsubscribe { .. }));
    }

    #[test]
    fn repo_disconnected_event_round_trips() {
        let dto = EventDto::RepoDisconnected { id: 7 };
        let json = serde_json::to_string(&dto).unwrap();
        assert_eq!(json, r#"{"kind":"RepoDisconnected","id":7}"#);
        let back: EventDto = serde_json::from_str(&json).unwrap();
        match back {
            EventDto::RepoDisconnected { id } => assert_eq!(id, 7),
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn server_msg_wraps_event_with_topic() {
        let msg = EventServerMsg::Event {
            topic: "repos".to_string(),
            event: EventDto::RepoDisconnected { id: 7 },
        };
        let json = serde_json::to_string(&msg).unwrap();
        let back: EventServerMsg = serde_json::from_str(&json).unwrap();
        match back {
            EventServerMsg::Event { topic, event } => {
                assert_eq!(topic, "repos");
                assert!(matches!(event, EventDto::RepoDisconnected { id: 7 }));
            }
        }
    }
}

#[cfg(test)]
mod bus_protocol_tests {
    use super::*;

    #[test]
    fn subscribe_round_trips_via_json() {
        let msg = BusClientMsg::Subscribe {
            topics: vec!["ohlcv/demo".to_string()],
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert_eq!(json, r#"{"type":"Subscribe","topics":["ohlcv/demo"]}"#);
        let back: BusClientMsg = serde_json::from_str(&json).unwrap();
        match back {
            BusClientMsg::Subscribe { topics } => {
                assert_eq!(topics, vec!["ohlcv/demo".to_string()])
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn unsubscribe_round_trips_via_json() {
        let msg = BusClientMsg::Unsubscribe {
            topics: vec!["signals/sma_cross".to_string()],
        };
        let json = serde_json::to_string(&msg).unwrap();
        let back: BusClientMsg = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, BusClientMsg::Unsubscribe { .. }));
    }

    #[test]
    fn publish_round_trips_via_json() {
        let msg = BusClientMsg::Publish {
            topic: "ohlcv/demo".to_string(),
            payload: serde_json::json!({"close": 1.0}),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let back: BusClientMsg = serde_json::from_str(&json).unwrap();
        match back {
            BusClientMsg::Publish { topic, payload } => {
                assert_eq!(topic, "ohlcv/demo");
                assert_eq!(payload, serde_json::json!({"close": 1.0}));
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn message_round_trips_via_json() {
        let msg = BusServerMsg::Message {
            topic: "ohlcv/demo".to_string(),
            payload: serde_json::json!({"close": 1.0}),
            run_id: Some(1),
            ts: 1700000000,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let back: BusServerMsg = serde_json::from_str(&json).unwrap();
        match back {
            BusServerMsg::Message {
                topic,
                payload,
                run_id,
                ts,
            } => {
                assert_eq!(topic, "ohlcv/demo");
                assert_eq!(payload, serde_json::json!({"close": 1.0}));
                assert_eq!(run_id, Some(1));
                assert_eq!(ts, 1700000000);
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn error_round_trips_via_json() {
        let msg = BusServerMsg::Error {
            message: "некорректный топик".to_string(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let back: BusServerMsg = serde_json::from_str(&json).unwrap();
        match back {
            BusServerMsg::Error { message } => assert_eq!(message, "некорректный топик"),
            other => panic!("unexpected variant: {other:?}"),
        }
    }
}
