//! Подключение к SQLite и применение миграций.

use qflow_application::error::AppError;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions};
use std::str::FromStr;
use std::time::Duration;

/// Открывает пул соединений к SQLite и применяет миграции из `migrations/`.
///
/// `database_url` — строка вида `sqlite:/path/to.db` или `sqlite::memory:`.
pub async fn connect(database_url: &str) -> Result<SqlitePool, AppError> {
    let options = SqliteConnectOptions::from_str(database_url)
        .map_err(|e| AppError::Port(e.to_string()))?
        .create_if_missing(true)
        // Явно включаем внешние ключи: каскадное удаление дочерних сущностей
        // проекта (задачи/артефакты/…) опирается на FK `ON DELETE CASCADE`.
        .foreign_keys(true)
        // WAL + ожидание блокировки: узел опрашивает очередь, планировщик
        // возвращает задания, пользователь создаёт запуски — все пишут в одну БД.
        // Без этого конкурентные записи падают с `database is locked`.
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .connect_with(options)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Row;

    #[tokio::test]
    async fn enables_wal_for_concurrent_writers() {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/c.db", dir.path().display());
        let pool = connect(&url).await.unwrap();
        let mode: String = sqlx::query("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get(0);
        assert_eq!(mode.to_lowercase(), "wal");
    }
}
