import { useEffect, useState } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { ImageResponse } from "../../api/types";
import { useEventTopic } from "../../realtime/context";
import { useAutoScroll } from "../../lib/useAutoScroll";
import { formatTs, shortHash } from "../../lib/format";
import { StatusBadge } from "../../components/status-badge/StatusBadge";
import { Badge } from "../../components/ui/badge";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { Kv } from "../../components/widgets/Kv";
import { LoadingState } from "../../components/widgets/LoadingState";
import { Section } from "../../components/widgets/Section";

interface ImageTabProps {
  entityId: number;
}

/** Вкладка образа: контекст, алиасы и лог сборки. Живые обновления через WS. */
export function ImageTab({ entityId }: ImageTabProps) {
  const [image, setImage] = useState<ImageResponse | null>(null);
  const [logs, setLogs] = useState<string[]>([]);
  const [newAlias, setNewAlias] = useState("");
  const [error, setError] = useState("");
  const logRef = useAutoScroll<HTMLPreElement, string[]>(logs);

  async function cancelBuild(): Promise<void> {
    setError("");
    try {
      await api.cancelImageBuild(entityId);
      setImage(await api.getImage(entityId));
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Ошибка управления");
    }
  }

  async function addAlias(): Promise<void> {
    const name = newAlias.trim();
    if (!name) return;
    await api.createImageAlias(entityId, name);
    setNewAlias("");
    setImage(await api.getImage(entityId));
  }

  async function removeAlias(name: string): Promise<void> {
    await api.deleteImageAlias(entityId, name);
    setImage(await api.getImage(entityId));
  }

  useEffect(() => {
    setImage(null);
    setLogs([]);
    void (async () => {
      const img = await api.getImage(entityId);
      setImage(img);
      try {
        const l = await api.getImageLogs(entityId);
        setLogs(l.lines);
      } catch {
        // временная ошибка — журнал оставляем прежним
      }
    })();
  }, [entityId]);

  useEventTopic(`image/${entityId}`, (event) => {
    if (event.kind === "ImageChanged" && event.image.id === entityId) {
      setImage(event.image);
    } else if (event.kind === "ImageLogs" && event.image_id === entityId) {
      setLogs((prev) => [...prev, ...event.lines]);
    }
  });

  if (image === null) {
    return (
      <div className="animate-rise-in p-4">
        <LoadingState />
      </div>
    );
  }

  const canCancel = image.status === "pending" || image.status === "building";

  return (
    <div className="animate-rise-in p-4">
      <div className="mb-6 flex items-center justify-between gap-3">
        <h1 className="font-display text-2xl italic text-ink">
          образ #{image.task_image_number}
        </h1>
        <button
          type="button"
          className="btn btn-danger"
          disabled={!canCancel}
          onClick={() => void cancelBuild()}
        >
          Stop
        </button>
      </div>
      <ErrorLine message={error} />
      <Section title="Контекст">
        <div className="panel p-4">
          <Kv label="статус" value={<StatusBadge status={image.status} />} />
          <Kv label="профиль" value={image.profile} />
          <Kv label="коммит" value={shortHash(image.commit)} />
          <Kv
            label="алиасы"
            value={
              <span className="flex flex-wrap items-center gap-1.5">
                {image.aliases.map((a) => (
                  <Badge key={a} variant="secondary">
                    {a}
                    <button
                      type="button"
                      aria-label={`удалить алиас ${a}`}
                      className="ml-1 text-ink-faint hover:text-signal"
                      onClick={() => void removeAlias(a)}
                    >
                      ✕
                    </button>
                  </Badge>
                ))}
                <input
                  aria-label="новый алиас"
                  value={newAlias}
                  onChange={(e) => setNewAlias(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void addAlias();
                  }}
                  placeholder="алиас…"
                  className="w-24 rounded border border-line bg-bg-inset px-1.5 py-0.5 text-xs text-ink"
                />
                <button
                  type="button"
                  className="rounded border border-line px-1.5 py-0.5 text-xs text-ink-dim hover:text-signal"
                  onClick={() => void addAlias()}
                >
                  + алиас
                </button>
              </span>
            }
          />
          <Kv label="старт" value={formatTs(image.started_at)} />
          <Kv label="финиш" value={formatTs(image.finished_at)} />
        </div>
      </Section>
      <Section title="Лог сборки">
        <pre
          ref={logRef}
          className="max-h-[28rem] overflow-auto rounded border border-line bg-bg-inset p-4 font-mono text-xs leading-relaxed text-ink-dim"
        >
          {logs.length ? logs.join("\n") : "журнал пуст…"}
        </pre>
      </Section>
    </div>
  );
}
