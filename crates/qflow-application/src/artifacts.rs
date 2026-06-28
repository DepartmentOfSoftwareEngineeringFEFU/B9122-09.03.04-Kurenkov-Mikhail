//! Use-case'ы артефактов: объекты CAS, артефакты, версии, алиасы.
//!
//! Зависят только от портов [`BlobStore`]/[`ArtifactRepository`] и доменного
//! слоя. Доменные предикаты (`Manifest::eq_fileset`, `next_version_number`)
//! живут в `qflow-domain`; здесь — оркестровка.

use crate::error::AppError;
use crate::events::{AppEvent, EventPublisher};
use crate::ports::{ArtifactRepository, BlobStore, ProjectRepository};
use qflow_domain::artifact::{
    validate_artifact_name, Artifact, ArtifactVersion, Blob, VersionAlias, LATEST_ALIAS,
};
use qflow_domain::ids::{ArtifactId, ContentHash, ProjectId};
use qflow_domain::manifest::Manifest;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Загрузка объекта в CAS: кладёт содержимое и фиксирует его метаданные.
pub struct PutBlob {
    blobs: Arc<dyn BlobStore>,
    artifacts: Arc<dyn ArtifactRepository>,
}

impl PutBlob {
    pub fn new(blobs: Arc<dyn BlobStore>, artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { blobs, artifacts }
    }

    pub async fn execute(&self, bytes: Vec<u8>) -> Result<ContentHash, AppError> {
        let size = bytes.len() as i64;
        let hash = self.blobs.put(bytes).await?;
        self.artifacts
            .record_blob(&Blob {
                hash: hash.clone(),
                size,
            })
            .await?;
        Ok(hash)
    }
}

/// Регистрация артефакта: валидация имени, сохранение (имя уникально в проекте).
pub struct RegisterArtifact {
    artifacts: Arc<dyn ArtifactRepository>,
    events: Arc<dyn EventPublisher>,
}

impl RegisterArtifact {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>, events: Arc<dyn EventPublisher>) -> Self {
        Self { artifacts, events }
    }

    pub async fn execute(&self, project: ProjectId, name: &str) -> Result<Artifact, AppError> {
        validate_artifact_name(name)?;
        let artifact = self.artifacts.create_artifact(project, name).await?;
        self.events
            .publish(AppEvent::ArtifactCreated(artifact.clone()));
        Ok(artifact)
    }
}

/// Получение артефакта (отсутствует → [`AppError::NotFound`]).
pub struct GetArtifact {
    artifacts: Arc<dyn ArtifactRepository>,
}

impl GetArtifact {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { artifacts }
    }

    pub async fn execute(&self, id: ArtifactId) -> Result<Artifact, AppError> {
        self.artifacts
            .find_artifact(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("артефакт {}", id.value())))
    }
}

/// Список артефактов проекта.
pub struct ListArtifacts {
    artifacts: Arc<dyn ArtifactRepository>,
}

impl ListArtifacts {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { artifacts }
    }

    pub async fn execute(&self, project: ProjectId) -> Result<Vec<Artifact>, AppError> {
        self.artifacts.list_artifacts(project).await
    }
}

/// Результат регистрации версии.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterOutcome {
    /// Создана новая версия.
    Created(ArtifactVersion),
    /// Набор файлов совпал с последней версией — новая не создавалась.
    Unchanged(ArtifactVersion),
}

/// Регистрация версии: проверка наличия всех blob'ов, отсечение идентичного
/// набора файлов, транзакционная вставка с переназначением алиаса `latest`.
pub struct RegisterVersion {
    artifacts: Arc<dyn ArtifactRepository>,
    blobs: Arc<dyn BlobStore>,
    events: Arc<dyn EventPublisher>,
}

impl RegisterVersion {
    pub fn new(
        artifacts: Arc<dyn ArtifactRepository>,
        blobs: Arc<dyn BlobStore>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            artifacts,
            blobs,
            events,
        }
    }

    pub async fn execute(
        &self,
        artifact: ArtifactId,
        manifest: Manifest,
        metadata: BTreeMap<String, String>,
    ) -> Result<RegisterOutcome, AppError> {
        if self.artifacts.find_artifact(artifact).await?.is_none() {
            return Err(AppError::NotFound(format!("артефакт {}", artifact.value())));
        }
        // Все объекты манифеста должны быть предварительно загружены в CAS.
        for entry in &manifest.entries {
            if !self.blobs.has(&entry.hash).await? {
                return Err(AppError::InvalidConfig(format!(
                    "объект {} не загружен",
                    entry.hash.as_str()
                )));
            }
        }
        let last = self.artifacts.last_version(artifact).await?;
        if let Some(last) = &last {
            if last.manifest.eq_fileset(&manifest) {
                return Ok(RegisterOutcome::Unchanged(last.clone()));
            }
        }
        let number = Manifest::next_version_number(last.map(|v| v.number));
        let version = self
            .artifacts
            .insert_version(artifact, number, &manifest, &metadata)
            .await?;
        self.events.publish(AppEvent::VersionRegistered {
            artifact,
            version: version.clone(),
        });
        Ok(RegisterOutcome::Created(version))
    }
}

/// Версия по номеру (отсутствует → [`AppError::NotFound`]).
pub struct GetVersion {
    artifacts: Arc<dyn ArtifactRepository>,
}

impl GetVersion {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { artifacts }
    }

    pub async fn execute(
        &self,
        artifact: ArtifactId,
        number: i64,
    ) -> Result<ArtifactVersion, AppError> {
        self.artifacts
            .get_version(artifact, number)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("версия {number}")))
    }
}

/// История версий артефакта.
pub struct ListVersions {
    artifacts: Arc<dyn ArtifactRepository>,
}

impl ListVersions {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { artifacts }
    }

    pub async fn execute(&self, artifact: ArtifactId) -> Result<Vec<ArtifactVersion>, AppError> {
        self.artifacts.list_versions(artifact).await
    }
}

/// Выдача файла версии: путь → хеш (из манифеста) → содержимое из CAS.
pub struct ServeVersionFile {
    artifacts: Arc<dyn ArtifactRepository>,
    blobs: Arc<dyn BlobStore>,
}

impl ServeVersionFile {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>, blobs: Arc<dyn BlobStore>) -> Self {
        Self { artifacts, blobs }
    }

    pub async fn execute(
        &self,
        artifact: ArtifactId,
        number: i64,
        path: &str,
    ) -> Result<Vec<u8>, AppError> {
        let version = self
            .artifacts
            .get_version(artifact, number)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("версия {number}")))?;
        let entry = version
            .manifest
            .entries
            .iter()
            .find(|e| e.path == path)
            .ok_or_else(|| AppError::NotFound(format!("файл '{path}'")))?;
        self.blobs.get(&entry.hash).await
    }
}

/// Выдача файла версии артефакта по ИМЕНАМ проекта и артефакта и номеру-или-тегу
/// версии. Удобная адресация для окна задачи (§3.7.5): автор `qflow.yaml` не
/// обязан знать числовые id артефакта. `version` — номер версии либо алиас
/// (`latest` или пользовательский).
pub struct ServeArtifactFileByName {
    projects: Arc<dyn ProjectRepository>,
    artifacts: Arc<dyn ArtifactRepository>,
    blobs: Arc<dyn BlobStore>,
}

impl ServeArtifactFileByName {
    pub fn new(
        projects: Arc<dyn ProjectRepository>,
        artifacts: Arc<dyn ArtifactRepository>,
        blobs: Arc<dyn BlobStore>,
    ) -> Self {
        Self {
            projects,
            artifacts,
            blobs,
        }
    }

    pub async fn execute(
        &self,
        project_name: &str,
        artifact_name: &str,
        version: &str,
        path: &str,
    ) -> Result<Vec<u8>, AppError> {
        let project = self
            .projects
            .list()
            .await?
            .into_iter()
            .find(|p| p.name == project_name)
            .ok_or_else(|| AppError::NotFound(format!("проект '{project_name}'")))?;
        let artifact = self
            .artifacts
            .find_artifact_by_name(project.id, artifact_name)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("артефакт '{artifact_name}'")))?;
        // Сегмент версии — либо номер, либо алиас (latest/пользовательский).
        let number = match version.parse::<i64>() {
            Ok(n) => n,
            Err(_) => self
                .artifacts
                .resolve_alias(artifact.id, version)
                .await?
                .ok_or_else(|| AppError::NotFound(format!("версия/тег '{version}'")))?,
        };
        let version = self
            .artifacts
            .get_version(artifact.id, number)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("версия {number}")))?;
        let entry = version
            .manifest
            .entries
            .iter()
            .find(|e| e.path == path)
            .ok_or_else(|| AppError::NotFound(format!("файл '{path}'")))?;
        self.blobs.get(&entry.hash).await
    }
}

/// Назначение пользовательского алиаса версии.
pub struct SetVersionAlias {
    artifacts: Arc<dyn ArtifactRepository>,
    events: Arc<dyn EventPublisher>,
}

impl SetVersionAlias {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>, events: Arc<dyn EventPublisher>) -> Self {
        Self { artifacts, events }
    }

    pub async fn execute(
        &self,
        artifact: ArtifactId,
        name: &str,
        number: i64,
    ) -> Result<(), AppError> {
        if self
            .artifacts
            .get_version(artifact, number)
            .await?
            .is_none()
        {
            return Err(AppError::NotFound(format!("версия {number}")));
        }
        self.artifacts
            .set_alias(artifact, name, number, false)
            .await?;
        self.events.publish(AppEvent::AliasChanged {
            artifact,
            name: name.to_string(),
        });
        Ok(())
    }
}

/// Удаление алиаса (отсутствует → [`AppError::NotFound`]).
pub struct RemoveVersionAlias {
    artifacts: Arc<dyn ArtifactRepository>,
    events: Arc<dyn EventPublisher>,
}

impl RemoveVersionAlias {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>, events: Arc<dyn EventPublisher>) -> Self {
        Self { artifacts, events }
    }

    pub async fn execute(&self, artifact: ArtifactId, name: &str) -> Result<(), AppError> {
        if self.artifacts.remove_alias(artifact, name).await? {
            self.events.publish(AppEvent::AliasChanged {
                artifact,
                name: name.to_string(),
            });
            Ok(())
        } else {
            Err(AppError::NotFound(format!("алиас '{name}'")))
        }
    }
}

/// Список алиасов артефакта.
pub struct ListAliases {
    artifacts: Arc<dyn ArtifactRepository>,
}

impl ListAliases {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { artifacts }
    }

    pub async fn execute(&self, artifact: ArtifactId) -> Result<Vec<VersionAlias>, AppError> {
        self.artifacts.list_aliases(artifact).await
    }
}

/// Разрешение алиаса в номер версии (отсутствует → [`AppError::NotFound`]).
pub struct ResolveAlias {
    artifacts: Arc<dyn ArtifactRepository>,
}

impl ResolveAlias {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { artifacts }
    }

    pub async fn execute(&self, artifact: ArtifactId, name: &str) -> Result<i64, AppError> {
        self.artifacts
            .resolve_alias(artifact, name)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("алиас '{name}'")))
    }
}

/// Удаление артефакта целиком (версии/манифесты/алиасы; blob'ы CAS остаются).
pub struct DeleteArtifact {
    artifacts: Arc<dyn ArtifactRepository>,
}

impl DeleteArtifact {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { artifacts }
    }

    pub async fn execute(&self, artifact: ArtifactId) -> Result<(), AppError> {
        if self.artifacts.delete(artifact).await? {
            Ok(())
        } else {
            Err(AppError::NotFound(format!("артефакт {}", artifact.value())))
        }
    }
}

/// Удаление конкретной версии артефакта.
pub struct DeleteVersion {
    artifacts: Arc<dyn ArtifactRepository>,
}

impl DeleteVersion {
    pub fn new(artifacts: Arc<dyn ArtifactRepository>) -> Self {
        Self { artifacts }
    }

    pub async fn execute(&self, artifact: ArtifactId, number: i64) -> Result<(), AppError> {
        if self.artifacts.delete_version(artifact, number).await? {
            Ok(())
        } else {
            Err(AppError::NotFound(format!(
                "версия {number} артефакта {}",
                artifact.value()
            )))
        }
    }
}

/// Системный алиас `latest` (переназначается хранилищем при вставке версии).
pub const LATEST: &str = LATEST_ALIAS;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::InMemoryEventPublisher;
    use async_trait::async_trait;
    use qflow_domain::artifact::Blob;
    use qflow_domain::ids::VersionId;
    use qflow_domain::manifest::ManifestEntry;
    use std::collections::hash_map::DefaultHasher;
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher as _};
    use std::sync::Mutex;

    /// In-memory CAS: хеш — детерминированная функция содержимого (для дедупа).
    #[derive(Default)]
    struct InMemoryBlobs {
        objects: Mutex<HashMap<String, Vec<u8>>>,
    }

    fn hash_bytes(bytes: &[u8]) -> String {
        let mut h = DefaultHasher::new();
        bytes.hash(&mut h);
        format!("{:016x}", h.finish())
    }

    #[async_trait]
    impl BlobStore for InMemoryBlobs {
        async fn put(&self, bytes: Vec<u8>) -> Result<ContentHash, AppError> {
            let hash = hash_bytes(&bytes);
            self.objects.lock().unwrap().insert(hash.clone(), bytes);
            Ok(ContentHash::new(hash))
        }
        async fn has(&self, hash: &ContentHash) -> Result<bool, AppError> {
            Ok(self.objects.lock().unwrap().contains_key(hash.as_str()))
        }
        async fn get(&self, hash: &ContentHash) -> Result<Vec<u8>, AppError> {
            self.objects
                .lock()
                .unwrap()
                .get(hash.as_str())
                .cloned()
                .ok_or_else(|| AppError::NotFound(format!("blob {}", hash.as_str())))
        }
    }

    #[derive(Default)]
    struct ArtifactState {
        artifacts: Vec<Artifact>,
        blobs: HashMap<String, i64>,
        versions: Vec<ArtifactVersion>,
        aliases: Vec<(ArtifactId, VersionAlias)>,
    }

    #[derive(Default)]
    struct InMemoryArtifacts {
        state: Mutex<ArtifactState>,
    }

    #[async_trait]
    impl ArtifactRepository for InMemoryArtifacts {
        async fn create_artifact(
            &self,
            project: ProjectId,
            name: &str,
        ) -> Result<Artifact, AppError> {
            let mut s = self.state.lock().unwrap();
            if s.artifacts
                .iter()
                .any(|a| a.project_id == project && a.name == name)
            {
                return Err(AppError::Conflict(format!("артефакт '{name}' уже есть")));
            }
            let artifact = Artifact {
                id: ArtifactId::new(s.artifacts.len() as i64 + 1),
                project_id: project,
                name: name.to_string(),
            };
            s.artifacts.push(artifact.clone());
            Ok(artifact)
        }
        async fn find_artifact(&self, id: ArtifactId) -> Result<Option<Artifact>, AppError> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .artifacts
                .iter()
                .find(|a| a.id == id)
                .cloned())
        }
        async fn find_artifact_by_name(
            &self,
            project: ProjectId,
            name: &str,
        ) -> Result<Option<Artifact>, AppError> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .artifacts
                .iter()
                .find(|a| a.project_id == project && a.name == name)
                .cloned())
        }
        async fn list_artifacts(&self, project: ProjectId) -> Result<Vec<Artifact>, AppError> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .artifacts
                .iter()
                .filter(|a| a.project_id == project)
                .cloned()
                .collect())
        }
        async fn record_blob(&self, blob: &Blob) -> Result<(), AppError> {
            self.state
                .lock()
                .unwrap()
                .blobs
                .insert(blob.hash.as_str().to_string(), blob.size);
            Ok(())
        }
        async fn last_version(
            &self,
            artifact: ArtifactId,
        ) -> Result<Option<ArtifactVersion>, AppError> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .versions
                .iter()
                .filter(|v| v.artifact_id == artifact)
                .max_by_key(|v| v.number)
                .cloned())
        }
        async fn insert_version(
            &self,
            artifact: ArtifactId,
            number: i64,
            manifest: &Manifest,
            metadata: &BTreeMap<String, String>,
        ) -> Result<ArtifactVersion, AppError> {
            let mut s = self.state.lock().unwrap();
            let version = ArtifactVersion {
                id: qflow_domain::ids::VersionId::new(s.versions.len() as i64 + 1),
                artifact_id: artifact,
                number,
                manifest: manifest.clone(),
                metadata: metadata.clone(),
            };
            s.versions.push(version.clone());
            s.aliases
                .retain(|(a, al)| !(*a == artifact && al.name == LATEST_ALIAS));
            s.aliases.push((
                artifact,
                VersionAlias {
                    name: LATEST_ALIAS.to_string(),
                    number,
                    is_system: true,
                },
            ));
            Ok(version)
        }
        async fn get_version(
            &self,
            artifact: ArtifactId,
            number: i64,
        ) -> Result<Option<ArtifactVersion>, AppError> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .versions
                .iter()
                .find(|v| v.artifact_id == artifact && v.number == number)
                .cloned())
        }
        async fn list_versions(
            &self,
            artifact: ArtifactId,
        ) -> Result<Vec<ArtifactVersion>, AppError> {
            let mut v: Vec<_> = self
                .state
                .lock()
                .unwrap()
                .versions
                .iter()
                .filter(|v| v.artifact_id == artifact)
                .cloned()
                .collect();
            v.sort_by_key(|v| v.number);
            Ok(v)
        }
        async fn set_alias(
            &self,
            artifact: ArtifactId,
            name: &str,
            number: i64,
            is_system: bool,
        ) -> Result<(), AppError> {
            let mut s = self.state.lock().unwrap();
            s.aliases
                .retain(|(a, al)| !(*a == artifact && al.name == name));
            s.aliases.push((
                artifact,
                VersionAlias {
                    name: name.to_string(),
                    number,
                    is_system,
                },
            ));
            Ok(())
        }
        async fn remove_alias(&self, artifact: ArtifactId, name: &str) -> Result<bool, AppError> {
            let mut s = self.state.lock().unwrap();
            let before = s.aliases.len();
            s.aliases
                .retain(|(a, al)| !(*a == artifact && al.name == name));
            Ok(s.aliases.len() != before)
        }
        async fn resolve_alias(
            &self,
            artifact: ArtifactId,
            name: &str,
        ) -> Result<Option<i64>, AppError> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .aliases
                .iter()
                .find(|(a, al)| *a == artifact && al.name == name)
                .map(|(_, al)| al.number))
        }
        async fn list_aliases(&self, artifact: ArtifactId) -> Result<Vec<VersionAlias>, AppError> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .aliases
                .iter()
                .filter(|(a, _)| *a == artifact)
                .map(|(_, al)| al.clone())
                .collect())
        }
        async fn delete(&self, artifact: ArtifactId) -> Result<bool, AppError> {
            let mut s = self.state.lock().unwrap();
            let before = s.artifacts.len();
            s.artifacts.retain(|a| a.id != artifact);
            s.versions.retain(|v| v.artifact_id != artifact);
            s.aliases.retain(|(a, _)| *a != artifact);
            Ok(s.artifacts.len() != before)
        }
        async fn delete_version(
            &self,
            artifact: ArtifactId,
            number: i64,
        ) -> Result<bool, AppError> {
            let mut s = self.state.lock().unwrap();
            let before = s.versions.len();
            s.versions
                .retain(|v| !(v.artifact_id == artifact && v.number == number));
            s.aliases
                .retain(|(a, al)| !(*a == artifact && al.number == number));
            Ok(s.versions.len() != before)
        }

        async fn find_version_ref(
            &self,
            version: VersionId,
        ) -> Result<Option<(ArtifactId, String, i64)>, AppError> {
            let s = self.state.lock().unwrap();
            let ver = s.versions.iter().find(|v| v.id == version).cloned();
            Ok(ver.and_then(|v| {
                s.artifacts
                    .iter()
                    .find(|a| a.id == v.artifact_id)
                    .map(|a| (a.id, a.name.clone(), v.number))
            }))
        }
    }

    /// Минимальное хранилище проектов: только то, что нужно для адресации по имени.
    struct InMemoryProjects {
        rows: Vec<qflow_domain::project::Project>,
    }
    #[async_trait]
    impl ProjectRepository for InMemoryProjects {
        async fn create(&self, _name: &str) -> Result<qflow_domain::project::Project, AppError> {
            unimplemented!()
        }
        async fn list(&self) -> Result<Vec<qflow_domain::project::Project>, AppError> {
            Ok(self.rows.clone())
        }
        async fn find(
            &self,
            id: ProjectId,
        ) -> Result<Option<qflow_domain::project::Project>, AppError> {
            Ok(self.rows.iter().find(|p| p.id == id).cloned())
        }
        async fn delete(&self, _id: ProjectId) -> Result<bool, AppError> {
            unimplemented!()
        }
    }

    fn deps() -> (Arc<InMemoryArtifacts>, Arc<InMemoryBlobs>) {
        (
            Arc::new(InMemoryArtifacts::default()),
            Arc::new(InMemoryBlobs::default()),
        )
    }

    /// Проект с id 1 и заданным именем (`mk_artifact` создаёт артефакты в проекте 1).
    fn projects(name: &str) -> Arc<InMemoryProjects> {
        Arc::new(InMemoryProjects {
            rows: vec![qflow_domain::project::Project {
                id: ProjectId::new(1),
                name: name.to_string(),
            }],
        })
    }

    fn block<F: std::future::Future>(f: F) -> F::Output {
        pollster::block_on(f)
    }

    /// Загружает содержимое через PutBlob и возвращает запись манифеста для пути.
    fn upload(
        arts: &Arc<InMemoryArtifacts>,
        blobs: &Arc<InMemoryBlobs>,
        path: &str,
        content: &[u8],
    ) -> ManifestEntry {
        let hash =
            block(PutBlob::new(blobs.clone(), arts.clone()).execute(content.to_vec())).unwrap();
        ManifestEntry {
            path: path.to_string(),
            hash,
            size: content.len() as i64,
        }
    }

    fn mk_artifact(arts: &Arc<InMemoryArtifacts>) -> ArtifactId {
        block(
            RegisterArtifact::new(arts.clone(), Arc::new(InMemoryEventPublisher::default()))
                .execute(ProjectId::new(1), "model"),
        )
        .unwrap()
        .id
    }

    fn register_version(
        arts: &Arc<InMemoryArtifacts>,
        blobs: &Arc<InMemoryBlobs>,
    ) -> RegisterVersion {
        RegisterVersion::new(
            arts.clone(),
            blobs.clone(),
            Arc::new(InMemoryEventPublisher::default()),
        )
    }

    #[test]
    fn put_blob_dedups_same_content() {
        let (arts, blobs) = deps();
        let put = PutBlob::new(blobs.clone(), arts.clone());
        let h1 = block(put.execute(b"abc".to_vec())).unwrap();
        let h2 = block(put.execute(b"abc".to_vec())).unwrap();
        assert_eq!(h1, h2);
        assert_eq!(blobs.objects.lock().unwrap().len(), 1);
    }

    #[test]
    fn register_artifact_rejects_duplicate() {
        let (arts, _) = deps();
        let reg = RegisterArtifact::new(arts.clone(), Arc::new(InMemoryEventPublisher::default()));
        block(reg.execute(ProjectId::new(1), "model")).unwrap();
        let err = block(reg.execute(ProjectId::new(1), "model")).unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[test]
    fn register_artifact_rejects_blank_name() {
        let (arts, _) = deps();
        let err = block(
            RegisterArtifact::new(arts, Arc::new(InMemoryEventPublisher::default()))
                .execute(ProjectId::new(1), "  "),
        )
        .unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
    }

    #[test]
    fn register_artifact_publishes_artifact_created() {
        let (arts, _) = deps();
        let events = Arc::new(InMemoryEventPublisher::default());
        let artifact =
            block(RegisterArtifact::new(arts, events.clone()).execute(ProjectId::new(1), "model"))
                .unwrap();
        let published = events.events.lock().unwrap();
        assert_eq!(published.len(), 1);
        match &published[0] {
            AppEvent::ArtifactCreated(a) => assert_eq!(a.id, artifact.id),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn first_version_is_created_number_one() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        let m = Manifest::new(vec![upload(&arts, &blobs, "f", b"v1")]);
        let events = Arc::new(InMemoryEventPublisher::default());
        let out = block(
            RegisterVersion::new(arts.clone(), blobs.clone(), events.clone()).execute(
                id,
                m,
                BTreeMap::new(),
            ),
        )
        .unwrap();
        match out {
            RegisterOutcome::Created(v) => assert_eq!(v.number, 1),
            _ => panic!("ожидалось Created"),
        }
        let published = events.events.lock().unwrap();
        assert_eq!(published.len(), 1);
        match &published[0] {
            AppEvent::VersionRegistered {
                artifact,
                version: v,
            } => {
                assert_eq!(*artifact, id);
                assert_eq!(v.number, 1);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn identical_fileset_is_unchanged() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        let events = Arc::new(InMemoryEventPublisher::default());
        let reg = RegisterVersion::new(arts.clone(), blobs.clone(), events.clone());
        let m1 = Manifest::new(vec![upload(&arts, &blobs, "f", b"v1")]);
        block(reg.execute(id, m1, BTreeMap::new())).unwrap();
        // Тот же набор файлов снова.
        let m2 = Manifest::new(vec![upload(&arts, &blobs, "f", b"v1")]);
        let out = block(reg.execute(id, m2, BTreeMap::new())).unwrap();
        match out {
            RegisterOutcome::Unchanged(v) => assert_eq!(v.number, 1),
            _ => panic!("ожидалось Unchanged"),
        }
        assert_eq!(block(ListVersions::new(arts).execute(id)).unwrap().len(), 1);
        // Unchanged не публикует VersionRegistered повторно.
        assert_eq!(events.events.lock().unwrap().len(), 1);
    }

    #[test]
    fn changed_fileset_increments_number() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        let reg = register_version(&arts, &blobs);
        let m1 = Manifest::new(vec![upload(&arts, &blobs, "f", b"v1")]);
        block(reg.execute(id, m1, BTreeMap::new())).unwrap();
        let m2 = Manifest::new(vec![upload(&arts, &blobs, "f", b"v2")]);
        let out = block(reg.execute(id, m2, BTreeMap::new())).unwrap();
        match out {
            RegisterOutcome::Created(v) => assert_eq!(v.number, 2),
            _ => panic!("ожидалось Created"),
        }
    }

    #[test]
    fn missing_blob_is_rejected() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        // Запись манифеста на не загруженный объект.
        let m = Manifest::new(vec![ManifestEntry {
            path: "f".into(),
            hash: ContentHash::new("deadbeef"),
            size: 1,
        }]);
        let err =
            block(
                RegisterVersion::new(arts, blobs, Arc::new(InMemoryEventPublisher::default()))
                    .execute(id, m, BTreeMap::new()),
            )
            .unwrap_err();
        assert!(matches!(err, AppError::InvalidConfig(_)));
    }

    #[test]
    fn latest_alias_follows_newest_version() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        let reg = register_version(&arts, &blobs);
        block(reg.execute(
            id,
            Manifest::new(vec![upload(&arts, &blobs, "f", b"v1")]),
            BTreeMap::new(),
        ))
        .unwrap();
        block(reg.execute(
            id,
            Manifest::new(vec![upload(&arts, &blobs, "f", b"v2")]),
            BTreeMap::new(),
        ))
        .unwrap();
        let n = block(ResolveAlias::new(arts).execute(id, LATEST)).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn serve_version_file_returns_blob_bytes() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        let entry = upload(&arts, &blobs, "weights.bin", b"payload");
        block(register_version(&arts, &blobs).execute(
            id,
            Manifest::new(vec![entry]),
            BTreeMap::new(),
        ))
        .unwrap();
        let bytes = block(ServeVersionFile::new(arts.clone(), blobs).execute(id, 1, "weights.bin"))
            .unwrap();
        assert_eq!(bytes, b"payload");
    }

    #[test]
    fn serve_by_name_resolves_number_and_tag() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts); // проект 1, артефакт "model"
        let entry = upload(&arts, &blobs, "index.js", b"module");
        block(register_version(&arts, &blobs).execute(
            id,
            Manifest::new(vec![entry]),
            BTreeMap::new(),
        ))
        .unwrap();
        let uc = ServeArtifactFileByName::new(projects("demo"), arts.clone(), blobs.clone());
        // По номеру версии.
        let by_num = block(uc.execute("demo", "model", "1", "index.js")).unwrap();
        assert_eq!(by_num, b"module");
        // По системному тегу latest (назначается при вставке версии).
        let by_tag = block(uc.execute("demo", "model", "latest", "index.js")).unwrap();
        assert_eq!(by_tag, b"module");
    }

    #[test]
    fn serve_by_name_unknown_project_or_artifact_is_not_found() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        block(register_version(&arts, &blobs).execute(
            id,
            Manifest::new(vec![upload(&arts, &blobs, "index.js", b"m")]),
            BTreeMap::new(),
        ))
        .unwrap();
        let uc = ServeArtifactFileByName::new(projects("demo"), arts.clone(), blobs.clone());
        assert!(matches!(
            block(uc.execute("ghost", "model", "1", "index.js")).unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(matches!(
            block(uc.execute("demo", "ghost", "1", "index.js")).unwrap_err(),
            AppError::NotFound(_)
        ));
    }

    #[test]
    fn serve_unknown_path_is_not_found() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        block(register_version(&arts, &blobs).execute(
            id,
            Manifest::new(vec![upload(&arts, &blobs, "f", b"x")]),
            BTreeMap::new(),
        ))
        .unwrap();
        let err = block(ServeVersionFile::new(arts, blobs).execute(id, 1, "nope")).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn user_alias_set_resolve_remove() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        block(register_version(&arts, &blobs).execute(
            id,
            Manifest::new(vec![upload(&arts, &blobs, "f", b"x")]),
            BTreeMap::new(),
        ))
        .unwrap();
        let alias_events = Arc::new(InMemoryEventPublisher::default());
        block(SetVersionAlias::new(arts.clone(), alias_events.clone()).execute(id, "prod", 1))
            .unwrap();
        assert_eq!(
            block(ResolveAlias::new(arts.clone()).execute(id, "prod")).unwrap(),
            1
        );
        block(RemoveVersionAlias::new(arts.clone(), alias_events.clone()).execute(id, "prod"))
            .unwrap();
        let err = block(ResolveAlias::new(arts).execute(id, "prod")).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));

        let published = alias_events.events.lock().unwrap();
        assert_eq!(published.len(), 2);
        for event in published.iter() {
            match event {
                AppEvent::AliasChanged { name, .. } => assert_eq!(name, "prod"),
                other => panic!("unexpected event: {other:?}"),
            }
        }
    }

    #[test]
    fn register_version_unknown_artifact_is_not_found() {
        let (arts, blobs) = deps();
        let err =
            block(
                RegisterVersion::new(arts, blobs, Arc::new(InMemoryEventPublisher::default()))
                    .execute(ArtifactId::new(99), Manifest::default(), BTreeMap::new()),
            )
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn delete_artifact_removes_it_then_not_found() {
        let (arts, blobs) = deps();
        let id = mk_artifact(&arts);
        block(register_version(&arts, &blobs).execute(
            id,
            Manifest::new(vec![upload(&arts, &blobs, "f", b"x")]),
            BTreeMap::new(),
        ))
        .unwrap();
        block(DeleteArtifact::new(arts.clone()).execute(id)).unwrap();
        assert!(block(arts.find_artifact(id)).unwrap().is_none());
        // Повторное удаление → NotFound.
        let err = block(DeleteArtifact::new(arts).execute(id)).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn delete_version_unknown_is_not_found() {
        let (arts, _blobs) = deps();
        let id = mk_artifact(&arts);
        let err = block(DeleteVersion::new(arts).execute(id, 1)).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }
}
