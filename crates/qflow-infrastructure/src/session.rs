//! Реестр активных WS-сессий репозиториев и корреляция запрос/ответ.
//!
//! Сервер инициирует запросы к подключённому CLI: [`SessionHandle::request`]
//! шлёт [`SessionServerMsg::Request`] в сокет (через канал записи) и ждёт
//! [`SessionClientMsg::Response`], который доставляет [`SessionHandle::resolve`].

use qflow_api_types::{GatewayOp, GatewayResult, SessionServerMsg};
use qflow_application::error::AppError;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Дескриптор одной активной сессии репозитория.
pub struct SessionHandle {
    to_client: mpsc::UnboundedSender<SessionServerMsg>,
    pending: Mutex<HashMap<u64, oneshot::Sender<GatewayResult>>>,
    next_id: AtomicU64,
    allowed_paths: Mutex<Vec<String>>,
}

impl SessionHandle {
    /// Заменяет множество путей, разрешённых серверу для запроса.
    pub fn set_paths(&self, paths: Vec<String>) {
        *self.allowed_paths.lock().unwrap() = paths;
    }

    /// Путь разрешён, если пустой список (нет ограничения) или есть префикс.
    pub fn path_allowed(&self, path: &str) -> bool {
        let paths = self.allowed_paths.lock().unwrap();
        paths.is_empty()
            || paths
                .iter()
                .any(|p| path == p || path.starts_with(&format!("{p}/")))
    }

    /// Доставляет ответ ожидающему запросу.
    pub fn resolve(&self, request_id: u64, result: GatewayResult) {
        if let Some(tx) = self.pending.lock().unwrap().remove(&request_id) {
            let _ = tx.send(result);
        }
    }

    /// Шлёт операцию в CLI и ждёт ответ (с таймаутом).
    pub async fn request(&self, op: GatewayOp) -> Result<GatewayResult, AppError> {
        let request_id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(request_id, tx);
        self.to_client
            .send(SessionServerMsg::Request { request_id, op })
            .map_err(|_| AppError::Port("сессия репозитория закрыта".into()))?;
        match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(_)) => Err(AppError::Port("сессия прервана до ответа".into())),
            Err(_) => {
                self.pending.lock().unwrap().remove(&request_id);
                Err(AppError::Port("таймаут ответа сессии".into()))
            }
        }
    }
}

/// Реестр активных сессий: `repo_id -> SessionHandle`.
#[derive(Default)]
pub struct SessionRegistry {
    sessions: Mutex<HashMap<i64, Arc<SessionHandle>>>,
}

impl SessionRegistry {
    /// Регистрирует сессию; возвращает дескриптор и приёмник сообщений для сокета.
    pub fn register(
        &self,
        repo_id: i64,
    ) -> (
        Arc<SessionHandle>,
        mpsc::UnboundedReceiver<SessionServerMsg>,
    ) {
        let (to_client, rx) = mpsc::unbounded_channel();
        let handle = Arc::new(SessionHandle {
            to_client,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            allowed_paths: Mutex::new(Vec::new()),
        });
        self.sessions
            .lock()
            .unwrap()
            .insert(repo_id, handle.clone());
        (handle, rx)
    }

    /// Удаляет сессию (по закрытии сокета).
    pub fn remove(&self, repo_id: i64) {
        self.sessions.lock().unwrap().remove(&repo_id);
    }

    /// Возвращает активную сессию репозитория.
    pub fn get(&self, repo_id: i64) -> Option<Arc<SessionHandle>> {
        self.sessions.lock().unwrap().get(&repo_id).cloned()
    }
}
