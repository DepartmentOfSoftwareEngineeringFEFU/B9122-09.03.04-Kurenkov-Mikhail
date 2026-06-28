import { useEffect, useState } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { ImageResponse, RunView, TaskResponse } from "../../api/types";
import type { Tab, useTabsStore } from "../../store/tabs";
import { useEventTopic } from "../../realtime/context";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { LoadingState } from "../../components/widgets/LoadingState";
import { BuildImageButton } from "./BuildImageButton";
import { CreateRunForm } from "./CreateRunForm";
import { ImagesTable } from "./ImagesTable";
import { RunsTable } from "./RunsTable";

interface TaskTabProps {
  tab: Tab;
  useStore: typeof useTabsStore;
}

type InnerTab = "runs" | "images";

/** Вкладка задачи: конфигурация, образы, форма запуска, история запусков. */
export function TaskTab({ tab, useStore }: TaskTabProps) {
  const { pushView, updateTab, closeTab } = useStore();
  const taskId = tab.entityId!;
  const [task, setTask] = useState<TaskResponse | null>(null);
  const [runs, setRuns] = useState<RunView[]>([]);
  const [images, setImages] = useState<ImageResponse[]>([]);
  const [profile, setProfile] = useState("");
  const [error, setError] = useState("");
  const [innerTab, setInnerTab] = useState<InnerTab>("runs");

  useEffect(() => {
    Promise.all([
      api.getTask(taskId),
      api.listRuns(taskId),
      api.listImages(taskId),
    ])
      .then(([t, r, i]) => {
        setTask(t);
        setRuns(r);
        setImages(i);
        if (t.profiles.length) setProfile(t.profiles[0]);
      })
      .catch((err) =>
        setError(
          err instanceof ApiError ? err.message : "Сбой соединения с сервером",
        ),
      );
  }, [taskId]);

  useEventTopic(`task/${taskId}`, (event) => {
    if (event.kind === "TaskChanged") {
      setTask(event.task);
      updateTab(tab.id, { title: event.task.name });
    } else if (event.kind === "RunCreated") {
      setRuns((prev) =>
        prev.some((r) => r.id === event.run.id) ? prev : [event.run, ...prev],
      );
    } else if (event.kind === "RunChanged") {
      setRuns((prev) => {
        const idx = prev.findIndex((r) => r.id === event.run.id);
        if (idx === -1) return prev;
        const next = [...prev];
        next[idx] = event.run;
        return next;
      });
    } else if (event.kind === "ImageChanged") {
      setImages((prev) => {
        const idx = prev.findIndex((i) => i.id === event.image.id);
        if (idx === -1) return [event.image, ...prev];
        const next = [...prev];
        next[idx] = event.image;
        return next;
      });
    }
  });

  const crumb = { kind: tab.kind, id: tab.entityId, title: tab.title };

  function selectRun(id: number): void {
    pushView(tab.id, { kind: "run", entityId: id }, crumb);
  }

  function selectImage(id: number): void {
    pushView(tab.id, { kind: "image", entityId: id }, crumb);
  }

  async function deleteTask(): Promise<void> {
    if (!window.confirm("Удалить задачу?")) return;
    try {
      await api.deleteTask(taskId);
      closeTab(tab.id);
    } catch (err) {
      setError(
        err instanceof ApiError ? err.message : "Сбой соединения с сервером",
      );
    }
  }

  async function deleteImage(id: number): Promise<void> {
    if (!window.confirm(`Удалить образ #${id}?`)) return;
    try {
      await api.deleteImage(id);
      setImages((prev) => prev.filter((i) => i.id !== id));
    } catch (err) {
      setError(
        err instanceof ApiError ? err.message : "Сбой соединения с сервером",
      );
    }
  }

  function onCreated(run: RunView): void {
    setRuns((prev) => [run, ...prev]);
    pushView(tab.id, { kind: "run", entityId: run.id }, crumb);
  }

  function onBuilt(image: ImageResponse): void {
    setImages((prev) => {
      const idx = prev.findIndex((i) => i.id === image.id);
      if (idx === -1) return [image, ...prev];
      const next = [...prev];
      next[idx] = image;
      return next;
    });
    pushView(tab.id, { kind: "image", entityId: image.id }, crumb);
  }

  return (
    <div className="animate-rise-in p-4">
      <div className="mb-2 flex items-center justify-between gap-3">
        <h1 className="font-display text-2xl italic text-ink">
          {task?.name ?? tab.title}
        </h1>
        <button
          type="button"
          className="rounded border border-line px-2 py-1 text-xs text-ink-dim hover:border-signal hover:text-signal"
          onClick={() => void deleteTask()}
        >
          удалить задачу
        </button>
      </div>
      <ErrorLine message={error} />
      {task === null ? (
        <LoadingState />
      ) : (
        <>
          {task.description && (
            <p className="mb-4 text-ink-dim">{task.description}</p>
          )}
          <div className="mb-4 flex gap-1 border-b border-line">
            <button
              type="button"
              className={`px-4 py-2 font-mono text-xs uppercase tracking-wider transition-colors ${
                innerTab === "runs"
                  ? "border-b-2 border-signal text-signal"
                  : "text-ink-faint hover:text-ink"
              }`}
              onClick={() => setInnerTab("runs")}
            >
              Запуски
            </button>
            <button
              type="button"
              className={`px-4 py-2 font-mono text-xs uppercase tracking-wider transition-colors ${
                innerTab === "images"
                  ? "border-b-2 border-signal text-signal"
                  : "text-ink-faint hover:text-ink"
              }`}
              onClick={() => setInnerTab("images")}
            >
              Образы
            </button>
          </div>
          {innerTab === "runs" && (
            <div className="space-y-4">
              {task.profiles.length > 1 && (
                <div>
                  <label className="label" htmlFor="run-profile">
                    Профиль
                  </label>
                  <select
                    id="run-profile"
                    className="field"
                    value={profile}
                    onChange={(e) => setProfile(e.target.value)}
                  >
                    {task.profiles.map((p) => (
                      <option key={p} value={p}>
                        {p}
                      </option>
                    ))}
                  </select>
                </div>
              )}
              <CreateRunForm
                task={task}
                profile={profile}
                onCreated={onCreated}
              />
              <RunsTable runs={runs} onSelect={selectRun} />
            </div>
          )}
          {innerTab === "images" && (
            <div className="space-y-4">
              <div className="flex items-end gap-3">
                <div>
                  <label className="label" htmlFor="build-profile">
                    Профиль сборки
                  </label>
                  <select
                    id="build-profile"
                    className="field"
                    value={profile}
                    onChange={(e) => setProfile(e.target.value)}
                  >
                    {task.profiles.map((p) => (
                      <option key={p} value={p}>
                        {p}
                      </option>
                    ))}
                  </select>
                </div>
                <BuildImageButton
                  taskId={task.id}
                  profile={profile}
                  onBuilt={onBuilt}
                />
              </div>
              <ImagesTable
                images={images}
                onSelect={selectImage}
                onDelete={deleteImage}
              />
            </div>
          )}
        </>
      )}
    </div>
  );
}
