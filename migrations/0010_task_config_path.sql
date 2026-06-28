-- Стадия 7 — путь файла `qflow.yaml` задачи (отн. корня репозитория), как
-- передан при регистрации. Используется для повторного чтения актуального
-- конфига при открытии задачи (GetTask).

ALTER TABLE tasks ADD COLUMN config_path TEXT NOT NULL DEFAULT 'qflow.yaml';
