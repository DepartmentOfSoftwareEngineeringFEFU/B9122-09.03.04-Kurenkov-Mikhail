-- Два идентификатора образа поверх внутреннего автоинкремента images.id
-- (как у runs, см. 0012):
--   * uuid              — глобальный идентификатор (UUID v4);
--   * task_image_number — порядковый номер образа В ПРЕДЕЛАХ задачи (отображаемый).
-- images.id остаётся внутренним PK/ключом связей — не трогаем.

ALTER TABLE images ADD COLUMN uuid TEXT;
ALTER TABLE images ADD COLUMN task_image_number INTEGER;

UPDATE images SET task_image_number = (
    SELECT COUNT(*) FROM images AS i2
    WHERE i2.task_id = images.task_id AND i2.id <= images.id
);

UPDATE images SET uuid = (
    WITH h(x) AS (SELECT lower(hex(randomblob(16))))
    SELECT substr(x, 1, 8) || '-' || substr(x, 9, 4) || '-4' || substr(x, 14, 3)
        || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(x, 18, 3)
        || '-' || substr(x, 21, 12)
    FROM h
)
WHERE uuid IS NULL;

CREATE UNIQUE INDEX idx_images_uuid ON images(uuid);
CREATE UNIQUE INDEX idx_images_task_number ON images(task_id, task_image_number);
