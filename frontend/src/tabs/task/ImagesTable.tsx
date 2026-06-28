import type { ImageResponse } from "../../api/types";
import { StatusBadge } from "../../components/status-badge/StatusBadge";
import { Badge } from "../../components/ui/badge";
import { EmptyState } from "../../components/widgets/EmptyState";
import { shortHash } from "../../lib/format";

interface ImagesTableProps {
  images: ImageResponse[];
  onSelect: (id: number) => void;
  onDelete: (id: number) => void;
}

/** Таблица образов задачи: статус, профиль, короткий хеш коммита, алиасы. */
export function ImagesTable({ images, onSelect, onDelete }: ImagesTableProps) {
  if (images.length === 0) return <EmptyState text="образов нет" />;
  return (
    <div className="panel divide-y divide-line">
      {images.map((img) => (
        <div
          key={img.id}
          className="flex items-center transition-colors hover:bg-bg-hover"
        >
          <button
            type="button"
            className="flex flex-1 items-center justify-between gap-3 px-4 py-2.5 text-left"
            onClick={() => onSelect(img.id)}
          >
            <span className="flex items-center gap-3">
              <Badge variant="outline">#{img.task_image_number}</Badge>
              <span className="font-mono text-xs text-ink-dim">
                {img.profile}
              </span>
              <span className="font-mono text-[11px] text-ink-faint">
                {shortHash(img.commit)}
              </span>
              {img.aliases.map((a) => (
                <Badge key={a} variant="secondary">
                  {a}
                </Badge>
              ))}
            </span>
            <StatusBadge status={img.status} />
          </button>
          <button
            type="button"
            aria-label={`удалить образ #${img.task_image_number}`}
            className="px-3 py-2.5 text-ink-faint hover:text-signal"
            onClick={() => onDelete(img.id)}
          >
            ✕
          </button>
        </div>
      ))}
    </div>
  );
}
