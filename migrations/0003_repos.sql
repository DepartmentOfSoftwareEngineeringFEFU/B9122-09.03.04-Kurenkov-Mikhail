-- M3 — подключённые репозитории пользователя.

CREATE TABLE repos (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id        INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name           TEXT NOT NULL,
    root_path      TEXT NOT NULL,
    current_commit TEXT NOT NULL,
    status         TEXT NOT NULL,
    UNIQUE (user_id, name),
    UNIQUE (user_id, root_path)
);
