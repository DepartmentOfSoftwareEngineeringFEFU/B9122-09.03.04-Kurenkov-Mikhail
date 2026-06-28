// Мелкие форматтеры для отображения машинных данных.

/** Эпоха (секунды) → локальная отметка времени; null/0 → «—». */
export function formatTs(epoch: number | null | undefined): string {
  if (!epoch) return "—";
  return new Date(epoch * 1000).toLocaleString();
}

/** Короткий хеш/коммит: первые 10 символов. */
export function shortHash(hash: string | null | undefined): string {
  if (!hash) return "—";
  return hash.length > 10 ? hash.slice(0, 10) : hash;
}
