-- M5 — артефакты, версии, контентно-адресуемое хранилище.
-- Крупное содержимое лежит в ФС-CAS; здесь — метаданные: артефакты, объекты
-- (хеш→размер), версии (непрерывная нумерация в пределах артефакта), манифесты
-- (путь→хеш), метаданные версий и алиасы (системный `latest` + пользовательские).

CREATE TABLE artifacts (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    UNIQUE (project_id, name)
);

CREATE TABLE blobs (
    hash TEXT PRIMARY KEY,
    size INTEGER NOT NULL
);

CREATE TABLE artifact_versions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    artifact_id INTEGER NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    number      INTEGER NOT NULL,
    created_at  TEXT NOT NULL,
    UNIQUE (artifact_id, number)
);

CREATE TABLE manifest_entries (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    version_id INTEGER NOT NULL REFERENCES artifact_versions(id) ON DELETE CASCADE,
    path       TEXT NOT NULL,
    blob_hash  TEXT NOT NULL REFERENCES blobs(hash),
    size       INTEGER NOT NULL
);

CREATE TABLE version_metadata (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    version_id INTEGER NOT NULL REFERENCES artifact_versions(id) ON DELETE CASCADE,
    key        TEXT NOT NULL,
    value      TEXT NOT NULL
);

CREATE TABLE version_aliases (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    artifact_id INTEGER NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    version_id  INTEGER NOT NULL REFERENCES artifact_versions(id) ON DELETE CASCADE,
    is_system   INTEGER NOT NULL,
    UNIQUE (artifact_id, name)
);
