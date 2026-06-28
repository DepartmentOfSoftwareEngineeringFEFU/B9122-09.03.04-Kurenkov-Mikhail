-- M4 — задачи: конфигурация qflow.yaml, привязанная к проекту и коммиту.
-- Глобальные build/run и профильные build/run хранятся как JSON (map/list-поля),
-- параметры, монтирования и окно — нормализованными строками.

CREATE TABLE tasks (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id  INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    description TEXT,
    repo_id     INTEGER NOT NULL,
    commit_hash TEXT NOT NULL,
    build_json  TEXT NOT NULL,
    run_json    TEXT NOT NULL,
    UNIQUE (project_id, name)
);

CREATE TABLE parameter_specs (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id      INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    description  TEXT,
    ptype        TEXT NOT NULL,
    min_value    REAL,
    max_value    REAL,
    default_json TEXT
);

CREATE TABLE profiles (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id    INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    build_json TEXT NOT NULL,
    run_json   TEXT NOT NULL
);

CREATE TABLE mounts (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    profile_id INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    source     TEXT NOT NULL,
    target     TEXT NOT NULL
);

CREATE TABLE window_configs (
    task_id INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    url     TEXT NOT NULL,
    element TEXT NOT NULL
);
