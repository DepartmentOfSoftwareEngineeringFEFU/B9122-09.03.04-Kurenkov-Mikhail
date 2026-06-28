//! Сборка HTTP-маршрутов.

use crate::middleware::{require_any_auth, require_user_auth};
use crate::state::AppState;
use crate::{handlers, ws, ws_bus, ws_events};
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, head, post};
use axum::Router;
use tower_http::cors::CorsLayer;

/// Строит маршрутизатор приложения.
///
/// Три группы: публичные (`/auth/register`, `/auth/login`); пользовательские
/// (только пользовательский токен); SDK-доступные (пользовательский ИЛИ
/// run-scoped токен — операции, разрешённые коду задачи). Деление по группам —
/// это граница прав недоверенного кода (см. [`crate::middleware`]).
pub fn router(state: AppState) -> Router {
    // Маршруты только для пользовательского токена.
    let user_protected = Router::new()
        .route("/auth/logout", post(handlers::logout))
        .route("/projects", post(handlers::create_project))
        .route(
            "/projects/:id",
            get(handlers::get_project).delete(handlers::delete_project),
        )
        .route(
            "/repos",
            post(handlers::create_repo).get(handlers::list_repos),
        )
        .route("/repos/:id/session", get(ws::repo_session))
        .route("/repos/:id/tree", get(handlers::repo_tree))
        .route("/projects/:id/tasks", post(handlers::create_task))
        .route("/tasks/:id", delete(handlers::delete_task))
        .route(
            "/tasks/:id/images",
            get(handlers::list_task_images).post(handlers::ensure_image),
        )
        .route(
            "/images/:id",
            get(handlers::get_image).delete(handlers::delete_image),
        )
        .route("/images/:id/logs", get(handlers::image_logs))
        .route("/images/:id/cancel", post(handlers::cancel_image_build))
        .route(
            "/images/:id/aliases",
            get(handlers::list_image_aliases).post(handlers::set_image_alias),
        )
        .route(
            "/images/:id/aliases/:name",
            delete(handlers::delete_image_alias),
        )
        .route("/runs/:id/stop", post(handlers::stop_run))
        .route("/runs/:id/restart", post(handlers::restart_run))
        .route("/runs/:id/pause", post(handlers::pause_run))
        .route("/runs/:id/resume", post(handlers::resume_run))
        .route("/nodes/register", post(handlers::register_node))
        .route("/nodes/:id/heartbeat", post(handlers::node_heartbeat))
        .route("/nodes/:id/jobs/claim", post(handlers::claim_job))
        .route("/jobs/:id/status", post(handlers::report_job_status))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_user_auth,
        ));

    // Маршруты, доступные коду задачи (run-scoped) наравне с пользователем.
    let sdk_capable = Router::new()
        .route("/sdk/context", get(handlers::sdk_context))
        // Оркестраторы (retrain_pipeline, depgraph) перечисляют задачи своего
        // проекта и читают соседнюю задачу run-scoped токеном (handler ограничивает
        // его своим проектом). Регистрация/удаление задач остаётся за пользователем.
        .route("/projects/:id/tasks", get(handlers::list_tasks))
        .route("/tasks/:id", get(handlers::get_task))
        // Задача может скачивать артефакты из других проектов — для разрешения
        // имени проекта нужен GET /projects (run-scoped токен достаточен).
        .route("/projects", get(handlers::list_projects))
        // Код задачи (run-scoped) обеспечивает свой артефакт сам — сохранение
        // выходов работает по умолчанию; handler ограничивает run-scoped токен
        // его собственным проектом.
        .route(
            "/projects/:id/artifacts",
            post(handlers::create_artifact).get(handlers::list_artifacts),
        )
        .route(
            "/artifacts/:id",
            get(handlers::get_artifact).delete(handlers::delete_artifact),
        )
        .route("/blobs/:hash", head(handlers::head_blob))
        .route(
            "/blobs",
            post(handlers::post_blob).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/artifacts/:id/versions",
            post(handlers::register_version).get(handlers::list_versions),
        )
        .route(
            "/artifacts/:id/versions/:n",
            get(handlers::get_version).delete(handlers::delete_version),
        )
        .route(
            "/artifacts/:id/aliases",
            post(handlers::set_alias).get(handlers::list_aliases),
        )
        .route(
            "/artifacts/:id/aliases/:name",
            get(handlers::resolve_alias).delete(handlers::delete_alias),
        )
        .route(
            "/tasks/:id/runs",
            post(handlers::create_run).get(handlers::list_runs),
        )
        .route(
            "/runs/:id",
            get(handlers::get_run).delete(handlers::delete_run),
        )
        .route("/runs/:id/logs", get(handlers::run_logs))
        .route("/runs/:id/files", get(handlers::run_files))
        .route("/runs/:id/inputs", post(handlers::register_run_input))
        // Файлы каталога вывода запуска: код задачи пишет их через смонтированный
        // `QFLOW_RUN_DIR`, сервер раздаёт только на чтение. Путь — wildcard
        // (`signals.ndjson`, вложенные каталоги). run-scoped токен — лишь свой запуск.
        .route("/runs/:id/file/*path", get(handlers::serve_run_file))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_any_auth,
        ));

    Router::new()
        .route("/auth/register", post(handlers::register))
        .route("/auth/login", post(handlers::login))
        // WS-эндпоинт: аутентификация через query-токен внутри хендлера
        // (браузерный WS не шлёт `Authorization`), поэтому вне групп middleware.
        .route("/events", get(ws_events::events_ws))
        // WS-эндпоинт межзадачной шины: та же причина вне групп
        // middleware — аутентификация через `?token=` внутри хендлера.
        .route("/bus", get(ws_bus::bus_ws))
        // Выдача файлов версий артефактов — в т.ч. модуля окна задачи, который
        // браузер грузит динамическим import() без заголовка Authorization
        // (§3.7.5). Аутентификация — внутри хендлера (заголовок ИЛИ ?token=),
        // поэтому маршрут вне групп middleware.
        .route(
            "/artifacts/:id/versions/:n/files/*path",
            get(handlers::serve_version_file),
        )
        // Та же выдача, но адресация по именам проекта/артефакта и номеру-или-тегу
        // версии — чтобы автор `qflow.yaml` не знал числовые id (§3.7.5).
        .route(
            "/project/:project/artifact/*rest",
            get(handlers::serve_artifact_file_by_name),
        )
        .merge(user_protected)
        .merge(sdk_capable)
        // Фронтенд фетчит cross-origin (host на отдельном порту/origin).
        // Прототип — пермиссивный CORS; ужесточение — точка масштабирования.
        .layer(CorsLayer::permissive())
        .with_state(state)
}
