import type { QflowSdk } from "@qflow/sdk";

/**
 * Загружает NDJSON-файл из каталога вывода запуска и возвращает массив
 * распарсенных объектов (пропускает пустые строки).
 *
 * Возвращает [] если файл не найден или запуск ещё не создал его.
 */
export async function loadRunNdjson<T>(
  sdk: QflowSdk,
  path: string,
  runId?: number,
): Promise<T[]> {
  const res = await sdk.runFile(path, runId);
  if (!res.ok) return [];
  const text = await res.text();
  return text
    .split("\n")
    .filter((l) => l.trim().length > 0)
    .map((l) => JSON.parse(l) as T);
}

/**
 * Загружает JSON-файл из каталога вывода запуска.
 *
 * Возвращает null если файл не найден.
 */
export async function loadRunJson<T>(
  sdk: QflowSdk,
  path: string,
  runId?: number,
): Promise<T | null> {
  const res = await sdk.runFile(path, runId);
  if (!res.ok) return null;
  return (await res.json()) as T;
}
