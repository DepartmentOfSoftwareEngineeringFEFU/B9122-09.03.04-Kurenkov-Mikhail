//! Чтение файлов вывода запуска (`GET /runs/{id}/file/{path}`).
//!
//! Запись делает сам контейнер через смонтированный каталог `QFLOW_RUN_DIR`
//! (см. [`crate::runs::ResolveRunExecution`]); сервер лишь раздаёт уже записанные
//! файлы только на чтение через порт [`RunFileStore`](crate::ports::RunFileStore).

use crate::error::AppError;
use crate::ports::RunFileStore;
use std::sync::Arc;

/// Выдаёт содержимое файла каталога вывода запуска.
pub struct ReadRunFile {
    files: Arc<dyn RunFileStore>,
}

impl ReadRunFile {
    pub fn new(files: Arc<dyn RunFileStore>) -> Self {
        Self { files }
    }
    /// Содержимое `path` (или `None`, если файла нет). Каталог запуска адресуется
    /// глобальным uuid. Защита от обхода каталога — на стороне адаптера (отказ
    /// для абсолютных путей и компонентов `..`).
    pub async fn execute(&self, run_uuid: &str, path: &str) -> Result<Option<Vec<u8>>, AppError> {
        self.files.read(run_uuid, path).await
    }
}

/// Перечисляет файлы каталога вывода запуска (для навигации/диагностики).
pub struct ListRunFiles {
    files: Arc<dyn RunFileStore>,
}

impl ListRunFiles {
    pub fn new(files: Arc<dyn RunFileStore>) -> Self {
        Self { files }
    }
    pub async fn execute(&self, run_uuid: &str) -> Result<Vec<String>, AppError> {
        self.files.list(run_uuid).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    /// In-memory адаптер: проверяет use-case'ы и контракт санитизации путей без ФС.
    #[derive(Default)]
    struct InMemoryRunFiles {
        // Ключ — (run_uuid, относительный путь), значение — содержимое.
        files: Mutex<BTreeMap<(String, String), Vec<u8>>>,
    }

    impl InMemoryRunFiles {
        fn put(&self, run: &str, path: &str, bytes: &[u8]) {
            self.files
                .lock()
                .unwrap()
                .insert((run.to_string(), path.to_string()), bytes.to_vec());
        }
    }

    /// Отклоняет абсолютные пути и компоненты `..` — тот же контракт, что у ФС-адаптера.
    fn reject_unsafe(path: &str) -> Result<(), AppError> {
        let unsafe_path = path.starts_with('/')
            || std::path::Path::new(path).components().any(|c| {
                matches!(
                    c,
                    std::path::Component::ParentDir | std::path::Component::RootDir
                )
            });
        if unsafe_path {
            return Err(AppError::NotFound(format!("файл запуска {path}")));
        }
        Ok(())
    }

    #[async_trait]
    impl RunFileStore for InMemoryRunFiles {
        async fn read(&self, run_uuid: &str, path: &str) -> Result<Option<Vec<u8>>, AppError> {
            reject_unsafe(path)?;
            Ok(self
                .files
                .lock()
                .unwrap()
                .get(&(run_uuid.to_string(), path.to_string()))
                .cloned())
        }
        async fn list(&self, run_uuid: &str) -> Result<Vec<String>, AppError> {
            let files = self.files.lock().unwrap();
            Ok(files
                .keys()
                .filter(|(r, _)| r == run_uuid)
                .map(|(_, p)| p.clone())
                .collect())
        }
    }

    fn block<F: std::future::Future>(f: F) -> F::Output {
        pollster::block_on(f)
    }

    #[test]
    fn read_returns_stored_bytes_and_none_for_missing() {
        block(async {
            let store = Arc::new(InMemoryRunFiles::default());
            store.put("u7", "signals.ndjson", b"{\"side\":\"buy\"}\n");
            let uc = ReadRunFile::new(store);
            assert_eq!(
                uc.execute("u7", "signals.ndjson").await.unwrap(),
                Some(b"{\"side\":\"buy\"}\n".to_vec())
            );
            assert_eq!(uc.execute("u7", "missing").await.unwrap(), None);
            // Файл другого запуска не виден.
            assert_eq!(uc.execute("u8", "signals.ndjson").await.unwrap(), None);
        });
    }

    #[test]
    fn list_returns_only_this_runs_files() {
        block(async {
            let store = Arc::new(InMemoryRunFiles::default());
            store.put("u1", "a.txt", b"a");
            store.put("u1", "b.txt", b"b");
            store.put("u2", "c.txt", b"c");
            let uc = ListRunFiles::new(store);
            let mut got = uc.execute("u1").await.unwrap();
            got.sort();
            assert_eq!(got, vec!["a.txt".to_string(), "b.txt".to_string()]);
        });
    }

    #[test]
    fn rejects_path_traversal() {
        block(async {
            let store = Arc::new(InMemoryRunFiles::default());
            let uc = ReadRunFile::new(store);
            assert!(matches!(
                uc.execute("u1", "../secret").await,
                Err(AppError::NotFound(_))
            ));
            assert!(matches!(
                uc.execute("u1", "/etc/passwd").await,
                Err(AppError::NotFound(_))
            ));
        });
    }
}
