//! Контентно-адресуемое хранилище на файловой системе (порт [`BlobStore`]).
//!
//! Объект лежит по пути `<root>/blobs/<hh>/<hash>`, где `hh` — первые два символа
//! хеша (шардирование каталога). Запись атомарна (временный файл + `rename`),
//! что даёт дедупликацию и согласованность; чтение перепроверяет хеш (целостность).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::{BlobStore, Hasher};
use qflow_domain::ids::ContentHash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::fs;

/// ФС-CAS под корневым каталогом, хеширование — через инъектируемый [`Hasher`].
pub struct FsBlobStore {
    root: PathBuf,
    hasher: Arc<dyn Hasher>,
}

impl FsBlobStore {
    pub fn new(root: impl Into<PathBuf>, hasher: Arc<dyn Hasher>) -> Self {
        Self {
            root: root.into(),
            hasher,
        }
    }

    /// Путь объекта: `<root>/blobs/<hh>/<hash>`.
    fn object_path(&self, hash: &str) -> PathBuf {
        let shard = &hash[..2.min(hash.len())];
        self.root.join("blobs").join(shard).join(hash)
    }
}

#[async_trait]
impl BlobStore for FsBlobStore {
    async fn put(&self, bytes: Vec<u8>) -> Result<ContentHash, AppError> {
        let hash = self.hasher.hash(&bytes);
        let path = self.object_path(&hash);
        // Дедупликация: уже есть — не перезаписываем.
        if fs::try_exists(&path)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?
        {
            return Ok(ContentHash::new(hash));
        }
        let dir = path.parent().expect("у объекта есть родительский каталог");
        fs::create_dir_all(dir)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        // Атомарная запись: временный файл в том же каталоге → rename.
        let tmp = dir.join(format!(".tmp-{}", uuid::Uuid::new_v4()));
        fs::write(&tmp, &bytes)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        if let Err(e) = fs::rename(&tmp, &path).await {
            let _ = fs::remove_file(&tmp).await;
            return Err(AppError::Port(e.to_string()));
        }
        Ok(ContentHash::new(hash))
    }

    async fn has(&self, hash: &ContentHash) -> Result<bool, AppError> {
        fs::try_exists(self.object_path(hash.as_str()))
            .await
            .map_err(|e| AppError::Port(e.to_string()))
    }

    async fn get(&self, hash: &ContentHash) -> Result<Vec<u8>, AppError> {
        let path = self.object_path(hash.as_str());
        let bytes = read_or_not_found(&path, hash.as_str()).await?;
        // Проверка целостности при чтении.
        let actual = self.hasher.hash(&bytes);
        if actual != hash.as_str() {
            return Err(AppError::Port(format!(
                "нарушена целостность объекта {}: фактический хеш {actual}",
                hash.as_str()
            )));
        }
        Ok(bytes)
    }
}

async fn read_or_not_found(path: &Path, hash: &str) -> Result<Vec<u8>, AppError> {
    match fs::read(path).await {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(AppError::NotFound(format!("объект {hash}")))
        }
        Err(e) => Err(AppError::Port(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hasher::Sha256Hasher;

    fn store() -> (FsBlobStore, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsBlobStore::new(dir.path().to_path_buf(), Arc::new(Sha256Hasher));
        (store, dir)
    }

    #[tokio::test]
    async fn put_then_get_round_trip() {
        let (store, _dir) = store();
        let hash = store.put(b"payload".to_vec()).await.unwrap();
        assert!(store.has(&hash).await.unwrap());
        assert_eq!(store.get(&hash).await.unwrap(), b"payload");
    }

    #[tokio::test]
    async fn put_is_content_addressed_and_dedups() {
        let (store, _dir) = store();
        let h1 = store.put(b"abc".to_vec()).await.unwrap();
        let h2 = store.put(b"abc".to_vec()).await.unwrap();
        assert_eq!(h1, h2);
        // sha256("abc")
        assert_eq!(
            h1.as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[tokio::test]
    async fn has_is_false_for_unknown() {
        let (store, _dir) = store();
        assert!(!store.has(&ContentHash::new("deadbeef")).await.unwrap());
    }

    #[tokio::test]
    async fn get_missing_is_not_found() {
        let (store, _dir) = store();
        let err = store.get(&ContentHash::new("deadbeef")).await.unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[tokio::test]
    async fn corrupted_object_fails_integrity() {
        let (store, _dir) = store();
        let hash = store.put(b"payload".to_vec()).await.unwrap();
        // Подменяем содержимое объекта в обход put.
        let path = store.object_path(hash.as_str());
        tokio::fs::write(&path, b"tampered").await.unwrap();
        let err = store.get(&hash).await.unwrap_err();
        assert!(matches!(err, AppError::Port(_)));
    }
}
