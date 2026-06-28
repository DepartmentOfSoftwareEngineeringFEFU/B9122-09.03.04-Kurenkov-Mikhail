//! HTTP-обработчики аутентификации.

use crate::error::ApiError;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::{Extension, Json};
use qflow_api_types::{
    AliasResponse, ArtifactResponse, BlobResponse, ClaimJobRequest, ClaimJobResponse,
    ClaimedJobDto, CreateArtifactRequest, CreateProjectRequest, CreateRepoRequest,
    CreateRunRequest, EnsureImageRequest, ImageLogsResponse, ImageResponse, InitiatorView,
    LoginRequest, LoginResponse, ManifestEntryDto, NodeResponse, ParamValueDto, ParameterView,
    ProjectResponse, RegisterInputRequest, RegisterNodeRequest, RegisterRequest,
    RegisterTaskRequest, RegisterVersionRequest, RepoResponse, ReportJobStatusRequest,
    RunArtifactRef, RunLogsResponse, RunView, SdkContextResponse, SetAliasRequest,
    SetImageAliasRequest, TaskResponse, VersionResponse, WindowView,
};
use qflow_application::artifacts::RegisterOutcome;
use qflow_application::auth::Claims;
use qflow_application::error::AppError;
use qflow_application::images::EnsureImageOutcome;
use qflow_domain::artifact::{Artifact, ArtifactVersion};
use qflow_domain::ids::{
    ArtifactId, ContentHash, ImageId, JobId, NodeId, ProjectId, RepoId, RunId, TaskId,
};
use qflow_domain::image::Image;
use qflow_domain::job::{Job, JobStatus};
use qflow_domain::manifest::{Manifest, ManifestEntry};
use qflow_domain::parameter::ParamValue;
use qflow_domain::project::Project;
use qflow_domain::repository::Repository;
use qflow_domain::run::{Initiator, Run};
use qflow_domain::task::Task;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

fn project_response(project: Project) -> ProjectResponse {
    ProjectResponse {
        id: project.id.value(),
        name: project.name,
    }
}

pub(crate) fn repo_response(repo: Repository) -> RepoResponse {
    RepoResponse {
        id: repo.id.value(),
        name: repo.name,
        root_path: repo.root_path,
        current_commit: repo.current_commit,
        status: repo.status.as_str().to_string(),
    }
}

/// `POST /auth/register` — регистрация пользователя.
pub async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let user = state.register.execute(&req.username, &req.password).await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "id": user.id.value() })),
    ))
}

/// `POST /auth/login` — проверка учётных данных и выдача токена.
pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    let token = state.login.execute(&req.username, &req.password).await?;
    Ok(Json(LoginResponse { token }))
}

/// `POST /auth/logout` — отзыв предъявленного токена (требует аутентификации).
pub async fn logout(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> Result<StatusCode, ApiError> {
    state.logout.execute(&claims).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /projects` — создание проекта.
pub async fn create_project(
    State(state): State<AppState>,
    Json(req): Json<CreateProjectRequest>,
) -> Result<(StatusCode, Json<ProjectResponse>), ApiError> {
    let project = state.create_project.execute(&req.name).await?;
    Ok((StatusCode::CREATED, Json(project_response(project))))
}

/// `GET /projects` — список проектов.
pub async fn list_projects(
    State(state): State<AppState>,
) -> Result<Json<Vec<ProjectResponse>>, ApiError> {
    let projects = state.list_projects.execute().await?;
    Ok(Json(projects.into_iter().map(project_response).collect()))
}

/// `GET /projects/{id}` — получение проекта.
pub async fn get_project(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<ProjectResponse>, ApiError> {
    let project = state.get_project.execute(ProjectId::new(id)).await?;
    Ok(Json(project_response(project)))
}

/// `DELETE /projects/{id}` — удаление проекта (каскад по дочерним сущностям).
pub async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.delete_project.execute(ProjectId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn task_response(task: Task) -> TaskResponse {
    let config = task.config;
    TaskResponse {
        id: task.id.value(),
        project_id: task.project_id.value(),
        name: config.name,
        description: config.description,
        profiles: config.profiles.into_iter().map(|p| p.name).collect(),
        parameters: config
            .parameters
            .params
            .into_iter()
            .map(|p| ParameterView {
                name: p.name,
                description: p.description,
                ty: p.ty.as_str().to_string(),
                min: p.min,
                max: p.max,
                required: p.default.is_none(),
                default: p.default.as_ref().map(param_domain_to_dto),
            })
            .collect(),
        window: config.window.map(|w| WindowView {
            url: w.url,
            element: w.element,
        }),
    }
}

/// `POST /projects/{id}/tasks` — регистрация задачи по `qflow.yaml`.
pub async fn create_task(
    State(state): State<AppState>,
    Path(project_id): Path<i64>,
    Json(req): Json<RegisterTaskRequest>,
) -> Result<(StatusCode, Json<TaskResponse>), ApiError> {
    let task = state
        .register_task
        .execute(
            ProjectId::new(project_id),
            RepoId::new(req.repo_id),
            &req.config_path,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(task_response(task))))
}

/// `GET /tasks/{id}` — конфигурация задачи. Доступно коду задачи (run-scoped):
/// оркестратор читает соседнюю задачу своего проекта. Чужая задача → 404.
pub async fn get_task(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<i64>,
) -> Result<Json<TaskResponse>, ApiError> {
    let task = state.get_task.execute(TaskId::new(id)).await?;
    guard_project_in_scope(&claims, task.project_id.value())?;
    Ok(Json(task_response(task)))
}

/// `DELETE /tasks/{id}` — удаление задачи (отказ `409`, если есть образы/запуски).
pub async fn delete_task(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.delete_task.execute(TaskId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /projects/{id}/tasks` — список задач проекта. Доступно коду задачи
/// (run-scoped) в пределах своего проекта: оркестратор находит задачи по имени.
pub async fn list_tasks(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(project_id): Path<i64>,
) -> Result<Json<Vec<TaskResponse>>, ApiError> {
    guard_project_in_scope(&claims, project_id)?;
    let tasks = state.list_tasks.execute(ProjectId::new(project_id)).await?;
    Ok(Json(tasks.into_iter().map(task_response).collect()))
}

/// `POST /repos` — регистрация репозитория (владелец — текущий пользователь).
pub async fn create_repo(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(req): Json<CreateRepoRequest>,
) -> Result<(StatusCode, Json<RepoResponse>), ApiError> {
    let owner = claims.user_id().ok_or(AppError::Unauthorized)?;
    let repo = state
        .register_repo
        .execute(owner, &req.name, &req.root_path, &req.current_commit)
        .await?;
    Ok((StatusCode::CREATED, Json(repo_response(repo))))
}

/// `GET /repos` — список репозиториев текущего пользователя.
pub async fn list_repos(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<Vec<RepoResponse>>, ApiError> {
    let owner = claims.user_id().ok_or(AppError::Unauthorized)?;
    let repos = state.list_repos.execute(owner).await?;
    Ok(Json(repos.into_iter().map(repo_response).collect()))
}

/// `GET /repos/{id}/tree` — пути рабочего дерева репозитория (для дерева файлов в UI, #10).
pub async fn repo_tree(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<String>>, ApiError> {
    let repo_id = RepoId::new(id);
    let repo = state.get_repo.execute(repo_id).await?;
    if Some(repo.owner) != claims.user_id() {
        // Скрываем существование чужого репозитория.
        return Err(AppError::NotFound(format!("репозиторий {id}")).into());
    }
    let paths = state.get_repo_tree.execute(repo_id).await?;
    Ok(Json(paths))
}

// --- Артефакты, версии, блобы, алиасы ---

pub(crate) fn artifact_response(a: Artifact) -> ArtifactResponse {
    ArtifactResponse {
        id: a.id.value(),
        project_id: a.project_id.value(),
        name: a.name,
    }
}

pub(crate) fn version_response(v: ArtifactVersion) -> VersionResponse {
    VersionResponse {
        id: v.id.value(),
        number: v.number,
        entries: v
            .manifest
            .entries
            .into_iter()
            .map(|e| ManifestEntryDto {
                path: e.path,
                hash: e.hash.as_str().to_string(),
                size: e.size,
            })
            .collect(),
        metadata: v.metadata,
    }
}

fn to_manifest(entries: Vec<ManifestEntryDto>) -> Manifest {
    Manifest::new(
        entries
            .into_iter()
            .map(|e| ManifestEntry {
                path: e.path,
                hash: ContentHash::new(e.hash),
                size: e.size,
            })
            .collect(),
    )
}

/// Run-scoped токен ограничен своим проектом: обращение к чужому проекту → 404
/// (как и для артефактов — чужие проекты коду задачи не видны). Пользовательский
/// токен ограничений не имеет.
fn guard_project_in_scope(claims: &Claims, project_id: i64) -> Result<(), ApiError> {
    if let Some((_run, scope)) = claims.run_scope() {
        if scope.value() != project_id {
            return Err(AppError::NotFound(format!("проект {project_id}")).into());
        }
    }
    Ok(())
}

/// `POST /projects/{id}/artifacts` — регистрация артефакта. Доступно коду задачи
/// (run-scoped) в пределах своего проекта — сохранение выходов по умолчанию.
pub async fn create_artifact(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(project_id): Path<i64>,
    Json(req): Json<CreateArtifactRequest>,
) -> Result<(StatusCode, Json<ArtifactResponse>), ApiError> {
    guard_project_in_scope(&claims, project_id)?;
    let artifact = state
        .register_artifact
        .execute(ProjectId::new(project_id), &req.name)
        .await?;
    Ok((StatusCode::CREATED, Json(artifact_response(artifact))))
}

/// `GET /projects/{id}/artifacts` — список артефактов проекта (run-scoped — только
/// свой проект).
pub async fn list_artifacts(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(project_id): Path<i64>,
) -> Result<Json<Vec<ArtifactResponse>>, ApiError> {
    guard_project_in_scope(&claims, project_id)?;
    let artifacts = state
        .list_artifacts
        .execute(ProjectId::new(project_id))
        .await?;
    Ok(Json(artifacts.into_iter().map(artifact_response).collect()))
}

/// `GET /artifacts/{id}` — артефакт по идентификатору.
pub async fn get_artifact(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<ArtifactResponse>, ApiError> {
    let artifact = state.get_artifact.execute(ArtifactId::new(id)).await?;
    Ok(Json(artifact_response(artifact)))
}

/// `HEAD /blobs/{hash}` — проверка наличия объекта в CAS.
pub async fn head_blob(
    State(state): State<AppState>,
    Path(hash): Path<String>,
) -> Result<StatusCode, ApiError> {
    let exists = state.blobs.has(&ContentHash::new(hash)).await?;
    Ok(if exists {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    })
}

/// `POST /blobs` — загрузка объекта (сырое тело); возвращает контентный адрес.
pub async fn post_blob(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<(StatusCode, Json<BlobResponse>), ApiError> {
    let hash = state.put_blob.execute(body.to_vec()).await?;
    Ok((
        StatusCode::CREATED,
        Json(BlobResponse {
            hash: hash.as_str().to_string(),
        }),
    ))
}

/// `POST /artifacts/{id}/versions` — регистрация версии (манифест + метаданные).
/// Новая версия → 201; совпадение набора файлов с последней → 200.
///
/// Для run-scoped токена версия дополнительно привязывается к запуску как его
/// выход (с проверкой, что артефакт в пределах проекта запуска).
pub async fn register_version(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<i64>,
    Json(req): Json<RegisterVersionRequest>,
) -> Result<(StatusCode, Json<VersionResponse>), ApiError> {
    let artifact = ArtifactId::new(id);
    let manifest = to_manifest(req.entries);
    let outcome = if let Some((run_id, project_id)) = claims.run_scope() {
        guard_artifact_in_project(&state, artifact, project_id).await?;
        state
            .register_output_version
            .execute(run_id, artifact, manifest, req.metadata)
            .await?
    } else {
        state
            .register_version
            .execute(artifact, manifest, req.metadata)
            .await?
    };
    let (status, version) = match outcome {
        RegisterOutcome::Created(v) => (StatusCode::CREATED, v),
        RegisterOutcome::Unchanged(v) => (StatusCode::OK, v),
    };
    Ok((status, Json(version_response(version))))
}

/// Проверяет, что артефакт принадлежит проекту run-scoped токена, иначе 404
/// (run-scoped токен не должен видеть артефакты чужих проектов).
async fn guard_artifact_in_project(
    state: &AppState,
    artifact: ArtifactId,
    project_id: ProjectId,
) -> Result<(), ApiError> {
    let a = state.get_artifact.execute(artifact).await?;
    if a.project_id != project_id {
        return Err(AppError::NotFound(format!("артефакт {}", artifact.value())).into());
    }
    Ok(())
}

/// `GET /artifacts/{id}/versions/{n}` — манифест и метаданные версии.
pub async fn get_version(
    State(state): State<AppState>,
    Path((id, number)): Path<(i64, i64)>,
) -> Result<Json<VersionResponse>, ApiError> {
    let version = state
        .get_version
        .execute(ArtifactId::new(id), number)
        .await?;
    Ok(Json(version_response(version)))
}

/// `GET /artifacts/{id}/versions` — история версий.
pub async fn list_versions(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<VersionResponse>>, ApiError> {
    let versions = state.list_versions.execute(ArtifactId::new(id)).await?;
    Ok(Json(versions.into_iter().map(version_response).collect()))
}

/// `GET /artifacts/{id}/versions/{n}/files/*path` — выдача файла версии.
pub async fn serve_version_file(
    State(state): State<AppState>,
    Path((id, number, path)): Path<(i64, i64, String)>,
    headers: HeaderMap,
    Query(q): Query<FileAuthQuery>,
) -> Result<impl IntoResponse, ApiError> {
    // Аутентификация: заголовок `Authorization` (код задачи через SDK) ИЛИ
    // query `?token=` — браузерная динамическая загрузка модуля окна задачи не
    // шлёт заголовок (§3.7.5), поэтому маршрут вне групп middleware.
    let token = bearer_header(&headers)
        .or(q.token.as_deref())
        .ok_or(AppError::Unauthorized)?;
    state.authenticate.execute(token).await?;

    let bytes = state
        .serve_version_file
        .execute(ArtifactId::new(id), number, &path)
        .await?;
    Ok(([(header::CONTENT_TYPE, file_mime(&path))], bytes))
}

/// `GET /project/{project}/artifact/{artifact}/{version}/files/*path` — выдача
/// файла версии артефакта по ИМЕНАМ проекта и артефакта (вместо числовых id) и
/// номеру-или-тегу версии. Удобная адресация окна задачи в `qflow.yaml`.
/// Аутентификация — как у выдачи по id (заголовок ИЛИ `?token=`), маршрут вне
/// групп middleware.
///
/// Имя артефакта может содержать `/` (пространства имён задач, например
/// `strategies/trend_follower/train_window`), поэтому маршрут принимает
/// единый wildcard, а `{artifact}/{version}/files/{path}` разбирается вручную.
///
/// Публичный (без авторизации): это маршрут адресации модуля окна задачи, а
/// браузерный `import()` вложенного модуля (`index.js` → `import './chart.mjs'`)
/// не несёт ни заголовка Authorization, ни `?token=` — относительный спецификатор
/// не наследует query. Прототип: файлы окон считаем публично читаемыми (§3.7.5).
pub async fn serve_artifact_file_by_name(
    State(state): State<AppState>,
    Path((project, rest)): Path<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let (artifact, version, path) = split_artifact_file_path(&rest)
        .ok_or_else(|| AppError::NotFound("файл версии артефакта".to_string()))?;

    let bytes = state
        .serve_artifact_file_by_name
        .execute(&project, artifact, version, path)
        .await?;
    Ok(([(header::CONTENT_TYPE, file_mime(path))], bytes))
}

/// Разбирает `{артефакт}/{версия}/files/{путь}`: артефакт ищется как часть до
/// последнего `/` перед литералом `files`, версия — сегмент между ними.
fn split_artifact_file_path(rest: &str) -> Option<(&str, &str, &str)> {
    let (head, path) = rest.split_once("/files/")?;
    let (artifact, version) = head.rsplit_once('/')?;
    if artifact.is_empty() || version.is_empty() || path.is_empty() {
        return None;
    }
    Some((artifact, version, path))
}

/// Токен из query для браузерной загрузки файлов версий (модуль окна задачи).
#[derive(Debug, serde::Deserialize)]
pub struct FileAuthQuery {
    token: Option<String>,
}

/// Bearer-токен из заголовка `Authorization`, если он есть.
fn bearer_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

/// MIME файла версии по расширению. ESM-модули (`.js`/`.mjs`) обязаны
/// отдаваться как `text/javascript`, иначе браузер отклонит `import()`.
fn file_mime(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("ndjson") => "application/x-ndjson; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// `POST /artifacts/{id}/aliases` — назначение пользовательского алиаса версии.
pub async fn set_alias(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<SetAliasRequest>,
) -> Result<StatusCode, ApiError> {
    state
        .set_version_alias
        .execute(ArtifactId::new(id), &req.name, req.number)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /artifacts/{id}/aliases` — список алиасов артефакта.
pub async fn list_aliases(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<AliasResponse>>, ApiError> {
    let aliases = state.list_aliases.execute(ArtifactId::new(id)).await?;
    Ok(Json(
        aliases
            .into_iter()
            .map(|a| AliasResponse {
                name: a.name,
                number: a.number,
                is_system: a.is_system,
            })
            .collect(),
    ))
}

/// `GET /artifacts/{id}/aliases/{name}` — разрешение алиаса в номер версии.
pub async fn resolve_alias(
    State(state): State<AppState>,
    Path((id, name)): Path<(i64, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let number = state
        .resolve_alias
        .execute(ArtifactId::new(id), &name)
        .await?;
    Ok(Json(serde_json::json!({ "name": name, "number": number })))
}

/// `DELETE /artifacts/{id}/aliases/{name}` — удаление алиаса.
pub async fn delete_alias(
    State(state): State<AppState>,
    Path((id, name)): Path<(i64, String)>,
) -> Result<StatusCode, ApiError> {
    state
        .remove_version_alias
        .execute(ArtifactId::new(id), &name)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /artifacts/{id}` — удаление артефакта (метаданные/версии/алиасы;
/// blob'ы CAS остаются).
pub async fn delete_artifact(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.delete_artifact.execute(ArtifactId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /artifacts/{id}/versions/{n}` — удаление версии артефакта.
pub async fn delete_version(
    State(state): State<AppState>,
    Path((id, n)): Path<(i64, i64)>,
) -> Result<StatusCode, ApiError> {
    state.delete_version.execute(ArtifactId::new(id), n).await?;
    Ok(StatusCode::NO_CONTENT)
}

// --- Образы, задания, узлы ---

/// `GET /images/{id}/aliases` — алиасы, указывающие на образ.
pub async fn list_image_aliases(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<String>>, ApiError> {
    let image = state
        .images
        .find(ImageId::new(id))
        .await?
        .ok_or_else(|| AppError::NotFound(format!("образ {id}")))?;
    let all = state.images.list_aliases(image.task_id).await?;
    Ok(Json(aliases_of(&all, image.id)))
}

/// `POST /images/{id}/aliases` — назначение алиаса образу (в пределах его задачи).
pub async fn set_image_alias(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<SetImageAliasRequest>,
) -> Result<StatusCode, ApiError> {
    let image = state
        .images
        .find(ImageId::new(id))
        .await?
        .ok_or_else(|| AppError::NotFound(format!("образ {id}")))?;
    state
        .images
        .set_alias(image.task_id, &req.name, image.id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /images/{id}/aliases/{name}` — удаление алиаса образа.
pub async fn delete_image_alias(
    State(state): State<AppState>,
    Path((id, name)): Path<(i64, String)>,
) -> Result<StatusCode, ApiError> {
    let image = state
        .images
        .find(ImageId::new(id))
        .await?
        .ok_or_else(|| AppError::NotFound(format!("образ {id}")))?;
    state.images.remove_alias(image.task_id, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn image_response(image: Image, aliases: Vec<String>) -> ImageResponse {
    ImageResponse {
        id: image.id.value(),
        uuid: image.uuid,
        task_id: image.task_id.value(),
        task_image_number: image.task_image_number,
        profile: image.profile_name,
        context_hash: image.context_hash.as_str().to_string(),
        image_ref: image.image_ref,
        commit: image.commit,
        status: image.status.as_str().to_string(),
        aliases,
        started_at: time_to_epoch(image.started_at),
        finished_at: time_to_epoch(image.finished_at),
    }
}

/// Имена системных алиасов задачи, указывающих на образ `image`.
pub(crate) fn aliases_of(all: &[(String, ImageId)], image: ImageId) -> Vec<String> {
    all.iter()
        .filter(|(_, id)| *id == image)
        .map(|(name, _)| name.clone())
        .collect()
}

/// `POST /tasks/{id}/images` — обеспечение образа (переиспользование или сборка).
/// Новая сборка → 201; переиспользование готового образа → 200.
pub async fn ensure_image(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<EnsureImageRequest>,
) -> Result<(StatusCode, Json<ImageResponse>), ApiError> {
    let outcome = state
        .ensure_image
        .execute(TaskId::new(id), &req.profile)
        .await?;
    let (status, image) = match outcome {
        EnsureImageOutcome::Building { image, .. } => (StatusCode::CREATED, image),
        EnsureImageOutcome::Reused(image) => (StatusCode::OK, image),
    };
    let aliases = state.images.list_aliases(image.task_id).await?;
    let names = aliases_of(&aliases, image.id);
    Ok((status, Json(image_response(image, names))))
}

/// `GET /tasks/{id}/images` — образы задачи с системными алиасами и метками времени.
pub async fn list_task_images(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<ImageResponse>>, ApiError> {
    let task = TaskId::new(id);
    let images = state.images.list_by_task(task).await?;
    let aliases = state.images.list_aliases(task).await?;
    let out = images
        .into_iter()
        .map(|image| {
            let names = aliases_of(&aliases, image.id);
            image_response(image, names)
        })
        .collect();
    Ok(Json(out))
}

/// `GET /images/{id}/logs` — построчный журнал сборки образа.
pub async fn image_logs(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<ImageLogsResponse>, ApiError> {
    let lines = state.images.logs(ImageId::new(id)).await?;
    Ok(Json(ImageLogsResponse { lines }))
}

/// `GET /images/{id}` — образ по идентификатору.
pub async fn get_image(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<ImageResponse>, ApiError> {
    let image = state
        .images
        .find(ImageId::new(id))
        .await?
        .ok_or_else(|| AppError::NotFound(format!("образ {id}")))?;
    let aliases = state.images.list_aliases(image.task_id).await?;
    let names = aliases_of(&aliases, image.id);
    Ok(Json(image_response(image, names)))
}

/// `DELETE /images/{id}` — удаление образа (отказ `409`, если на него ссылается
/// активный запуск).
pub async fn delete_image(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.delete_image.execute(ImageId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /images/{id}/cancel` — отмена сборки образа (отказ `409`, если образ
/// не в процессе сборки).
pub async fn cancel_image_build(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.cancel_image_build.execute(ImageId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /nodes/register` — регистрация узла слоя исполнения.
pub async fn register_node(
    State(state): State<AppState>,
    Json(req): Json<RegisterNodeRequest>,
) -> Result<(StatusCode, Json<NodeResponse>), ApiError> {
    let node = state.register_node.execute(&req.name, &req.labels).await?;
    Ok((
        StatusCode::CREATED,
        Json(NodeResponse {
            id: node.id.value(),
            name: node.name,
            labels: node.labels,
        }),
    ))
}

/// `POST /nodes/{id}/heartbeat` — отметка активности узла.
pub async fn node_heartbeat(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.heartbeat.execute(NodeId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /nodes/{id}/jobs/claim` — выдача узлу задания (со сборочными входами).
pub async fn claim_job(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<ClaimJobRequest>,
) -> Result<Json<ClaimJobResponse>, ApiError> {
    let node = NodeId::new(id);
    let Some(job) = state.claim_job.execute(node, &req.labels).await? else {
        return Ok(Json(ClaimJobResponse { job: None }));
    };
    let dto = claimed_job_dto(&state, job).await?;
    Ok(Json(ClaimJobResponse { job: Some(dto) }))
}

/// Дополняет задание контекстом исполнения: для build — сборочными входами образа,
/// для run — образом/командой/окружением/монтированиями зафиксированного запуска.
async fn claimed_job_dto(state: &AppState, job: Job) -> Result<ClaimedJobDto, ApiError> {
    let (containerfile, build_args, image_ref) = match job.image_id {
        Some(image_id) => state.images.build_inputs(image_id).await?.ok_or_else(|| {
            AppError::NotFound(format!("сборочные входы образа {}", image_id.value()))
        })?,
        None => (String::new(), Default::default(), String::new()),
    };

    let mut dto = ClaimedJobDto {
        job_id: job.id.value(),
        job_type: job.job_type.as_str().to_string(),
        image_id: job.image_id.map(|i| i.value()),
        containerfile,
        build_args,
        image_ref,
        run_id: job.run_id.map(|r| r.value()),
        run_uuid: None,
        command: None,
        workdir: None,
        env: BTreeMap::new(),
        mounts: Vec::new(),
        run_token: None,
        context_files: Vec::new(),
    };

    // Build-задание (без run_id): прикладываем сборочный контекст — дерево коммита
    // задачи из живой WS-сессии CLI. Run-задание берёт готовый образ из реестра.
    if job.run_id.is_none() {
        if let Some(image_id) = job.image_id {
            dto.context_files = state.resolve_build_context.execute(image_id).await?;
        }
    }

    if let Some(run_id) = job.run_id {
        let exec = state.resolve_run_execution.execute(run_id).await?;
        dto.image_ref = exec.image_ref;
        dto.run_uuid = Some(exec.run_uuid);
        dto.command = exec.command;
        dto.workdir = exec.workdir;
        dto.env = exec.env;
        dto.mounts = exec.mounts;
        dto.run_token = Some(exec.run_token);
    }
    Ok(dto)
}

/// `POST /jobs/{id}/status` — отчёт узла о статусе задания.
pub async fn report_job_status(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<ReportJobStatusRequest>,
) -> Result<StatusCode, ApiError> {
    let status = parse_job_status(&req.status)?;
    state
        .report_job_status
        .execute(JobId::new(id), status, req.image_ref.as_deref(), &req.logs)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn parse_job_status(s: &str) -> Result<JobStatus, AppError> {
    match s {
        "running" => Ok(JobStatus::Running),
        "done" => Ok(JobStatus::Done),
        "failed" => Ok(JobStatus::Failed),
        other => Err(AppError::InvalidConfig(format!(
            "недопустимый статус задания: {other}"
        ))),
    }
}

// --- Запуски ---

fn param_dto_to_domain(dto: &ParamValueDto) -> ParamValue {
    match dto {
        ParamValueDto::Bool(b) => ParamValue::Bool(*b),
        ParamValueDto::Int(i) => ParamValue::Int(*i),
        ParamValueDto::Float(f) => ParamValue::Float(*f),
        ParamValueDto::String(s) => ParamValue::String(s.clone()),
    }
}

fn param_domain_to_dto(value: &ParamValue) -> ParamValueDto {
    match value {
        ParamValue::Bool(b) => ParamValueDto::Bool(*b),
        ParamValue::Int(i) => ParamValueDto::Int(*i),
        ParamValue::Float(f) => ParamValueDto::Float(*f),
        ParamValue::String(s) => ParamValueDto::String(s.clone()),
    }
}

fn time_to_epoch(t: Option<SystemTime>) -> Option<i64> {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
}

pub(crate) fn run_view(
    run: Run,
    outputs: Vec<RunArtifactRef>,
    inputs: Vec<RunArtifactRef>,
) -> RunView {
    RunView {
        id: run.id.value(),
        uuid: run.uuid,
        task_id: run.task_id.value(),
        task_run_number: run.task_run_number,
        image_id: run.image_id.map(|i| i.value()),
        profile: run.profile_name,
        commit: run.commit,
        status: run.status.as_str().to_string(),
        is_dirty: run.is_dirty,
        is_reproducible: run.is_reproducible,
        parameters: run
            .parameters
            .iter()
            .map(|(k, v)| (k.clone(), param_domain_to_dto(v)))
            .collect(),
        started_at: time_to_epoch(run.started_at),
        finished_at: time_to_epoch(run.finished_at),
        initiator: run.initiator.map(initiator_view),
        outputs,
        inputs,
    }
}

/// Преобразует доменного инициатора в DTO: `kind` + идентификатор.
fn initiator_view(initiator: Initiator) -> InitiatorView {
    match initiator {
        Initiator::User(u) => InitiatorView {
            kind: "user".to_string(),
            id: u.value(),
        },
        Initiator::Run(r) => InitiatorView {
            kind: "run".to_string(),
            id: r.value(),
        },
    }
}

async fn resolve_version_refs(
    state: &AppState,
    version_ids: Vec<qflow_domain::ids::VersionId>,
) -> Result<Vec<RunArtifactRef>, ApiError> {
    let mut refs = Vec::with_capacity(version_ids.len());
    for vid in &version_ids {
        if let Some((_, name, number)) = state.artifacts.find_version_ref(*vid).await? {
            refs.push(RunArtifactRef {
                version_id: vid.value(),
                artifact_name: name,
                number,
            });
        }
    }
    Ok(refs)
}

/// Собирает [`RunView`] с подгрузкой выходных и входных версий запуска.
pub(crate) async fn run_view_with_outputs(state: &AppState, run: Run) -> Result<RunView, ApiError> {
    let outputs =
        resolve_version_refs(state, state.list_run_outputs.execute(run.id).await?).await?;
    let inputs = resolve_version_refs(state, state.list_run_inputs.execute(run.id).await?).await?;
    Ok(run_view(run, outputs, inputs))
}

/// `POST /runs/{id}/inputs` — регистрация входного артефакта запуска (run-scoped).
pub async fn register_run_input(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<i64>,
    Json(req): Json<RegisterInputRequest>,
) -> Result<StatusCode, ApiError> {
    guard_run_in_scope(&claims, id)?;
    state
        .register_run_input
        .execute(RunId::new(id), ArtifactId::new(req.artifact_id), req.number)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /tasks/{id}/runs` — создание запуска задачи по профилю.
///
/// Run-scoped токен ⇒ вложенный запуск (инициатор = запуск токена) с проверкой
/// принадлежности задачи проекту токена; пользовательский ⇒ обычный запуск.
pub async fn create_run(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<i64>,
    Json(req): Json<CreateRunRequest>,
) -> Result<(StatusCode, Json<RunView>), ApiError> {
    let task_id = TaskId::new(id);
    let parameters: BTreeMap<String, ParamValue> = req
        .parameters
        .iter()
        .map(|(k, v)| (k.clone(), param_dto_to_domain(v)))
        .collect();
    let run = if let Some((parent_run, project_id)) = claims.run_scope() {
        let task = state.get_task.execute(task_id).await?;
        if task.project_id != project_id {
            return Err(AppError::NotFound(format!("задача {}", task_id.value())).into());
        }
        state
            .initiate_nested_run
            .execute(parent_run, task_id, &req.profile, parameters)
            .await?
    } else {
        // Пользовательский токен ⇒ инициатор = текущий пользователь.
        let initiator = claims.user_id().map(Initiator::User);
        state
            .create_run
            .execute_with_initiator(task_id, &req.profile, parameters, initiator)
            .await?
    };
    // Свежесозданный запуск ещё без выходов.
    Ok((
        StatusCode::CREATED,
        Json(run_view(run, Vec::new(), Vec::new())),
    ))
}

/// `GET /tasks/{id}/runs` — запуски задачи.
pub async fn list_runs(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<RunView>>, ApiError> {
    let runs = state.list_runs.execute(TaskId::new(id)).await?;
    let mut views = Vec::with_capacity(runs.len());
    for run in runs {
        views.push(run_view_with_outputs(&state, run).await?);
    }
    Ok(Json(views))
}

/// `GET /runs/{id}` — запуск по идентификатору.
pub async fn get_run(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<RunView>, ApiError> {
    let run = state.get_run.execute(RunId::new(id)).await?;
    Ok(Json(run_view_with_outputs(&state, run).await?))
}

/// `GET /sdk/context` — контекст текущего запуска для кода задачи (run-scoped).
pub async fn sdk_context(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<SdkContextResponse>, ApiError> {
    let (run_id, _project) = claims.run_scope().ok_or(AppError::Unauthorized)?;
    let ctx = state.get_run_context.execute(run_id).await?;
    Ok(Json(SdkContextResponse {
        run_id: ctx.run_id.value(),
        task_id: ctx.task_id.value(),
        project_id: ctx.project_id.value(),
        profile: ctx.profile,
        parameters: ctx
            .parameters
            .iter()
            .map(|(k, v)| (k.clone(), param_domain_to_dto(v)))
            .collect(),
    }))
}

/// `GET /runs/{id}/logs` — журнал исполнения запуска.
pub async fn run_logs(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<RunLogsResponse>, ApiError> {
    let lines = state.get_run_logs.execute(RunId::new(id)).await?;
    Ok(Json(RunLogsResponse { lines }))
}

/// Run-scoped токен ограничен своим запуском: обращение к чужому запуску → 404.
/// Пользовательский токен ограничений не имеет.
fn guard_run_in_scope(claims: &Claims, run_id: i64) -> Result<(), ApiError> {
    if let Some((run, _project)) = claims.run_scope() {
        if run.value() != run_id {
            return Err(AppError::NotFound(format!("запуск {run_id}")).into());
        }
    }
    Ok(())
}

/// `GET /runs/{id}/file/{path}` — выдача файла каталога вывода запуска. Файлы туда
/// пишет сам контейнер через смонтированный `QFLOW_RUN_DIR`; здесь — только чтение.
/// Доступно пользователю и коду задачи (run-scoped — лишь свой запуск).
pub async fn serve_run_file(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((id, path)): Path<(i64, String)>,
) -> Result<impl IntoResponse, ApiError> {
    guard_run_in_scope(&claims, id)?;
    // Каталог вывода именуется глобальным uuid запуска — резолвим его по id.
    let run = state.get_run.execute(RunId::new(id)).await?;
    let bytes = state
        .read_run_file
        .execute(&run.uuid, &path)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("файл запуска {path}")))?;
    Ok(([(header::CONTENT_TYPE, file_mime(&path))], bytes))
}

/// `GET /runs/{id}/files` — относительные пути файлов вывода запуска.
pub async fn run_files(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<String>>, ApiError> {
    guard_run_in_scope(&claims, id)?;
    let run = state.get_run.execute(RunId::new(id)).await?;
    let files = state.list_run_files.execute(&run.uuid).await?;
    Ok(Json(files))
}

/// `DELETE /runs/{id}` — удаление запуска.
pub async fn delete_run(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.delete_run.execute(RunId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /runs/{id}/stop` — отмена запуска.
pub async fn stop_run(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.stop_run.execute(RunId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /runs/{id}/restart` — перезапуск терминального запуска: новый запуск той же
/// задачи с теми же профилем и параметрами. 201 + представление нового запуска.
pub async fn restart_run(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<i64>,
) -> Result<(StatusCode, Json<RunView>), ApiError> {
    // Маршрут в группе require_user_auth ⇒ инициатор = текущий пользователь.
    let initiator = claims.user_id().map(Initiator::User);
    let run = state.restart_run.execute(RunId::new(id), initiator).await?;
    // Свежесозданный запуск ещё без выходов.
    Ok((
        StatusCode::CREATED,
        Json(run_view(run, Vec::new(), Vec::new())),
    ))
}

/// `POST /runs/{id}/pause` — приостановка запуска.
pub async fn pause_run(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.pause_run.execute(RunId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /runs/{id}/resume` — возобновление запуска.
pub async fn resume_run(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    state.resume_run.execute(RunId::new(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}
