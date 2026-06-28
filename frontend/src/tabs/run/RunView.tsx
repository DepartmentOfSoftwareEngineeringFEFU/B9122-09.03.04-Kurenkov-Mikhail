import { useCallback, useEffect, useState } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { ImageResponse, RunView as RunViewDto, TaskResponse } from "../../api/types";
import type { Tab, useTabsStore } from "../../store/tabs";
import { isTerminal } from "../../lib/poll";
import { useAutoScroll } from "../../lib/useAutoScroll";
import { useEventTopic } from "../../realtime/context";
import { formatTs, shortHash } from "../../lib/format";
import { StatusBadge } from "../../components/status-badge/StatusBadge";
import { Badge } from "../../components/ui/badge";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { EmptyState } from "../../components/widgets/EmptyState";
import { CollapsibleBadges } from "../../components/widgets/CollapsibleBadges";
import { Kv } from "../../components/widgets/Kv";
import { LoadingState } from "../../components/widgets/LoadingState";
import { Section } from "../../components/widgets/Section";
import { TaskWindowHost } from "../../windows/TaskWindowHost";

interface RunViewProps {
  tab: Tab;
  entityId: number;
  useStore: typeof useTabsStore;
}

type ControlAction = "stop" | "pause" | "resume" | "restart" | "delete";

/** Вкладка запуска: контекст, параметры, контролы и журнал с опросом. */
export function RunView({ tab, entityId, useStore }: RunViewProps) {
  const { pushView, closeTab } = useStore();
  const [run, setRun] = useState<RunViewDto | null>(null);
  const [task, setTask] = useState<TaskResponse | null>(null);
  const [image, setImage] = useState<ImageResponse | null>(null);
  const [logs, setLogs] = useState<string[]>([]);
  const [error, setError] = useState("");
  // Баннер «образ собирается» можно закрыть вручную; сбрасывается при смене запуска.
  const [buildBannerClosed, setBuildBannerClosed] = useState(false);
  const logRef = useAutoScroll<HTMLPreElement, string[]>(logs);

  const fetchRunState = useCallback(async (): Promise<void> => {
    const r = await api.getRun(entityId);
    setRun(r);
    try {
      const l = await api.getRunLogs(entityId);
      setLogs(l.lines);
    } catch {
      // временная ошибка — журнал оставляем прежним
    }
  }, [entityId]);

  useEffect(() => {
    setRun(null);
    setTask(null);
    setImage(null);
    setLogs([]);
    setError("");
    setBuildBannerClosed(false);
    void fetchRunState();
  }, [entityId, fetchRunState]);

  /// Живые обновления статуса и журнала по WS-топику запуска.
  useEventTopic(`run/${entityId}`, (event) => {
    if (event.kind === "RunChanged" && event.run.id === entityId) {
      setRun(event.run);
    } else if (event.kind === "RunLogs" && event.run_id === entityId) {
      setLogs((prev) => [...prev, ...event.lines]);
    }
  });

  useEffect(() => {
    if (run === null) return;
    let cancelled = false;
    api
      .getTask(run.task_id)
      .then((t) => {
        if (!cancelled) setTask(t);
      })
      .catch(() => {
        // окно задачи — необязательное дополнение, ошибку не показываем
      });
    return () => {
      cancelled = true;
    };
  }, [run?.task_id]);

  // Образ ещё может собираться, когда запуск уже создан (#9): подтягиваем его статус.
  useEffect(() => {
    const imageId = run?.image_id;
    if (imageId == null) {
      setImage(null);
      return;
    }
    let cancelled = false;
    api
      .getImage(imageId)
      .then((img) => {
        if (!cancelled) setImage(img);
      })
      .catch(() => {
        // баннер сборки — необязательное дополнение, ошибку не показываем
      });
    return () => {
      cancelled = true;
    };
  }, [run?.image_id]);

  async function control(action: ControlAction): Promise<void> {
    setError("");
    try {
      if (action === "restart") {
        const next = await api.restartRun(entityId);
        const num = run?.task_run_number ?? entityId;
        pushView(tab.id, { kind: "run", entityId: next.id }, { kind: "run", id: entityId, title: `запуск #${num}` });
        return;
      }
      if (action === "delete") {
        if (!window.confirm(`Удалить запуск #${run?.task_run_number ?? entityId}?`)) return;
        await api.deleteRun(entityId);
        closeTab(tab.id);
        return;
      }
      if (action === "stop") await api.stopRun(entityId);
      else if (action === "pause") await api.pauseRun(entityId);
      else await api.resumeRun(entityId);

      await fetchRunState();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Ошибка управления");
    }
  }

  if (run === null) {
    return (
      <div className="animate-rise-in p-4">
        <ErrorLine message={error} />
        <LoadingState />
      </div>
    );
  }

  const active = !isTerminal(run.status);
  const paramKeys = Object.keys(run.parameters);

  return (
    <div className="animate-rise-in p-4">
      <div className="mb-6 flex items-center justify-between">
        <h1 className="font-display text-2xl italic text-ink">запуск #{run.task_run_number}</h1>
        <div className="flex gap-2">
          <button className="btn btn-danger" disabled={!active} onClick={() => void control("stop")}>
            Stop
          </button>
          <button className="btn" disabled={run.status !== "running"} onClick={() => void control("pause")}>
            Pause
          </button>
          <button className="btn" disabled={run.status !== "paused"} onClick={() => void control("resume")}>
            Resume
          </button>
          <button className="btn" disabled={active} onClick={() => void control("restart")}>
            Restart
          </button>
          <button className="btn btn-danger" onClick={() => void control("delete")}>
            Удалить
          </button>
        </div>
      </div>
      <ErrorLine message={error} />
      {image != null &&
        image.status !== "ready" &&
        active &&
        run.status !== "running" &&
        !buildBannerClosed && (
          <div className="mb-4 flex items-center justify-between gap-3 rounded border border-state-building/40 bg-state-building/10 px-4 py-2.5">
            <span className="text-sm text-ink-dim">
              образ собирается — запуск стартует, когда образ будет готов
            </span>
            <div className="flex items-center gap-2">
              <button
                type="button"
                className="btn"
                onClick={() => pushView(tab.id, { kind: "image", entityId: image.id }, { kind: "run", id: run.id, title: `запуск #${run.task_run_number}` })}
              >
                Открыть образ
              </button>
              <button
                type="button"
                aria-label="закрыть"
                className="px-2 text-lg leading-none text-ink-faint hover:text-signal"
                onClick={() => setBuildBannerClosed(true)}
              >
                ✕
              </button>
            </div>
          </div>
        )}
      {run.image_id == null && active && (
        <div className="mb-4 rounded border border-line bg-bg-inset px-4 py-2.5 text-sm text-ink-dim">
          ожидает сборки образа
        </div>
      )}
      <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
        <Section title="Контекст">
          <div className="panel p-4">
            <Kv label="статус" value={<StatusBadge status={run.status} />} />
            <Kv label="профиль" value={run.profile} />
            <Kv label="коммит" value={shortHash(run.commit)} />
            <Kv label="изменён" value={run.is_dirty ? "да" : "нет"} />
            <Kv label="воспроизводимый" value={run.is_reproducible ? "да" : "нет"} />
            <Kv label="образ" value={run.image_id != null ? <Badge variant="outline">#{image?.task_image_number ?? run.image_id}</Badge> : "—"} />
            <Kv label="старт" value={formatTs(run.started_at)} />
            <Kv label="финиш" value={formatTs(run.finished_at)} />
            {run.initiator != null && (
              <Kv
                label="инициатор"
                value={
                  run.initiator.kind === "user"
                    ? `пользователь #${run.initiator.id}`
                    : `запуск #${run.initiator.id}`
                }
              />
            )}
            {(run.inputs ?? []).length > 0 && (
              <CollapsibleBadges label="входы" count={(run.inputs ?? []).length}>
                {(run.inputs ?? []).map((r) => (
                  <Badge key={r.version_id} variant="outline">
                    {r.artifact_name} v{r.number}
                  </Badge>
                ))}
              </CollapsibleBadges>
            )}
            {(run.outputs ?? []).length > 0 && (
              <CollapsibleBadges label="выходы" count={run.outputs.length}>
                {run.outputs.map((r) => (
                  <Badge key={r.version_id} variant="secondary">
                    {r.artifact_name} v{r.number}
                  </Badge>
                ))}
              </CollapsibleBadges>
            )}
          </div>
        </Section>
        <Section title="Параметры">
          {paramKeys.length === 0 ? (
            <EmptyState text="без параметров" />
          ) : (
            <div className="panel p-4">
              {paramKeys.map((k) => (
                <Kv key={k} label={k} value={String(run.parameters[k])} />
              ))}
            </div>
          )}
        </Section>
      </div>
      {task?.window && (
        <Section title="Окно задачи">
          <TaskWindowHost
            url={task.window.url}
            element={task.window.element}
            taskId={run.task_id}
            projectId={task.project_id}
            runId={run.id}
          />
        </Section>
      )}
      <Section title="Журнал">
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
