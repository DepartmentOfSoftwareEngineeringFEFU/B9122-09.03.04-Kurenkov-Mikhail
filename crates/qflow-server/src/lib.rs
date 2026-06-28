//! Управляющий слой платформы (control plane). Точка входа — [`serve`].
//! Здесь — единственное место композиции (DI): конкретные адаптеры из
//! `qflow-infrastructure` связываются с use-case'ами прикладного слоя.

pub mod app;
pub mod error;
pub mod handlers;
pub mod middleware;
pub mod state;
pub mod ws;
pub mod ws_bus;
pub mod ws_events;

pub use app::router;
pub use state::AppState;

use qflow_infrastructure::{
    db, Argon2PasswordHasher, BroadcastPublisher, BusRegistry, CliRepoGateway, FsBlobStore,
    JwtTokenService, SessionRegistry, Sha256Hasher, SqliteArtifactRepository,
    SqliteImageRepository, SqliteJobQueue, SqliteNodeRegistry, SqliteProjectRepository,
    SqliteRepoRepository, SqliteRunRepository, SqliteTaskRepository, SqliteTokenDenylist,
    SqliteUserRepository, SystemClock,
};
use std::sync::Arc;
use std::time::Duration;

/// Конфигурация управляющего слоя.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub database_url: String,
    pub blob_dir: String,
    /// Корень каталогов вывода запусков: `{run_files_dir}/{run_uuid}` монтируется в
    /// контейнер и раздаётся `GET /runs/{id}/file/{path}`.
    pub run_files_dir: String,
    pub registry: String,
    pub listen: String,
    pub jwt_secret: String,
    pub token_ttl_secs: u64,
    /// Порог протухания узла (сек): задания протухших узлов возвращаются в очередь.
    pub node_ttl_secs: u64,
    /// Период работы планировщика (сек): как часто возвращать протухшие задания.
    pub scheduler_interval_secs: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            database_url: String::new(),
            blob_dir: String::new(),
            run_files_dir: String::new(),
            registry: String::new(),
            listen: String::new(),
            jwt_secret: String::new(),
            token_ttl_secs: 0,
            node_ttl_secs: 30,
            scheduler_interval_secs: 10,
        }
    }
}

/// Запуск управляющего слоя: подключение к БД, сборка адаптеров и HTTP-сервер.
pub async fn serve(config: ServerConfig) -> anyhow::Result<()> {
    let pool = db::connect(&config.database_url).await?;

    // Единственная точка связывания конкретных адаптеров с use-case'ами.
    let users = Arc::new(SqliteUserRepository::new(pool.clone()));
    let denylist = Arc::new(SqliteTokenDenylist::new(pool.clone()));
    let projects = Arc::new(SqliteProjectRepository::new(pool.clone()));
    let repos = Arc::new(SqliteRepoRepository::new(pool.clone()));
    let tasks = Arc::new(SqliteTaskRepository::new(pool.clone()));
    let artifacts = Arc::new(SqliteArtifactRepository::new(pool.clone()));
    let blobs = Arc::new(FsBlobStore::new(&config.blob_dir, Arc::new(Sha256Hasher)));
    let images = Arc::new(SqliteImageRepository::new(pool.clone()));
    let runs = Arc::new(SqliteRunRepository::new(pool.clone()));
    let jobs = Arc::new(SqliteJobQueue::new(pool.clone()));
    let nodes = Arc::new(SqliteNodeRegistry::new(pool.clone()));
    let registry = Arc::new(SessionRegistry::default());
    let events = Arc::new(BroadcastPublisher::new());
    let bus = Arc::new(BusRegistry::default());
    let gateway = Arc::new(CliRepoGateway::new(registry.clone()));
    let hasher = Arc::new(Argon2PasswordHasher);
    let content_hasher = Arc::new(Sha256Hasher);
    let clock = Arc::new(SystemClock);
    let tokens = Arc::new(JwtTokenService::new(
        config.jwt_secret.as_bytes(),
        Duration::from_secs(config.token_ttl_secs),
        Arc::new(SystemClock),
    ));
    let state = AppState::new(
        users,
        hasher,
        tokens,
        denylist,
        projects,
        repos,
        tasks,
        gateway,
        artifacts,
        blobs,
        images,
        runs,
        jobs,
        nodes,
        content_hasher,
        clock,
        registry,
        events,
        bus,
        config.registry.clone(),
        config.run_files_dir.clone(),
    );

    // Фоновый планировщик: периодически возвращает в очередь задания протухших
    // узлов. Выдача заданий идёт по запросу узла (`ClaimJob`), не здесь.
    let requeue = state.requeue_stale.clone();
    let node_ttl = Duration::from_secs(config.node_ttl_secs);
    let interval = Duration::from_secs(config.scheduler_interval_secs.max(1));
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        loop {
            ticker.tick().await;
            if let Err(e) = requeue.execute(node_ttl).await {
                eprintln!("планировщик: возврат протухших заданий: {e}");
            }
        }
    });

    let listener = tokio::net::TcpListener::bind(&config.listen).await?;
    axum::serve(listener, router(state)).await?;
    Ok(())
}
