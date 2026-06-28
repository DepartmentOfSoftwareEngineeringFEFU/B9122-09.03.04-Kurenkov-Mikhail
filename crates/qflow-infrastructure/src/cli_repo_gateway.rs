//! Адаптер [`RepoGateway`] поверх активной WS-сессии CLI ([`SessionRegistry`]).

use crate::session::SessionRegistry;
use async_trait::async_trait;
use qflow_api_types::{GatewayOp, GatewayResult};
use qflow_application::error::AppError;
use qflow_application::ports::RepoGateway;
use qflow_domain::ids::RepoId;
use std::sync::Arc;

/// Гейтвей содержимого репозитория через сессию CLI.
pub struct CliRepoGateway {
    registry: Arc<SessionRegistry>,
}

impl CliRepoGateway {
    pub fn new(registry: Arc<SessionRegistry>) -> Self {
        Self { registry }
    }

    fn session(&self, repo: RepoId) -> Result<Arc<crate::session::SessionHandle>, AppError> {
        self.registry.get(repo.value()).ok_or_else(|| {
            AppError::Port(format!("нет активной сессии репозитория {}", repo.value()))
        })
    }
}

#[async_trait]
impl RepoGateway for CliRepoGateway {
    async fn file_in_workdir(&self, repo: RepoId, path: &str) -> Result<Option<String>, AppError> {
        let session = self.session(repo)?;
        if !session.path_allowed(path) {
            return Err(AppError::Port(format!("путь '{path}' вне разрешённых")));
        }
        match session
            .request(GatewayOp::FileInWorkdir {
                path: path.to_string(),
            })
            .await?
        {
            GatewayResult::File { content } => Ok(content),
            GatewayResult::Error { message } => Err(AppError::Port(message)),
            _ => Err(AppError::Port("неожиданный ответ сессии".into())),
        }
    }

    async fn has_uncommitted_changes(&self, repo: RepoId) -> Result<bool, AppError> {
        match self
            .session(repo)?
            .request(GatewayOp::HasUncommittedChanges)
            .await?
        {
            GatewayResult::Dirty { dirty } => Ok(dirty),
            GatewayResult::Error { message } => Err(AppError::Port(message)),
            _ => Err(AppError::Port("неожиданный ответ сессии".into())),
        }
    }

    async fn list_commits(&self, repo: RepoId) -> Result<Vec<String>, AppError> {
        match self.session(repo)?.request(GatewayOp::ListCommits).await? {
            GatewayResult::Commits { commits } => Ok(commits),
            GatewayResult::Error { message } => Err(AppError::Port(message)),
            _ => Err(AppError::Port("неожиданный ответ сессии".into())),
        }
    }

    async fn tree_in_workdir(&self, repo: RepoId) -> Result<Vec<(String, Vec<u8>)>, AppError> {
        let session = self.session(repo)?;
        match session.request(GatewayOp::TreeInWorkdir).await? {
            // Дерево фильтруется по allowed_paths сессии — единая точка контроля.
            GatewayResult::Tree { files } => Ok(files
                .into_iter()
                .filter(|(path, _)| session.path_allowed(path))
                .collect()),
            GatewayResult::Error { message } => Err(AppError::Port(message)),
            _ => Err(AppError::Port("неожиданный ответ сессии".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qflow_api_types::SessionServerMsg;

    /// Поднимает «фейковый CLI»: читает запросы сервера и отвечает каноном.
    fn spawn_fake_cli(
        mut rx: tokio::sync::mpsc::UnboundedReceiver<SessionServerMsg>,
        handle: Arc<crate::session::SessionHandle>,
    ) {
        tokio::spawn(async move {
            while let Some(SessionServerMsg::Request { request_id, op }) = rx.recv().await {
                let result = match op {
                    GatewayOp::FileInWorkdir { path } => GatewayResult::File {
                        content: Some(format!("contents-of-{path}")),
                    },
                    GatewayOp::HasUncommittedChanges => GatewayResult::Dirty { dirty: false },
                    GatewayOp::ListCommits => GatewayResult::Commits {
                        commits: vec!["c1".into(), "c0".into()],
                    },
                    GatewayOp::TreeInWorkdir => GatewayResult::Tree {
                        files: vec![
                            ("Containerfile".into(), b"FROM busybox".to_vec()),
                            ("src/main.rs".into(), b"fn main() {}".to_vec()),
                            ("secret.txt".into(), b"top".to_vec()),
                        ],
                    },
                };
                handle.resolve(request_id, result);
            }
        });
    }

    #[tokio::test]
    async fn gateway_round_trips_via_session() {
        let registry = Arc::new(SessionRegistry::default());
        let (handle, rx) = registry.register(7);
        spawn_fake_cli(rx, handle.clone());

        let gw = CliRepoGateway::new(registry);
        let repo = RepoId::new(7);
        assert_eq!(
            gw.file_in_workdir(repo, "qflow.yaml").await.unwrap(),
            Some("contents-of-qflow.yaml".to_string())
        );
        assert!(!gw.has_uncommitted_changes(repo).await.unwrap());
        assert_eq!(
            gw.list_commits(repo).await.unwrap(),
            vec!["c1".to_string(), "c0".to_string()]
        );
        // Без allowed_paths дерево возвращается целиком.
        assert_eq!(gw.tree_in_workdir(repo).await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn missing_session_errors() {
        let gw = CliRepoGateway::new(Arc::new(SessionRegistry::default()));
        assert!(gw.has_uncommitted_changes(RepoId::new(1)).await.is_err());
    }

    #[tokio::test]
    async fn path_outside_allowed_is_rejected() {
        let registry = Arc::new(SessionRegistry::default());
        let (handle, rx) = registry.register(7);
        handle.set_paths(vec!["src".into()]);
        spawn_fake_cli(rx, handle.clone());

        let gw = CliRepoGateway::new(registry);
        assert!(gw
            .file_in_workdir(RepoId::new(7), "secret.txt")
            .await
            .is_err());
        // Путь внутри разрешённого префикса проходит.
        assert!(gw
            .file_in_workdir(RepoId::new(7), "src/main.rs")
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn tree_is_filtered_by_allowed_paths() {
        let registry = Arc::new(SessionRegistry::default());
        let (handle, rx) = registry.register(7);
        handle.set_paths(vec!["src".into()]);
        spawn_fake_cli(rx, handle.clone());

        let gw = CliRepoGateway::new(registry);
        let tree = gw.tree_in_workdir(RepoId::new(7)).await.unwrap();
        assert_eq!(
            tree,
            vec![("src/main.rs".to_string(), b"fn main() {}".to_vec())]
        );
    }
}
