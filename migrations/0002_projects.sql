-- M2 — проекты: пространства имён с глобально уникальным именем.

CREATE TABLE projects (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE
);
