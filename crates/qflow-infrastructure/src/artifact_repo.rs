//! SQLite-адаптер хранилища артефактов (порт [`ArtifactRepository`]).
//!
//! Версии, манифесты, метаданные и алиасы разложены по нормализованным таблицам
//! (`artifacts`, `artifact_versions`, `manifest_entries`, `version_metadata`,
//! `version_aliases`, `blobs`). Регистрация версии и переназначение системного
//! алиаса `latest` идут в одной транзакции (инвариант непрерывной нумерации
//! гарантируется уникальным ограничением `(artifact_id, number)`).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::ArtifactRepository;
use qflow_domain::artifact::{Artifact, ArtifactVersion, Blob, VersionAlias, LATEST_ALIAS};
use qflow_domain::ids::{ArtifactId, ContentHash, ProjectId, VersionId};
use qflow_domain::manifest::{Manifest, ManifestEntry};
use sqlx::sqlite::SqlitePool;
use sqlx::Row;
use std::collections::BTreeMap;

/// Хранилище артефактов поверх таблиц.
pub struct SqliteArtifactRepository {
    pool: SqlitePool,
}

impl SqliteArtifactRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    fn map_artifact(row: &sqlx::sqlite::SqliteRow) -> Artifact {
        Artifact {
            id: ArtifactId::new(row.get::<i64, _>("id")),
            project_id: ProjectId::new(row.get::<i64, _>("project_id")),
            name: row.get::<String, _>("name"),
        }
    }

    /// Восстанавливает версию по строке `artifact_versions` (с манифестом и метаданными).
    async fn load_version(
        &self,
        row: sqlx::sqlite::SqliteRow,
    ) -> Result<ArtifactVersion, AppError> {
        let version_id = row.get::<i64, _>("id");

        let entry_rows = sqlx::query(
            "SELECT path, blob_hash, size FROM manifest_entries WHERE version_id = ? ORDER BY id",
        )
        .bind(version_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        let entries = entry_rows
            .into_iter()
            .map(|r| ManifestEntry {
                path: r.get::<String, _>("path"),
                hash: ContentHash::new(r.get::<String, _>("blob_hash")),
                size: r.get::<i64, _>("size"),
            })
            .collect();

        let meta_rows =
            sqlx::query("SELECT key, value FROM version_metadata WHERE version_id = ? ORDER BY id")
                .bind(version_id)
                .fetch_all(&self.pool)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        let metadata: BTreeMap<String, String> = meta_rows
            .into_iter()
            .map(|r| (r.get::<String, _>("key"), r.get::<String, _>("value")))
            .collect();

        Ok(ArtifactVersion {
            id: VersionId::new(version_id),
            artifact_id: ArtifactId::new(row.get::<i64, _>("artifact_id")),
            number: row.get::<i64, _>("number"),
            manifest: Manifest::new(entries),
            metadata,
        })
    }
}

#[async_trait]
impl ArtifactRepository for SqliteArtifactRepository {
    async fn create_artifact(&self, project: ProjectId, name: &str) -> Result<Artifact, AppError> {
        let result =
            sqlx::query("INSERT INTO artifacts (project_id, name) VALUES (?, ?) RETURNING id")
                .bind(project.value())
                .bind(name)
                .fetch_one(&self.pool)
                .await;
        match result {
            Ok(row) => Ok(Artifact {
                id: ArtifactId::new(row.get::<i64, _>("id")),
                project_id: project,
                name: name.to_string(),
            }),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(AppError::Conflict(
                format!("артефакт '{name}' уже существует в проекте"),
            )),
            Err(e) => Err(AppError::Port(e.to_string())),
        }
    }

    async fn find_artifact(&self, id: ArtifactId) -> Result<Option<Artifact>, AppError> {
        let row = sqlx::query("SELECT id, project_id, name FROM artifacts WHERE id = ?")
            .bind(id.value())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.as_ref().map(Self::map_artifact))
    }

    async fn find_artifact_by_name(
        &self,
        project: ProjectId,
        name: &str,
    ) -> Result<Option<Artifact>, AppError> {
        let row = sqlx::query(
            "SELECT id, project_id, name FROM artifacts WHERE project_id = ? AND name = ?",
        )
        .bind(project.value())
        .bind(name)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.as_ref().map(Self::map_artifact))
    }

    async fn list_artifacts(&self, project: ProjectId) -> Result<Vec<Artifact>, AppError> {
        let rows = sqlx::query(
            "SELECT id, project_id, name FROM artifacts WHERE project_id = ? ORDER BY id",
        )
        .bind(project.value())
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows.iter().map(Self::map_artifact).collect())
    }

    async fn record_blob(&self, blob: &Blob) -> Result<(), AppError> {
        sqlx::query("INSERT INTO blobs (hash, size) VALUES (?, ?) ON CONFLICT(hash) DO NOTHING")
            .bind(blob.hash.as_str())
            .bind(blob.size)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn last_version(
        &self,
        artifact: ArtifactId,
    ) -> Result<Option<ArtifactVersion>, AppError> {
        let row = sqlx::query(
            "SELECT id, artifact_id, number FROM artifact_versions
             WHERE artifact_id = ? ORDER BY number DESC LIMIT 1",
        )
        .bind(artifact.value())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        match row {
            Some(row) => Ok(Some(self.load_version(row).await?)),
            None => Ok(None),
        }
    }

    async fn insert_version(
        &self,
        artifact: ArtifactId,
        number: i64,
        manifest: &Manifest,
        metadata: &BTreeMap<String, String>,
    ) -> Result<ArtifactVersion, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        let version_id = match sqlx::query(
            "INSERT INTO artifact_versions (artifact_id, number, created_at)
             VALUES (?, ?, datetime('now')) RETURNING id",
        )
        .bind(artifact.value())
        .bind(number)
        .fetch_one(&mut *tx)
        .await
        {
            Ok(row) => row.get::<i64, _>("id"),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                return Err(AppError::Conflict(format!(
                    "версия {number} артефакта уже существует"
                )));
            }
            Err(e) => return Err(AppError::Port(e.to_string())),
        };

        for entry in &manifest.entries {
            sqlx::query(
                "INSERT INTO manifest_entries (version_id, path, blob_hash, size) VALUES (?, ?, ?, ?)",
            )
            .bind(version_id)
            .bind(&entry.path)
            .bind(entry.hash.as_str())
            .bind(entry.size)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        }

        for (key, value) in metadata {
            sqlx::query("INSERT INTO version_metadata (version_id, key, value) VALUES (?, ?, ?)")
                .bind(version_id)
                .bind(key)
                .bind(value)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        }

        // Переназначение системного алиаса `latest` на свежую версию.
        sqlx::query("DELETE FROM version_aliases WHERE artifact_id = ? AND name = ?")
            .bind(artifact.value())
            .bind(LATEST_ALIAS)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        sqlx::query(
            "INSERT INTO version_aliases (artifact_id, name, version_id, is_system)
             VALUES (?, ?, ?, 1)",
        )
        .bind(artifact.value())
        .bind(LATEST_ALIAS)
        .bind(version_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        Ok(ArtifactVersion {
            id: VersionId::new(version_id),
            artifact_id: artifact,
            number,
            manifest: manifest.clone(),
            metadata: metadata.clone(),
        })
    }

    async fn get_version(
        &self,
        artifact: ArtifactId,
        number: i64,
    ) -> Result<Option<ArtifactVersion>, AppError> {
        let row = sqlx::query(
            "SELECT id, artifact_id, number FROM artifact_versions
             WHERE artifact_id = ? AND number = ?",
        )
        .bind(artifact.value())
        .bind(number)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        match row {
            Some(row) => Ok(Some(self.load_version(row).await?)),
            None => Ok(None),
        }
    }

    async fn list_versions(&self, artifact: ArtifactId) -> Result<Vec<ArtifactVersion>, AppError> {
        let rows = sqlx::query(
            "SELECT id, artifact_id, number FROM artifact_versions
             WHERE artifact_id = ? ORDER BY number",
        )
        .bind(artifact.value())
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        let mut versions = Vec::with_capacity(rows.len());
        for row in rows {
            versions.push(self.load_version(row).await?);
        }
        Ok(versions)
    }

    async fn set_alias(
        &self,
        artifact: ArtifactId,
        name: &str,
        number: i64,
        is_system: bool,
    ) -> Result<(), AppError> {
        let version_id =
            sqlx::query("SELECT id FROM artifact_versions WHERE artifact_id = ? AND number = ?")
                .bind(artifact.value())
                .bind(number)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?
                .ok_or_else(|| AppError::NotFound(format!("версия {number}")))?
                .get::<i64, _>("id");

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        sqlx::query("DELETE FROM version_aliases WHERE artifact_id = ? AND name = ?")
            .bind(artifact.value())
            .bind(name)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        sqlx::query(
            "INSERT INTO version_aliases (artifact_id, name, version_id, is_system)
             VALUES (?, ?, ?, ?)",
        )
        .bind(artifact.value())
        .bind(name)
        .bind(version_id)
        .bind(is_system as i64)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(())
    }

    async fn remove_alias(&self, artifact: ArtifactId, name: &str) -> Result<bool, AppError> {
        let result = sqlx::query("DELETE FROM version_aliases WHERE artifact_id = ? AND name = ?")
            .bind(artifact.value())
            .bind(name)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(result.rows_affected() > 0)
    }

    async fn resolve_alias(
        &self,
        artifact: ArtifactId,
        name: &str,
    ) -> Result<Option<i64>, AppError> {
        let row = sqlx::query(
            "SELECT v.number AS number FROM version_aliases a
             JOIN artifact_versions v ON v.id = a.version_id
             WHERE a.artifact_id = ? AND a.name = ?",
        )
        .bind(artifact.value())
        .bind(name)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.map(|r| r.get::<i64, _>("number")))
    }

    async fn list_aliases(&self, artifact: ArtifactId) -> Result<Vec<VersionAlias>, AppError> {
        let rows = sqlx::query(
            "SELECT a.name AS name, v.number AS number, a.is_system AS is_system
             FROM version_aliases a JOIN artifact_versions v ON v.id = a.version_id
             WHERE a.artifact_id = ? ORDER BY a.name",
        )
        .bind(artifact.value())
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| VersionAlias {
                name: r.get::<String, _>("name"),
                number: r.get::<i64, _>("number"),
                is_system: r.get::<i64, _>("is_system") != 0,
            })
            .collect())
    }

    async fn delete(&self, artifact: ArtifactId) -> Result<bool, AppError> {
        // FK ON DELETE CASCADE убирает версии/манифесты/метаданные/алиасы;
        // blob'ы CAS остаются (прототип хранит их).
        let res = sqlx::query("DELETE FROM artifacts WHERE id = ?")
            .bind(artifact.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    async fn delete_version(&self, artifact: ArtifactId, number: i64) -> Result<bool, AppError> {
        let res = sqlx::query("DELETE FROM artifact_versions WHERE artifact_id = ? AND number = ?")
            .bind(artifact.value())
            .bind(number)
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    async fn find_version_ref(
        &self,
        version: VersionId,
    ) -> Result<Option<(ArtifactId, String, i64)>, AppError> {
        let row = sqlx::query(
            "SELECT av.artifact_id, a.name, av.number \
             FROM artifact_versions av \
             JOIN artifacts a ON av.artifact_id = a.id \
             WHERE av.id = ?",
        )
        .bind(version.value())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(row.map(|r| {
            (
                ArtifactId::new(r.get::<i64, _>("artifact_id")),
                r.get::<String, _>("name"),
                r.get::<i64, _>("number"),
            )
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    async fn repo() -> (SqliteArtifactRepository, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        sqlx::query("INSERT INTO projects (name) VALUES ('p')")
            .execute(&pool)
            .await
            .unwrap();
        (SqliteArtifactRepository::new(pool), dir)
    }

    fn manifest(path: &str, hash: &str) -> Manifest {
        Manifest::new(vec![ManifestEntry {
            path: path.to_string(),
            hash: ContentHash::new(hash),
            size: 3,
        }])
    }

    async fn record(repo: &SqliteArtifactRepository, hash: &str) {
        repo.record_blob(&Blob {
            hash: ContentHash::new(hash),
            size: 3,
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn create_artifact_round_trip_and_duplicate() {
        let (repo, _dir) = repo().await;
        let a = repo
            .create_artifact(ProjectId::new(1), "model")
            .await
            .unwrap();
        assert_eq!(repo.find_artifact(a.id).await.unwrap().unwrap(), a);
        assert_eq!(
            repo.find_artifact_by_name(ProjectId::new(1), "model")
                .await
                .unwrap()
                .unwrap(),
            a
        );
        let err = repo
            .create_artifact(ProjectId::new(1), "model")
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[tokio::test]
    async fn version_numbering_and_manifest_round_trip() {
        let (repo, _dir) = repo().await;
        let a = repo
            .create_artifact(ProjectId::new(1), "model")
            .await
            .unwrap();
        record(&repo, "aaa").await;
        record(&repo, "bbb").await;

        assert!(repo.last_version(a.id).await.unwrap().is_none());

        let mut meta = BTreeMap::new();
        meta.insert("k".to_string(), "v".to_string());
        let v1 = repo
            .insert_version(a.id, 1, &manifest("f", "aaa"), &meta)
            .await
            .unwrap();
        assert_eq!(v1.number, 1);

        let last = repo.last_version(a.id).await.unwrap().unwrap();
        assert_eq!(last.number, 1);
        assert_eq!(last.manifest, manifest("f", "aaa"));
        assert_eq!(last.metadata.get("k").map(String::as_str), Some("v"));

        let v2 = repo
            .insert_version(a.id, 2, &manifest("f", "bbb"), &BTreeMap::new())
            .await
            .unwrap();
        assert_eq!(v2.number, 2);
        assert_eq!(repo.list_versions(a.id).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn duplicate_number_conflicts() {
        let (repo, _dir) = repo().await;
        let a = repo
            .create_artifact(ProjectId::new(1), "model")
            .await
            .unwrap();
        record(&repo, "aaa").await;
        repo.insert_version(a.id, 1, &manifest("f", "aaa"), &BTreeMap::new())
            .await
            .unwrap();
        let err = repo
            .insert_version(a.id, 1, &manifest("f", "aaa"), &BTreeMap::new())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[tokio::test]
    async fn latest_alias_follows_newest_and_resolves() {
        let (repo, _dir) = repo().await;
        let a = repo
            .create_artifact(ProjectId::new(1), "model")
            .await
            .unwrap();
        record(&repo, "aaa").await;
        record(&repo, "bbb").await;
        repo.insert_version(a.id, 1, &manifest("f", "aaa"), &BTreeMap::new())
            .await
            .unwrap();
        repo.insert_version(a.id, 2, &manifest("f", "bbb"), &BTreeMap::new())
            .await
            .unwrap();
        assert_eq!(
            repo.resolve_alias(a.id, LATEST_ALIAS).await.unwrap(),
            Some(2)
        );
    }

    #[tokio::test]
    async fn user_alias_set_list_remove() {
        let (repo, _dir) = repo().await;
        let a = repo
            .create_artifact(ProjectId::new(1), "model")
            .await
            .unwrap();
        record(&repo, "aaa").await;
        repo.insert_version(a.id, 1, &manifest("f", "aaa"), &BTreeMap::new())
            .await
            .unwrap();
        repo.set_alias(a.id, "prod", 1, false).await.unwrap();
        assert_eq!(repo.resolve_alias(a.id, "prod").await.unwrap(), Some(1));

        let aliases = repo.list_aliases(a.id).await.unwrap();
        // latest (системный) + prod (пользовательский)
        assert_eq!(aliases.len(), 2);
        assert!(aliases.iter().any(|al| al.name == "prod" && !al.is_system));
        assert!(aliases.iter().any(|al| al.name == "latest" && al.is_system));

        assert!(repo.remove_alias(a.id, "prod").await.unwrap());
        assert_eq!(repo.resolve_alias(a.id, "prod").await.unwrap(), None);
        assert!(!repo.remove_alias(a.id, "prod").await.unwrap());
    }

    #[tokio::test]
    async fn delete_artifact_cascades_versions_and_aliases_keeps_blobs() {
        let (repo, _dir) = repo().await;
        let a = repo
            .create_artifact(ProjectId::new(1), "model")
            .await
            .unwrap();
        record(&repo, "aaa").await;
        repo.insert_version(a.id, 1, &manifest("f", "aaa"), &BTreeMap::new())
            .await
            .unwrap();
        repo.set_alias(a.id, "prod", 1, false).await.unwrap();

        assert!(repo.delete(a.id).await.unwrap());
        assert!(repo.find_artifact(a.id).await.unwrap().is_none());
        assert!(repo.list_versions(a.id).await.unwrap().is_empty());
        assert!(repo.list_aliases(a.id).await.unwrap().is_empty());
        // Повторное удаление — false.
        assert!(!repo.delete(a.id).await.unwrap());
        // Blob остаётся в CAS (прототип не делает GC).
        let blob = sqlx::query("SELECT size FROM blobs WHERE hash = 'aaa'")
            .fetch_optional(&repo.pool)
            .await
            .unwrap();
        assert!(blob.is_some());
    }

    #[tokio::test]
    async fn delete_version_removes_only_that_version() {
        let (repo, _dir) = repo().await;
        let a = repo
            .create_artifact(ProjectId::new(1), "model")
            .await
            .unwrap();
        record(&repo, "aaa").await;
        record(&repo, "bbb").await;
        repo.insert_version(a.id, 1, &manifest("f", "aaa"), &BTreeMap::new())
            .await
            .unwrap();
        repo.insert_version(a.id, 2, &manifest("f", "bbb"), &BTreeMap::new())
            .await
            .unwrap();
        repo.set_alias(a.id, "prod", 1, false).await.unwrap();

        assert!(repo.delete_version(a.id, 1).await.unwrap());
        assert!(repo.get_version(a.id, 1).await.unwrap().is_none());
        assert!(repo.get_version(a.id, 2).await.unwrap().is_some());
        // Алиас на удалённую версию ушёл вместе с ней.
        assert_eq!(repo.resolve_alias(a.id, "prod").await.unwrap(), None);
        // Несуществующая версия — false.
        assert!(!repo.delete_version(a.id, 99).await.unwrap());
    }

    #[tokio::test]
    async fn find_version_ref_returns_name_and_number() {
        let (repo, _d) = repo().await;
        let art = repo
            .create_artifact(ProjectId::new(1), "ml/model")
            .await
            .unwrap();
        // Empty manifest — no blob FK needed.
        let ver = repo
            .insert_version(art.id, 1, &Manifest::new(vec![]), &BTreeMap::new())
            .await
            .unwrap();
        let result = repo.find_version_ref(ver.id).await.unwrap();
        assert_eq!(result, Some((art.id, "ml/model".to_string(), 1)));
    }

    #[tokio::test]
    async fn find_version_ref_returns_none_for_unknown() {
        let (repo, _d) = repo().await;
        let result = repo.find_version_ref(VersionId::new(999)).await.unwrap();
        assert_eq!(result, None);
    }
}
