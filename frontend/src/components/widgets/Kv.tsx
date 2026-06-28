import type { ReactNode } from "react";

/** Строка ключ→значение в карточке контекста. */
export function Kv({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="flex items-baseline gap-3 border-b border-line py-1.5 last:border-0">
      <span className="w-40 shrink-0 font-mono text-[11px] uppercase tracking-wider text-ink-faint">{label}</span>
      <span className="font-mono text-xs text-ink">{value}</span>
    </div>
  );
}
