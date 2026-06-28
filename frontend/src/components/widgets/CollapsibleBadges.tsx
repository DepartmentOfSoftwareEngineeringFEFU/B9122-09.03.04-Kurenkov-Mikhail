import { useState, type ReactNode } from "react";

interface CollapsibleBadgesProps {
  label: string;
  count: number;
  children: ReactNode;
}

/**
 * Строка карточки контекста со сворачиваемым списком бейджей: по умолчанию
 * свёрнута и показывает только счётчик, разворачивается по клику. Нужна для
 * компактного показа потенциально длинных списков (входы/выходы запуска).
 */
export function CollapsibleBadges({ label, count, children }: CollapsibleBadgesProps) {
  const [open, setOpen] = useState(false);
  return (
    <div className="flex items-baseline gap-3 border-b border-line py-1.5 last:border-0">
      <button
        type="button"
        aria-label={label}
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="w-40 shrink-0 text-left font-mono text-[11px] uppercase tracking-wider text-ink-faint hover:text-ink"
      >
        {label}{" "}
        <span className="text-ink-dim">
          ({count}) {open ? "▾" : "▸"}
        </span>
      </button>
      {open && <span className="flex flex-wrap gap-1.5">{children}</span>}
    </div>
  );
}
