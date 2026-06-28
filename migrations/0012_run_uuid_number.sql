-- M7+ — два идентификатора запуска поверх внутреннего автоинкремента runs.id:
--   * uuid            — глобальный идентификатор (UUID v4), устойчивая внешняя ссылка;
--   * task_run_number — порядковый номер запуска В ПРЕДЕЛАХ задачи (1, 2, 3 …),
--                       отображаемый пользователю вместо сквозного runs.id.
-- runs.id остаётся внутренним PK и ключом маршрутизации/связей (jobs.run_id,
-- run_outputs/run_inputs, initiator_run_id, контейнеры, каталоги вывода) — не трогаем.

ALTER TABLE runs ADD COLUMN uuid TEXT;
ALTER TABLE runs ADD COLUMN task_run_number INTEGER;

-- Бэкофилл существующих строк.
-- Порядковый номер — позиция запуска среди запусков своей задачи по возрастанию id.
UPDATE runs SET task_run_number = (
    SELECT COUNT(*) FROM runs AS r2
    WHERE r2.task_id = runs.task_id AND r2.id <= runs.id
);

-- UUID v4 из 16 случайных байт (вариант '8'..'b', версия '4').
UPDATE runs SET uuid = (
    WITH h(x) AS (SELECT lower(hex(randomblob(16))))
    SELECT substr(x, 1, 8) || '-' || substr(x, 9, 4) || '-4' || substr(x, 14, 3)
        || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(x, 18, 3)
        || '-' || substr(x, 21, 12)
    FROM h
)
WHERE uuid IS NULL;

CREATE UNIQUE INDEX idx_runs_uuid ON runs(uuid);
CREATE UNIQUE INDEX idx_runs_task_number ON runs(task_id, task_run_number);
