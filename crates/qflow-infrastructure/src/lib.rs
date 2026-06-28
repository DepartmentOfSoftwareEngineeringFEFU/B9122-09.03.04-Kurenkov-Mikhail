//! Инфраструктурный слой: реализации портов прикладного слоя («грязь»/IO).
//! Зависит от `qflow-application` и `qflow-domain`.

pub mod artifact_repo;
pub mod blob_store;
pub mod bus;
pub mod cli_repo_gateway;
pub mod db;
pub mod denylist;
pub mod events;
pub mod hasher;
pub mod image_repo;
pub mod job_queue;
pub mod node_registry;
pub mod oci_registry;
pub mod password;
pub mod podman_runtime;
pub mod project_repo;
pub mod repo_repo;
pub mod run_files;
pub mod run_repo;
pub mod session;
pub mod task_repo;
pub mod token;
pub mod user_repo;

pub use artifact_repo::SqliteArtifactRepository;
pub use blob_store::FsBlobStore;
pub use bus::{BusMessage, BusRegistry};
pub use cli_repo_gateway::CliRepoGateway;
pub use denylist::SqliteTokenDenylist;
pub use events::BroadcastPublisher;
pub use hasher::Sha256Hasher;
pub use image_repo::SqliteImageRepository;
pub use job_queue::SqliteJobQueue;
pub use node_registry::SqliteNodeRegistry;
pub use oci_registry::OciRegistry;
pub use password::Argon2PasswordHasher;
pub use podman_runtime::PodmanRuntime;
pub use project_repo::SqliteProjectRepository;
pub use repo_repo::SqliteRepoRepository;
pub use run_files::FsRunFileStore;
pub use run_repo::SqliteRunRepository;
pub use session::SessionRegistry;
pub use task_repo::SqliteTaskRepository;
pub use token::JwtTokenService;
pub use user_repo::SqliteUserRepository;

use qflow_application::ports::Clock;
use std::time::SystemTime;

/// Системные часы — простейший адаптер порта [`Clock`].
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_clock_does_not_go_backwards() {
        let clock = SystemClock;
        let a = clock.now();
        let b = clock.now();
        assert!(b >= a);
    }
}
