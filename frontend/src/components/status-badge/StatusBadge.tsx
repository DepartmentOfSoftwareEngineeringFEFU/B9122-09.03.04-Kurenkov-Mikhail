import { cn } from "@/lib/utils";
import { statusMeta } from "./statusMeta";

/// Бейдж статуса: цветная точка + моноширинная метка. Точка пульсирует на
/// «живых» статусах (running/building/scheduling).
export function StatusBadge({ status }: { status: string }) {
  const meta = statusMeta(status);
  return (
    <span
      className={cn("inline-flex items-center gap-1.5 font-mono text-[11px] uppercase tracking-wider", meta.color)}
      data-status={status}
    >
      <span
        data-testid="status-dot"
        className={cn("h-1.5 w-1.5 rounded-full bg-current", meta.pulse && "animate-pulse-dot")}
      />
      {status || "—"}
    </span>
  );
}
