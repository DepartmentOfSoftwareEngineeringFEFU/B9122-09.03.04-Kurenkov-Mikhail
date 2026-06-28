//! Клиент HTTP/WS API и reference SDK кода задач (Rust).
//! Код задач на других языках обращается к HTTP API напрямую (см. docs/api.md).

pub mod git;
pub mod sdk;
pub mod session;

use anyhow::{bail, Context};
use qflow_api_types::{
    ArtifactResponse, BlobResponse, ClaimJobRequest, ClaimJobResponse, ClaimedJobDto,
    CreateArtifactRequest, CreateProjectRequest, CreateRepoRequest, CreateRunRequest,
    EnsureImageRequest, ImageResponse, LoginRequest, LoginResponse, NodeResponse, ParamValueDto,
    ProjectResponse, RegisterNodeRequest, RegisterRequest, RegisterVersionRequest, RepoResponse,
    ReportJobStatusRequest, RunLogsResponse, RunView, SdkContextResponse, VersionResponse,
};
use std::collections::BTreeMap;

/// SHA-256 в hex — контентный адрес содержимого (совпадает с серверным CAS).
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// Базовый клиент платформы. Хранит базовый URL и (опционально) токен сессии.
#[derive(Debug, Clone)]
pub struct Client {
    pub base_url: String,
    pub token: Option<String>,
    http: reqwest::Client,
}

impl Client {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            token: None,
            http: reqwest::Client::new(),
        }
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Регистрирует пользователя.
    pub async fn register(&self, username: &str, password: &str) -> anyhow::Result<()> {
        let resp = self
            .http
            .post(format!("{}/auth/register", self.base_url))
            .json(&RegisterRequest {
                username: username.to_string(),
                password: password.to_string(),
            })
            .send()
            .await
            .context("запрос регистрации")?;
        if !resp.status().is_success() {
            bail!("регистрация не удалась: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Выполняет вход и возвращает выданный токен.
    pub async fn login(&self, username: &str, password: &str) -> anyhow::Result<String> {
        let resp = self
            .http
            .post(format!("{}/auth/login", self.base_url))
            .json(&LoginRequest {
                username: username.to_string(),
                password: password.to_string(),
            })
            .send()
            .await
            .context("запрос входа")?;
        if !resp.status().is_success() {
            bail!("вход не удался: HTTP {}", resp.status());
        }
        let body: LoginResponse = resp.json().await.context("разбор ответа входа")?;
        Ok(body.token)
    }

    /// Завершает сессию (отзывает текущий токен).
    pub async fn logout(&self) -> anyhow::Result<()> {
        let token = self.token.as_deref().context("токен не задан")?;
        let resp = self
            .http
            .post(format!("{}/auth/logout", self.base_url))
            .bearer_auth(token)
            .send()
            .await
            .context("запрос выхода")?;
        if !resp.status().is_success() {
            bail!("выход не удался: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Создаёт проект.
    pub async fn create_project(&self, name: &str) -> anyhow::Result<ProjectResponse> {
        let resp = self
            .authed(reqwest::Method::POST, "/projects")?
            .json(&CreateProjectRequest {
                name: name.to_string(),
            })
            .send()
            .await
            .context("создание проекта")?;
        if !resp.status().is_success() {
            bail!("создание проекта не удалось: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор проекта")
    }

    /// Возвращает список проектов.
    pub async fn list_projects(&self) -> anyhow::Result<Vec<ProjectResponse>> {
        let resp = self
            .authed(reqwest::Method::GET, "/projects")?
            .send()
            .await
            .context("список проектов")?;
        if !resp.status().is_success() {
            bail!("список проектов не удался: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор списка проектов")
    }

    /// Возвращает проект по идентификатору.
    pub async fn get_project(&self, id: i64) -> anyhow::Result<ProjectResponse> {
        let resp = self
            .authed(reqwest::Method::GET, &format!("/projects/{id}"))?
            .send()
            .await
            .context("получение проекта")?;
        if !resp.status().is_success() {
            bail!("получение проекта не удалось: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор проекта")
    }

    /// Удаляет проект по идентификатору.
    pub async fn delete_project(&self, id: i64) -> anyhow::Result<()> {
        let resp = self
            .authed(reqwest::Method::DELETE, &format!("/projects/{id}"))?
            .send()
            .await
            .context("удаление проекта")?;
        if !resp.status().is_success() {
            bail!("удаление проекта не удалось: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Регистрирует репозиторий.
    pub async fn register_repo(
        &self,
        name: &str,
        root_path: &str,
        current_commit: &str,
    ) -> anyhow::Result<RepoResponse> {
        let resp = self
            .authed(reqwest::Method::POST, "/repos")?
            .json(&CreateRepoRequest {
                name: name.to_string(),
                root_path: root_path.to_string(),
                current_commit: current_commit.to_string(),
            })
            .send()
            .await
            .context("регистрация репозитория")?;
        if !resp.status().is_success() {
            bail!("регистрация репозитория не удалась: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор репозитория")
    }

    /// Список репозиториев текущего пользователя.
    pub async fn list_repos(&self) -> anyhow::Result<Vec<RepoResponse>> {
        let resp = self
            .authed(reqwest::Method::GET, "/repos")?
            .send()
            .await
            .context("список репозиториев")?;
        if !resp.status().is_success() {
            bail!("список репозиториев не удался: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор списка репозиториев")
    }

    /// Регистрирует артефакт в проекте.
    pub async fn create_artifact(
        &self,
        project_id: i64,
        name: &str,
    ) -> anyhow::Result<ArtifactResponse> {
        let resp = self
            .authed(
                reqwest::Method::POST,
                &format!("/projects/{project_id}/artifacts"),
            )?
            .json(&CreateArtifactRequest {
                name: name.to_string(),
            })
            .send()
            .await
            .context("создание артефакта")?;
        if !resp.status().is_success() {
            bail!("создание артефакта не удалось: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор артефакта")
    }

    /// Список артефактов проекта.
    pub async fn list_artifacts(&self, project_id: i64) -> anyhow::Result<Vec<ArtifactResponse>> {
        let resp = self
            .authed(
                reqwest::Method::GET,
                &format!("/projects/{project_id}/artifacts"),
            )?
            .send()
            .await
            .context("список артефактов")?;
        if !resp.status().is_success() {
            bail!("список артефактов не удался: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор списка артефактов")
    }

    /// Находит артефакт проекта по имени (или создаёт, если отсутствует).
    pub async fn ensure_artifact(
        &self,
        project_id: i64,
        name: &str,
    ) -> anyhow::Result<ArtifactResponse> {
        if let Some(found) = self
            .list_artifacts(project_id)
            .await?
            .into_iter()
            .find(|a| a.name == name)
        {
            return Ok(found);
        }
        self.create_artifact(project_id, name).await
    }

    /// Проверяет наличие объекта в CAS (`HEAD /blobs/{hash}`).
    pub async fn has_blob(&self, hash: &str) -> anyhow::Result<bool> {
        let resp = self
            .authed(reqwest::Method::HEAD, &format!("/blobs/{hash}"))?
            .send()
            .await
            .context("проверка наличия blob")?;
        Ok(resp.status().is_success())
    }

    /// Загружает объект (сырое тело) и возвращает его контентный адрес.
    pub async fn put_blob(&self, bytes: Vec<u8>) -> anyhow::Result<String> {
        let resp = self
            .authed(reqwest::Method::POST, "/blobs")?
            .body(bytes)
            .send()
            .await
            .context("загрузка blob")?;
        if !resp.status().is_success() {
            bail!("загрузка blob не удалась: HTTP {}", resp.status());
        }
        let body: BlobResponse = resp.json().await.context("разбор ответа blob")?;
        Ok(body.hash)
    }

    /// Регистрирует версию артефакта. Возвращает `(создана_ли_новая, версия)`:
    /// при совпадении набора файлов с последней версией сервер отвечает 200.
    pub async fn register_version(
        &self,
        artifact_id: i64,
        request: &RegisterVersionRequest,
    ) -> anyhow::Result<(bool, VersionResponse)> {
        let resp = self
            .authed(
                reqwest::Method::POST,
                &format!("/artifacts/{artifact_id}/versions"),
            )?
            .json(request)
            .send()
            .await
            .context("регистрация версии")?;
        if !resp.status().is_success() {
            bail!("регистрация версии не удалась: HTTP {}", resp.status());
        }
        let created = resp.status() == reqwest::StatusCode::CREATED;
        let version: VersionResponse = resp.json().await.context("разбор версии")?;
        Ok((created, version))
    }

    /// Сквозная регистрация версии артефакта с локальной машины: разрешает
    /// проект по имени, обеспечивает артефакт, докачивает недостающие объекты
    /// (дедупликация по хешу) и регистрирует версию из манифеста.
    ///
    /// `files` — пары `(путь_в_манифесте, содержимое)`. Возвращает `(создана_ли
    /// новая версия, id_артефакта, версия)`. Id артефакта нужен для ссылки на
    /// бандл окна `/artifacts/{id}/versions/{n}/files/...`.
    pub async fn push_artifact(
        &self,
        project: &str,
        artifact: &str,
        files: Vec<(String, Vec<u8>)>,
    ) -> anyhow::Result<(bool, i64, VersionResponse)> {
        let project_id = self
            .list_projects()
            .await?
            .into_iter()
            .find(|p| p.name == project)
            .with_context(|| format!("проект '{project}' не найден"))?
            .id;
        let artifact = self.ensure_artifact(project_id, artifact).await?;

        let mut entries = Vec::with_capacity(files.len());
        for (path, bytes) in files {
            let hash = sha256_hex(&bytes);
            let size = bytes.len() as i64;
            if !self.has_blob(&hash).await? {
                self.put_blob(bytes).await?;
            }
            entries.push(qflow_api_types::ManifestEntryDto { path, hash, size });
        }
        let request = RegisterVersionRequest {
            entries,
            metadata: Default::default(),
        };
        let (created, version) = self.register_version(artifact.id, &request).await?;
        Ok((created, artifact.id, version))
    }

    /// Регистрирует задачу по `qflow.yaml` рабочего дерева (сервер читает файл через сессию CLI).
    pub async fn register_task(
        &self,
        project_id: i64,
        repo_id: i64,
        config_path: &str,
    ) -> anyhow::Result<qflow_api_types::TaskResponse> {
        let resp = self
            .authed(
                reqwest::Method::POST,
                &format!("/projects/{project_id}/tasks"),
            )?
            .json(&qflow_api_types::RegisterTaskRequest {
                repo_id,
                config_path: config_path.to_string(),
            })
            .send()
            .await
            .context("регистрация задачи")?;
        if !resp.status().is_success() {
            bail!("регистрация задачи не удалась: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор задачи")
    }

    /// Обеспечивает образ задачи для профиля (переиспользование или сборка).
    pub async fn ensure_image(&self, task_id: i64, profile: &str) -> anyhow::Result<ImageResponse> {
        let resp = self
            .authed(reqwest::Method::POST, &format!("/tasks/{task_id}/images"))?
            .json(&EnsureImageRequest {
                profile: profile.to_string(),
            })
            .send()
            .await
            .context("обеспечение образа")?;
        if !resp.status().is_success() {
            bail!("обеспечение образа не удалось: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор образа")
    }

    /// Возвращает образ по идентификатору.
    pub async fn get_image(&self, id: i64) -> anyhow::Result<ImageResponse> {
        let resp = self
            .authed(reqwest::Method::GET, &format!("/images/{id}"))?
            .send()
            .await
            .context("получение образа")?;
        if !resp.status().is_success() {
            bail!("получение образа не удалось: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор образа")
    }

    /// Регистрирует узел слоя исполнения, возвращает его идентификатор.
    pub async fn register_node(&self, name: &str, labels: &[String]) -> anyhow::Result<i64> {
        let resp = self
            .authed(reqwest::Method::POST, "/nodes/register")?
            .json(&RegisterNodeRequest {
                name: name.to_string(),
                labels: labels.to_vec(),
            })
            .send()
            .await
            .context("регистрация узла")?;
        if !resp.status().is_success() {
            bail!("регистрация узла не удалась: HTTP {}", resp.status());
        }
        let node: NodeResponse = resp.json().await.context("разбор узла")?;
        Ok(node.id)
    }

    /// Отмечает активность узла.
    pub async fn heartbeat(&self, node_id: i64) -> anyhow::Result<()> {
        let resp = self
            .authed(
                reqwest::Method::POST,
                &format!("/nodes/{node_id}/heartbeat"),
            )?
            .send()
            .await
            .context("heartbeat узла")?;
        if !resp.status().is_success() {
            bail!("heartbeat не удался: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Запрашивает выдачу задания узлу по его меткам.
    pub async fn claim_job(
        &self,
        node_id: i64,
        labels: &[String],
    ) -> anyhow::Result<Option<ClaimedJobDto>> {
        let resp = self
            .authed(
                reqwest::Method::POST,
                &format!("/nodes/{node_id}/jobs/claim"),
            )?
            .json(&ClaimJobRequest {
                labels: labels.to_vec(),
            })
            .send()
            .await
            .context("запрос задания")?;
        if !resp.status().is_success() {
            bail!("запрос задания не удался: HTTP {}", resp.status());
        }
        let body: ClaimJobResponse = resp.json().await.context("разбор задания")?;
        Ok(body.job)
    }

    /// Отчитывается о статусе задания (`running` | `done` | `failed`).
    pub async fn report_job_status(
        &self,
        job_id: i64,
        status: &str,
        image_ref: Option<&str>,
        logs: &[String],
    ) -> anyhow::Result<()> {
        let resp = self
            .authed(reqwest::Method::POST, &format!("/jobs/{job_id}/status"))?
            .json(&ReportJobStatusRequest {
                status: status.to_string(),
                image_ref: image_ref.map(str::to_string),
                logs: logs.to_vec(),
            })
            .send()
            .await
            .context("отчёт о задании")?;
        if !resp.status().is_success() {
            bail!("отчёт о задании не удался: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Создаёт запуск задачи по профилю с параметрами.
    pub async fn create_run(
        &self,
        task_id: i64,
        profile: &str,
        parameters: BTreeMap<String, ParamValueDto>,
    ) -> anyhow::Result<RunView> {
        let resp = self
            .authed(reqwest::Method::POST, &format!("/tasks/{task_id}/runs"))?
            .json(&CreateRunRequest {
                profile: profile.to_string(),
                parameters,
            })
            .send()
            .await
            .context("создание запуска")?;
        if !resp.status().is_success() {
            bail!("создание запуска не удалось: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор запуска")
    }

    /// Возвращает запуск по идентификатору.
    pub async fn get_run(&self, id: i64) -> anyhow::Result<RunView> {
        let resp = self
            .authed(reqwest::Method::GET, &format!("/runs/{id}"))?
            .send()
            .await
            .context("получение запуска")?;
        if !resp.status().is_success() {
            bail!("получение запуска не удалось: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор запуска")
    }

    /// Возвращает запуски задачи.
    pub async fn list_runs(&self, task_id: i64) -> anyhow::Result<Vec<RunView>> {
        let resp = self
            .authed(reqwest::Method::GET, &format!("/tasks/{task_id}/runs"))?
            .send()
            .await
            .context("список запусков")?;
        if !resp.status().is_success() {
            bail!("список запусков не удался: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор списка запусков")
    }

    /// Возвращает журнал исполнения запуска.
    pub async fn run_logs(&self, id: i64) -> anyhow::Result<Vec<String>> {
        let resp = self
            .authed(reqwest::Method::GET, &format!("/runs/{id}/logs"))?
            .send()
            .await
            .context("журнал запуска")?;
        if !resp.status().is_success() {
            bail!("журнал запуска не удался: HTTP {}", resp.status());
        }
        let body: RunLogsResponse = resp.json().await.context("разбор журнала")?;
        Ok(body.lines)
    }

    /// Читает файл каталога вывода запуска (`GET /runs/{id}/file/{path}`). `None`,
    /// если файла нет. Запись делает сам код задачи через смонтированный
    /// `QFLOW_RUN_DIR`; этот метод — для чтения (тесты, инструменты).
    pub async fn get_run_file(&self, run_id: i64, path: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let resp = self
            .authed(reqwest::Method::GET, &format!("/runs/{run_id}/file/{path}"))?
            .send()
            .await
            .context("чтение файла запуска")?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            bail!("чтение файла запуска не удалось: HTTP {}", resp.status());
        }
        let bytes = resp.bytes().await.context("тело файла запуска")?;
        Ok(Some(bytes.to_vec()))
    }

    /// Управляет запуском: `stop` | `pause` | `resume`.
    pub async fn control_run(&self, id: i64, action: &str) -> anyhow::Result<()> {
        let resp = self
            .authed(reqwest::Method::POST, &format!("/runs/{id}/{action}"))?
            .send()
            .await
            .context("управление запуском")?;
        if !resp.status().is_success() {
            bail!("управление запуском не удалось: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Контекст запуска для кода задачи (`GET /sdk/context`): доступен по
    /// run-scoped токену. Возвращает id запуска/задачи/проекта, профиль и параметры.
    pub async fn sdk_context(&self) -> anyhow::Result<SdkContextResponse> {
        let resp = self
            .authed(reqwest::Method::GET, "/sdk/context")?
            .send()
            .await
            .context("контекст запуска")?;
        if !resp.status().is_success() {
            bail!("контекст запуска не удался: HTTP {}", resp.status());
        }
        resp.json().await.context("разбор контекста запуска")
    }

    /// Заготовка запроса с Bearer-токеном к защищённому эндпоинту.
    fn authed(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> anyhow::Result<reqwest::RequestBuilder> {
        let token = self.token.as_deref().context("токен не задан")?;
        Ok(self
            .http
            .request(method, format!("{}{}", self.base_url, path))
            .bearer_auth(token))
    }
}
