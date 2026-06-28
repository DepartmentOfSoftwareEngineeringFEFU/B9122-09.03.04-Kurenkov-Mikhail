//! Каталог вывода запуска на файловой системе (порт [`RunFileStore`]).
//!
//! Файлы лежат под `<root>/<run_id>/<path>`. Тот же каталог сервер монтирует в
//! контейнер запуска (`{run_files_dir}/{run_uuid}` → `QFLOW_RUN_DIR`), поэтому
//! запись делает сам контейнер; здесь — только чтение/перечисление. Пути
//! санитизируются: абсолютные и с компонентами `..` отвергаются (обход каталога).

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::RunFileStore;
use std::path::{Component, Path, PathBuf};
use tokio::fs;

/// ФС-хранилище файлов вывода запусков под корневым каталогом.
pub struct FsRunFileStore {
    root: PathBuf,
}

impl FsRunFileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Каталог конкретного запуска: `<root>/<run_uuid>`.
    fn run_dir(&self, run_uuid: &str) -> PathBuf {
        self.root.join(run_uuid)
    }

    /// Разрешает относительный `path` внутри каталога запуска, отвергая выход за
    /// его пределы (абсолютные пути, `..`, корневой префикс).
    fn safe_path(&self, run_uuid: &str, path: &str) -> Result<PathBuf, AppError> {
        let rel = Path::new(path);
        let safe = rel.components().all(|c| matches!(c, Component::Normal(_)));
        if !safe || path.is_empty() {
            return Err(AppError::NotFound(format!("файл запуска {path}")));
        }
        Ok(self.run_dir(run_uuid).join(rel))
    }
}

#[async_trait]
impl RunFileStore for FsRunFileStore {
    async fn read(&self, run_uuid: &str, path: &str) -> Result<Option<Vec<u8>>, AppError> {
        let full = self.safe_path(run_uuid, path)?;
        match fs::read(&full).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(AppError::Port(e.to_string())),
        }
    }

    async fn list(&self, run_uuid: &str) -> Result<Vec<String>, AppError> {
        let base = self.run_dir(run_uuid);
        let mut out = Vec::new();
        let mut stack = vec![base.clone()];
        while let Some(dir) = stack.pop() {
            let mut entries = match fs::read_dir(&dir).await {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(AppError::Port(e.to_string())),
            };
            while let Some(entry) = entries
                .next_entry()
                .await
                .map_err(|e| AppError::Port(e.to_string()))?
            {
                let path = entry.path();
                let ft = entry
                    .file_type()
                    .await
                    .map_err(|e| AppError::Port(e.to_string()))?;
                if ft.is_dir() {
                    stack.push(path);
                } else if let Ok(rel) = path.strip_prefix(&base) {
                    out.push(rel.to_string_lossy().into_owned());
                }
            }
        }
        out.sort();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_written_file_and_none_for_missing() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsRunFileStore::new(dir.path());
        // Эмулируем запись контейнером через смонтированный каталог.
        let run_dir = dir.path().join("run-uuid-a");
        fs::create_dir_all(&run_dir).await.unwrap();
        fs::write(run_dir.join("signals.ndjson"), b"line\n")
            .await
            .unwrap();

        assert_eq!(
            store.read("run-uuid-a", "signals.ndjson").await.unwrap(),
            Some(b"line\n".to_vec())
        );
        assert_eq!(store.read("run-uuid-a", "missing").await.unwrap(), None);
        // Чужой запуск каталога не имеет.
        assert_eq!(
            store.read("run-uuid-b", "signals.ndjson").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn lists_files_recursively_relative() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsRunFileStore::new(dir.path());
        let run_dir = dir.path().join("u1");
        fs::create_dir_all(run_dir.join("sub")).await.unwrap();
        fs::write(run_dir.join("a.txt"), b"a").await.unwrap();
        fs::write(run_dir.join("sub/b.txt"), b"b").await.unwrap();

        let got = store.list("u1").await.unwrap();
        assert_eq!(got, vec!["a.txt".to_string(), "sub/b.txt".to_string()]);
        // Несуществующий каталог запуска — пустой список, не ошибка.
        assert!(store.list("u99").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn rejects_traversal_and_absolute() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsRunFileStore::new(dir.path());
        assert!(matches!(
            store.read("u1", "../escape").await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            store.read("u1", "/etc/passwd").await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            store.read("u1", "a/../../b").await,
            Err(AppError::NotFound(_))
        ));
    }
}
