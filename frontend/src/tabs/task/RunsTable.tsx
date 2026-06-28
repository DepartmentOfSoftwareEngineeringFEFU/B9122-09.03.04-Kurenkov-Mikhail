import type { RunView } from "../../api/types";
import { StatusBadge } from "../../components/status-badge/StatusBadge";
import { Badge } from "../../components/ui/badge";
import { EmptyState } from "../../components/widgets/EmptyState";
import { formatTs } from "../../lib/format";

interface RunsTableProps {
  runs: RunView[];
  onSelect: (id: number) => void;
}

/** Таблица запусков задачи: статус, профиль, время старта. */
export function RunsTable({ runs, onSelect }: RunsTableProps) {
  if (runs.length === 0) return <EmptyState text="запусков нет" />;
  return (
    <div className="panel divide-y divide-line">
      {runs.map((run) => (
        <button
          key={run.id}
          type="button"
          className="flex w-full items-center justify-between gap-3 px-4 py-2.5 text-left transition-colors hover:bg-bg-hover"
          onClick={() => onSelect(run.id)}
        >
          <span className="flex items-center gap-3">
            <Badge variant="outline">#{run.task_run_number}</Badge>
            <span className="font-mono text-xs text-ink-dim">{run.profile}</span>
            <span className="font-mono text-[11px] text-ink-faint">{formatTs(run.started_at)}</span>
          </span>
          <StatusBadge status={run.status} />
        </button>
      ))}
    </div>
  );
}
