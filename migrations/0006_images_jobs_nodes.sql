-- M6 — сборка образов, очередь заданий и реестр узлов.
-- Образ идентифицируется ключом переиспользования (context_hash) в пределах
-- (task, profile) и ссылкой в реестре (image_ref). Сборочные входы (Containerfile
-- + build-args) сохраняются, чтобы узел мог собрать образ по заданию. Очередь
-- заданий персистентна; узлы забирают задания опросом (claim). Метки узлов и
-- заданий хранятся как JSON-массивы; временны́е метки — epoch-секунды (INTEGER).

CREATE TABLE images (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id       INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    profile_name  TEXT NOT NULL,
    context_hash  TEXT NOT NULL,
    image_ref     TEXT,
    commit_hash   TEXT NOT NULL,
    status        TEXT NOT NULL,
    containerfile TEXT NOT NULL,
    build_args    TEXT NOT NULL,           -- JSON-объект build-args
    started_at    INTEGER,
    finished_at   INTEGER,
    UNIQUE (task_id, profile_name, context_hash)
);

CREATE TABLE image_aliases (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id   INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    name      TEXT NOT NULL,
    image_id  INTEGER NOT NULL REFERENCES images(id) ON DELETE CASCADE,
    is_system INTEGER NOT NULL,
    UNIQUE (task_id, name)
);

CREATE TABLE nodes (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    name           TEXT NOT NULL UNIQUE,
    labels         TEXT NOT NULL,          -- JSON-массив меток
    last_heartbeat INTEGER NOT NULL
);

-- node_id/image_id — ссылки без FK-ограничений (прототип): задание переживает
-- удаление узла, а очередь не зависит от порядка создания образов в тестах.
CREATE TABLE jobs (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    type       TEXT NOT NULL,
    status     TEXT NOT NULL,
    node_id    INTEGER,
    image_id   INTEGER,
    labels     TEXT NOT NULL,              -- JSON-массив требуемых меток
    created_at INTEGER NOT NULL
);
