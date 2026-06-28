-- M7 — исполнение запусков.
-- Запуск фиксирует контекст исполнения: образ, профиль, коммит, признаки
-- грязного дерева/воспроизводимости, валидированные параметры (JSON, как
-- images.build_args) и журнал исполнения. Run-задание привязывается к запуску
-- через jobs.run_id. Временны́е метки — epoch-секунды (INTEGER).

CREATE TABLE runs (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id          INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    image_id         INTEGER,
    profile_name     TEXT NOT NULL,
    commit_hash      TEXT NOT NULL,
    is_dirty         INTEGER NOT NULL,
    is_reproducible  INTEGER NOT NULL,
    initiator_run_id INTEGER,                 -- конвейеры (M8), в M7 всегда NULL
    status           TEXT NOT NULL,
    parameters       TEXT NOT NULL,           -- JSON {name: {type, value}}
    labels           TEXT NOT NULL,           -- JSON-массив требуемых меток
    logs             TEXT NOT NULL DEFAULT '',-- журнал исполнения (строки через \n)
    started_at       INTEGER,
    finished_at      INTEGER
);

-- run_id — ссылка без FK (как node_id/image_id в jobs): задание переживает run.
ALTER TABLE jobs ADD COLUMN run_id INTEGER;
