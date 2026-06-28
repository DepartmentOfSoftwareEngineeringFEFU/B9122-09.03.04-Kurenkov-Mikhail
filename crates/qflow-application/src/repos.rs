//! Use-case'ы репозиториев: регистрация, список, получение, sync, disconnect.
//!
//! Зависят только от порта `RepoRepository` (`Arc<dyn _>`) и доменного слоя.

use crate::error::AppError;
use crate::events::{AppEvent, EventPublisher};
use crate::ports::{RepoGateway, RepoRepository};
use qflow_domain::ids::{RepoId, UserId};
use qflow_domain::repository::{validate_repo_name, RepoStatus, Repository};
use std::sync::Arc;

/// Регистрация репозитория: валидация имени, сохранение (владелец из Claims).
pub struct RegisterRepo {
    repos: Arc<dyn RepoRepository>,
    events: Arc<dyn EventPublisher>,
}

impl RegisterRepo {
    pub fn new(repos: Arc<dyn RepoRepository>, events: Arc<dyn EventPublisher>) -> Self {
        Self { repos, events }
    }

    pub async fn execute(
        &self,
        owner: UserId,
        name: &str,
        root_path: &str,
        current_commit: &str,
    ) -> Result<Repository, AppError> {
        validate_repo_name(name)?;
        let repo = self
            .repos
            .create(owner, name, root_path, current_commit)
            .await?;
        self.events.publish(AppEvent::RepoConnected(repo.clone()));
        Ok(repo)
    }
}

/// Список репозиториев владельца.
pub struct ListRepos {
    repos: Arc<dyn RepoRepository>,
}

impl ListRepos {
    pub fn new(repos: Arc<dyn RepoRepository>) -> Self {
        Self { repos }
    }

    pub async fn execute(&self, owner: UserId) -> Result<Vec<Repository>, AppError> {
        self.repos.list(owner).await
    }
}

/// Получение репозитория по идентификатору (отсутствует → [`AppError::NotFound`]).
pub struct GetRepo {
    repos: Arc<dyn RepoRepository>,
}

impl GetRepo {
    pub fn new(repos: Arc<dyn RepoRepository>) -> Self {
        Self { repos }
    }

    pub async fn execute(&self, id: RepoId) -> Result<Repository, AppError> {
        self.repos
            .find(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("репозиторий {}", id.value())))
    }
}

/// Синхронизация коммита и пометка сессии активной.
pub struct SyncRepo {
    repos: Arc<dyn RepoRepository>,
}

impl SyncRepo {
    pub fn new(repos: Arc<dyn RepoRepository>) -> Self {
        Self { repos }
    }

    pub async fn execute(&self, id: RepoId, commit: &str) -> Result<(), AppError> {
        self.repos.update_commit(id, commit).await?;
        self.repos.set_status(id, RepoStatus::Connected).await
    }
}

/// Список путей рабочего дерева репозитория — для файлового дерева в UI (#10).
pub struct GetRepoTree {
    repos: Arc<dyn RepoRepository>,
    gateway: Arc<dyn RepoGateway>,
}

impl GetRepoTree {
    pub fn new(repos: Arc<dyn RepoRepository>, gateway: Arc<dyn RepoGateway>) -> Self {
        Self { repos, gateway }
    }

    pub async fn execute(&self, id: RepoId) -> Result<Vec<String>, AppError> {
        self.repos
            .find(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("репозиторий {}", id.value())))?;
        let files = self.gateway.tree_in_workdir(id).await?;
        Ok(files.into_iter().map(|(path, _)| path).collect())
    }
}

/// Пометка сессии репозитория завершённой.
pub struct DisconnectRepo {
    repos: Arc<dyn RepoRepository>,
    events: Arc<dyn EventPublisher>,
}

impl DisconnectRepo {
    pub fn new(repos: Arc<dyn RepoRepository>, events: Arc<dyn EventPublisher>) -> Self {
        Self { repos, events }
    }

    pub async fn execute(&self, id: RepoId) -> Result<(), AppError> {
        self.repos.set_status(id, RepoStatus::Disconnected).await?;
        self.events.publish(AppEvent::RepoDisconnected(id));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::InMemoryEventPublisher;
    use async_trait::async_trait;
    use std::sync::Mutex;

    #[derive(Default)]
    struct InMemoryRepos {
        rows: Mutex<Vec<Repository>>,
    }

    #[async_trait]
    impl RepoRepository for InMemoryRepos {
        async fn create(
            &self,
            owner: UserId,
            name: &str,
            root_path: &str,
            current_commit: &str,
        ) -> Result<Repository, AppError> {
            let mut rows = self.rows.lock().unwrap();
            if rows
                .iter()
                .any(|r| r.owner == owner && (r.name == name || r.root_path == root_path))
            {
                return Err(AppError::Conflict(format!("репозиторий '{name}' занят")));
            }
            let repo = Repository {
                id: RepoId::new(rows.len() as i64 + 1),
                owner,
                name: name.to_string(),
                root_path: root_path.to_string(),
                current_commit: current_commit.to_string(),
                status: RepoStatus::Disconnected,
            };
            rows.push(repo.clone());
            Ok(repo)
        }

        async fn list(&self, owner: UserId) -> Result<Vec<Repository>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.owner == owner)
                .cloned()
                .collect())
        }

        async fn find(&self, id: RepoId) -> Result<Option<Repository>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.id == id)
                .cloned())
        }

        async fn update_commit(&self, id: RepoId, commit: &str) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            let row = rows
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or_else(|| AppError::NotFound("репозиторий".into()))?;
            row.current_commit = commit.to_string();
            Ok(())
        }

        async fn set_status(&self, id: RepoId, status: RepoStatus) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            let row = rows
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or_else(|| AppError::NotFound("репозиторий".into()))?;
            row.status = status;
            Ok(())
        }
    }

    /// Гейтвей с фиксированным рабочим деревом — для тестов use-case'ов.
    struct FakeGateway {
        tree: Vec<(String, Vec<u8>)>,
    }

    #[async_trait]
    impl RepoGateway for FakeGateway {
        async fn file_in_workdir(
            &self,
            _repo: RepoId,
            _path: &str,
        ) -> Result<Option<String>, AppError> {
            Ok(None)
        }

        async fn has_uncommitted_changes(&self, _repo: RepoId) -> Result<bool, AppError> {
            Ok(false)
        }

        async fn list_commits(&self, _repo: RepoId) -> Result<Vec<String>, AppError> {
            Ok(vec![])
        }

        async fn tree_in_workdir(&self, _repo: RepoId) -> Result<Vec<(String, Vec<u8>)>, AppError> {
            Ok(self.tree.clone())
        }
    }

    fn repo() -> Arc<InMemoryRepos> {
        Arc::new(InMemoryRepos::default())
    }

    fn events() -> Arc<InMemoryEventPublisher> {
        Arc::new(InMemoryEventPublisher::default())
    }

    #[test]
    fn registers_repo() {
        let repos = repo();
        let events = events();
        let created = pollster::block_on(RegisterRepo::new(repos, events.clone()).execute(
            UserId::new(1),
            "alpha",
            "/p",
            "c0",
        ))
        .unwrap();
        assert_eq!(created.name, "alpha");
        assert_eq!(created.status, RepoStatus::Disconnected);
        let published = events.events.lock().unwrap();
        assert_eq!(published.len(), 1);
        match &published[0] {
            AppEvent::RepoConnected(r) => assert_eq!(r.id, created.id),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn rejects_duplicate_name_or_path() {
        let repos = repo();
        let reg = RegisterRepo::new(repos, events());
        pollster::block_on(reg.execute(UserId::new(1), "alpha", "/p", "c0")).unwrap();
        let dup_name =
            pollster::block_on(reg.execute(UserId::new(1), "alpha", "/q", "c0")).unwrap_err();
        let dup_path =
            pollster::block_on(reg.execute(UserId::new(1), "beta", "/p", "c0")).unwrap_err();
        assert!(matches!(dup_name, AppError::Conflict(_)));
        assert!(matches!(dup_path, AppError::Conflict(_)));
    }

    #[test]
    fn rejects_invalid_name() {
        let repos = repo();
        let err = pollster::block_on(RegisterRepo::new(repos, events()).execute(
            UserId::new(1),
            "  ",
            "/p",
            "c0",
        ))
        .unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
    }

    #[test]
    fn lists_only_owners_repos() {
        let repos = repo();
        let reg = RegisterRepo::new(repos.clone(), events());
        pollster::block_on(reg.execute(UserId::new(1), "a", "/a", "c")).unwrap();
        pollster::block_on(reg.execute(UserId::new(2), "b", "/b", "c")).unwrap();
        let mine = pollster::block_on(ListRepos::new(repos).execute(UserId::new(1))).unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].name, "a");
    }

    #[test]
    fn get_missing_is_not_found() {
        let repos = repo();
        let err = pollster::block_on(GetRepo::new(repos).execute(RepoId::new(9))).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn sync_updates_commit_and_status() {
        let repos = repo();
        let reg = RegisterRepo::new(repos.clone(), events());
        let created = pollster::block_on(reg.execute(UserId::new(1), "a", "/a", "c0")).unwrap();
        pollster::block_on(SyncRepo::new(repos.clone()).execute(created.id, "c1")).unwrap();
        let got = pollster::block_on(GetRepo::new(repos).execute(created.id)).unwrap();
        assert_eq!(got.current_commit, "c1");
        assert_eq!(got.status, RepoStatus::Connected);
    }

    #[test]
    fn repo_tree_returns_paths() {
        let repos = repo();
        let reg = RegisterRepo::new(repos.clone(), events());
        let created = pollster::block_on(reg.execute(UserId::new(1), "a", "/a", "c0")).unwrap();
        let gateway = Arc::new(FakeGateway {
            tree: vec![
                ("Containerfile".into(), b"FROM busybox".to_vec()),
                ("src/main.rs".into(), b"fn main() {}".to_vec()),
            ],
        });
        let paths =
            pollster::block_on(GetRepoTree::new(repos, gateway).execute(created.id)).unwrap();
        assert_eq!(
            paths,
            vec!["Containerfile".to_string(), "src/main.rs".to_string()]
        );
    }

    #[test]
    fn repo_tree_missing_repo_is_not_found() {
        let repos = repo();
        let gateway = Arc::new(FakeGateway { tree: vec![] });
        let err = pollster::block_on(GetRepoTree::new(repos, gateway).execute(RepoId::new(9)))
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn disconnect_sets_status() {
        let repos = repo();
        let reg = RegisterRepo::new(repos.clone(), events());
        let created = pollster::block_on(reg.execute(UserId::new(1), "a", "/a", "c0")).unwrap();
        pollster::block_on(SyncRepo::new(repos.clone()).execute(created.id, "c0")).unwrap();
        let disconnect_events = events();
        pollster::block_on(
            DisconnectRepo::new(repos.clone(), disconnect_events.clone()).execute(created.id),
        )
        .unwrap();
        let got = pollster::block_on(GetRepo::new(repos).execute(created.id)).unwrap();
        assert_eq!(got.status, RepoStatus::Disconnected);
        let published = disconnect_events.events.lock().unwrap();
        assert_eq!(published.len(), 1);
        match &published[0] {
            AppEvent::RepoDisconnected(id) => assert_eq!(*id, created.id),
            other => panic!("unexpected event: {other:?}"),
        }
    }
}
