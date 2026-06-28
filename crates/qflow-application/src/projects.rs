//! Use-case'ы проектов: создание, список, получение, удаление.
//!
//! Зависят только от порта `ProjectRepository` (`Arc<dyn _>`) и доменного слоя.

use crate::error::AppError;
use crate::ports::ProjectRepository;
use qflow_domain::ids::ProjectId;
use qflow_domain::project::{validate_project_name, Project};
use std::sync::Arc;

/// Создание проекта: валидация имени, сохранение (имя глобально уникально).
pub struct CreateProject {
    projects: Arc<dyn ProjectRepository>,
}

impl CreateProject {
    pub fn new(projects: Arc<dyn ProjectRepository>) -> Self {
        Self { projects }
    }

    pub async fn execute(&self, name: &str) -> Result<Project, AppError> {
        validate_project_name(name)?;
        self.projects.create(name).await
    }
}

/// Список всех проектов.
pub struct ListProjects {
    projects: Arc<dyn ProjectRepository>,
}

impl ListProjects {
    pub fn new(projects: Arc<dyn ProjectRepository>) -> Self {
        Self { projects }
    }

    pub async fn execute(&self) -> Result<Vec<Project>, AppError> {
        self.projects.list().await
    }
}

/// Получение проекта по идентификатору (отсутствует → [`AppError::NotFound`]).
pub struct GetProject {
    projects: Arc<dyn ProjectRepository>,
}

impl GetProject {
    pub fn new(projects: Arc<dyn ProjectRepository>) -> Self {
        Self { projects }
    }

    pub async fn execute(&self, id: ProjectId) -> Result<Project, AppError> {
        self.projects
            .find(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("проект {}", id.value())))
    }
}

/// Удаление проекта (отсутствует → [`AppError::NotFound`]). Каскад по дочерним
/// сущностям обеспечивается ограничениями БД (FK `ON DELETE CASCADE`).
pub struct DeleteProject {
    projects: Arc<dyn ProjectRepository>,
}

impl DeleteProject {
    pub fn new(projects: Arc<dyn ProjectRepository>) -> Self {
        Self { projects }
    }

    pub async fn execute(&self, id: ProjectId) -> Result<(), AppError> {
        if self.projects.delete(id).await? {
            Ok(())
        } else {
            Err(AppError::NotFound(format!("проект {}", id.value())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::Mutex;

    /// In-memory хранилище проектов с автоинкрементным id.
    #[derive(Default)]
    struct InMemoryProjects {
        rows: Mutex<Vec<Project>>,
    }

    #[async_trait]
    impl ProjectRepository for InMemoryProjects {
        async fn create(&self, name: &str) -> Result<Project, AppError> {
            let mut rows = self.rows.lock().unwrap();
            if rows.iter().any(|p| p.name == name) {
                return Err(AppError::Conflict(format!(
                    "проект '{name}' уже существует"
                )));
            }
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
            let before = rows.len();
            rows.retain(|p| p.id != id);
            Ok(rows.len() != before)
        }
    }

    fn repo() -> Arc<InMemoryProjects> {
        Arc::new(InMemoryProjects::default())
    }

    #[test]
    fn creates_project() {
        let projects = repo();
        let created = pollster::block_on(CreateProject::new(projects).execute("alpha")).unwrap();
        assert_eq!(created.name, "alpha");
        assert_eq!(created.id, ProjectId::new(1));
    }

    #[test]
    fn rejects_duplicate_name() {
        let projects = repo();
        let create = CreateProject::new(projects);
        pollster::block_on(create.execute("alpha")).unwrap();
        let err = pollster::block_on(create.execute("alpha")).unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[test]
    fn rejects_invalid_name() {
        let projects = repo();
        let err = pollster::block_on(CreateProject::new(projects).execute("  ")).unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
    }

    #[test]
    fn lists_projects() {
        let projects = repo();
        let create = CreateProject::new(projects.clone());
        pollster::block_on(create.execute("alpha")).unwrap();
        pollster::block_on(create.execute("beta")).unwrap();
        let all = pollster::block_on(ListProjects::new(projects).execute()).unwrap();
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn gets_existing_project() {
        let projects = repo();
        let created =
            pollster::block_on(CreateProject::new(projects.clone()).execute("alpha")).unwrap();
        let fetched = pollster::block_on(GetProject::new(projects).execute(created.id)).unwrap();
        assert_eq!(fetched, created);
    }

    #[test]
    fn get_missing_project_is_not_found() {
        let projects = repo();
        let err =
            pollster::block_on(GetProject::new(projects).execute(ProjectId::new(99))).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn deletes_existing_project() {
        let projects = repo();
        let created =
            pollster::block_on(CreateProject::new(projects.clone()).execute("alpha")).unwrap();
        pollster::block_on(DeleteProject::new(projects.clone()).execute(created.id)).unwrap();
        let err = pollster::block_on(GetProject::new(projects).execute(created.id)).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn delete_missing_project_is_not_found() {
        let projects = repo();
        let err = pollster::block_on(DeleteProject::new(projects).execute(ProjectId::new(99)))
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }
}
