import { useEffect, useState } from "react";
import { Plus } from "lucide-react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { TaskResponse } from "../../api/types";
import type { useTabsStore } from "../../store/tabs";
import { useEventTopic } from "../../realtime/context";
import { buildTree } from "../../trees/buildTree";
import { TreeView } from "./TreeNode";
import { EmptyState } from "../../components/widgets/EmptyState";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { LoadingState } from "../../components/widgets/LoadingState";

interface TaskTreeProps {
  useStore: typeof useTabsStore;
}

/** Дерево задач выбранного проекта: drill-down по `/`-сегментам имени + создание новой задачи. */
export function TaskTree({ useStore }: TaskTreeProps) {
  const { selectedProjectId, openTab, tabs, expandedPaths, toggleTreePath } = useStore();
  const [tasks, setTasks] = useState<TaskResponse[] | null>(null);
  const [error, setError] = useState("");

  const tabIds = tabs.map((t) => t.id).join(",");
  useEffect(() => {
    if (selectedProjectId === null) {
      setTasks(null);
      return;
    }
    setTasks(null);
    api
      .listTasks(selectedProjectId)
      .then(setTasks)
      .catch((err) => setError(err instanceof ApiError ? err.message : "Сбой соединения с сервером"));
  }, [selectedProjectId, tabIds]);

  useEventTopic(selectedProjectId ? `project/${selectedProjectId}` : null, (event) => {
    if (event.kind === "TaskRegistered") {
      setTasks((prev) => (prev ? [...prev, event.task] : [event.task]));
    } else if (event.kind === "TaskChanged") {
      setTasks((prev) => prev?.map((t) => (t.id === event.task.id ? event.task : t)) ?? prev);
    }
  });

  if (selectedProjectId === null) {
    return <EmptyState text="выберите проект" />;
  }

  function select(task: TaskResponse): void {
    openTab({ id: `task:${task.id}`, kind: "task", title: task.name, entityId: task.id });
  }

  function createNew(): void {
    openTab({
      id: `task-new:${selectedProjectId}:${Date.now()}`,
      kind: "task-new",
      title: "Новая задача",
      entityId: selectedProjectId!,
    });
  }

  return (
    <div>
      <ErrorLine message={error} />
      {tasks === null ? (
        <LoadingState />
      ) : tasks.length === 0 ? (
        <EmptyState text="нет задач" />
      ) : (
        <TreeView
          nodes={buildTree(tasks)}
          onSelect={select}
          keyPrefix="tasks"
          expanded={expandedPaths}
          onToggle={toggleTreePath}
        />
      )}
      <button
        type="button"
        className="mt-1 flex w-full items-center gap-1.5 rounded px-1 py-1 font-mono text-[11px]
          uppercase tracking-wider text-ink-faint hover:bg-bg-hover hover:text-signal"
        onClick={createNew}
      >
        <Plus className="size-3.5" /> задача
      </button>
    </div>
  );
}
