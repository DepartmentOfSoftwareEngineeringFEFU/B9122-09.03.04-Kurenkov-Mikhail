-- Выходные версии артефактов запуска (конвейеры/SDK, M8): связь «запуск → версия».
-- Привязка кода задачи к произведённым им версиям (глава3 §3.7.4).
CREATE TABLE run_outputs (
    run_id     INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    version_id INTEGER NOT NULL REFERENCES artifact_versions(id) ON DELETE CASCADE,
    PRIMARY KEY (run_id, version_id)
);
