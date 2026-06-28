//! Авторизация межзадачной шины `/bus`.
//!
//! Run-scoped токен привязан к проекту запуска (контекст из [`Claims`]).
//! Пользовательский токен не имеет проекта в claims — клиент обязан указать
//! его явно (`?project=`), и проект должен существовать.

use crate::auth::Claims;
use crate::error::AppError;
use crate::ports::ProjectRepository;
use qflow_domain::ids::ProjectId;
use std::sync::Arc;

/// Проверяет токен подключения к шине и возвращает проект, в рамках которого
/// клиент может публиковать/получать сообщения.
pub struct AuthorizeBus {
    projects: Arc<dyn ProjectRepository>,
}

impl AuthorizeBus {
    pub fn new(projects: Arc<dyn ProjectRepository>) -> Self {
        Self { projects }
    }

    /// run-scoped токен → проект из claims (`project_query` игнорируется).
    /// Пользовательский токен → `project_query` обязателен и должен указывать
    /// на существующий проект.
    pub async fn execute(
        &self,
        claims: &Claims,
        project_query: Option<i64>,
    ) -> Result<ProjectId, AppError> {
        if let Some((_run_id, project_id)) = claims.run_scope() {
            return Ok(project_id);
        }
        let project_id = ProjectId::new(project_query.ok_or(AppError::Unauthorized)?);
        self.projects
            .find(project_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("проект {}", project_id.value())))?;
        Ok(project_id)
    }
}

/// Топик шины: непустая строка из `[a-z0-9_/.-]`.
pub fn valid_topic(topic: &str) -> bool {
    !topic.is_empty()
        && topic.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '/' | '.' | '-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::TokenScope;
    use async_trait::async_trait;
    use qflow_domain::ids::{RunId, UserId};
    use qflow_domain::project::Project;
    use std::sync::Mutex;
    use std::time::SystemTime;

    #[derive(Default)]
    struct InMemoryProjects {
        rows: Mutex<Vec<Project>>,
    }

    #[async_trait]
    impl ProjectRepository for InMemoryProjects {
        async fn create(&self, name: &str) -> Result<Project, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let project = Project {
                id: ProjectId::new(rows.len() as i64 + 1),
                name: name.to_string(),
            };
            rows.push(project.clone());
            Ok(project)
        }

        async fn list(&self) -> Result<Vec<Project>, AppError> {
            Ok(self.rows.lock().unwrap().clone())
        }

        async fn find(&self, id: ProjectId) -> Result<Option<Project>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|p| p.id == id)
                .cloned())
        }

        async fn delete(&self, id: ProjectId) -> Result<bool, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let len = rows.len();
            rows.retain(|p| p.id != id);
            Ok(rows.len() != len)
        }
    }

    fn user_claims(user_id: i64) -> Claims {
        Claims {
            jti: "jti".to_string(),
            expires_at: SystemTime::now(),
            scope: TokenScope::User {
                user_id: UserId::new(user_id),
            },
        }
    }

    fn run_claims(run_id: i64, project_id: i64) -> Claims {
        Claims {
            jti: "jti".to_string(),
            expires_at: SystemTime::now(),
            scope: TokenScope::Run {
                run_id: RunId::new(run_id),
                project_id: ProjectId::new(project_id),
            },
        }
    }

    #[test]
    fn run_scoped_token_uses_project_from_claims_ignoring_query() {
        let projects = Arc::new(InMemoryProjects::default());
        let authorize = AuthorizeBus::new(projects);
        let claims = run_claims(1, 7);

        assert_eq!(
            pollster::block_on(authorize.execute(&claims, None)).unwrap(),
            ProjectId::new(7)
        );
        assert_eq!(
            pollster::block_on(authorize.execute(&claims, Some(99))).unwrap(),
            ProjectId::new(7)
        );
    }

    #[test]
    fn user_token_without_project_query_is_unauthorized() {
        let projects = Arc::new(InMemoryProjects::default());
        let authorize = AuthorizeBus::new(projects);

        let err = pollster::block_on(authorize.execute(&user_claims(1), None)).unwrap_err();
        assert!(matches!(err, AppError::Unauthorized));
    }

    #[test]
    fn user_token_with_existing_project_query_is_ok() {
        let projects = Arc::new(InMemoryProjects::default());
        let project = pollster::block_on(projects.create("demo")).unwrap();
        let authorize = AuthorizeBus::new(projects);

        let result =
            pollster::block_on(authorize.execute(&user_claims(1), Some(project.id.value())))
                .unwrap();
        assert_eq!(result, project.id);
    }

    #[test]
    fn user_token_with_missing_project_query_is_not_found() {
        let projects = Arc::new(InMemoryProjects::default());
        let authorize = AuthorizeBus::new(projects);

        let err = pollster::block_on(authorize.execute(&user_claims(1), Some(404))).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn valid_topic_accepts_lowercase_segments() {
        assert!(valid_topic("ohlcv/demo"));
        assert!(valid_topic("signals/sma_cross.v1"));
        assert!(valid_topic("a-b"));
    }

    #[test]
    fn valid_topic_rejects_empty_and_disallowed_chars() {
        assert!(!valid_topic(""));
        assert!(!valid_topic("Ohlcv/DEMO"));
        assert!(!valid_topic("topic with space"));
        assert!(!valid_topic("topic*"));
        assert!(!valid_topic("topic#"));
    }
}
