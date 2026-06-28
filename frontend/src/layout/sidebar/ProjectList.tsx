import { useEffect, useState } from "react";
import { Plus } from "lucide-react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { ProjectResponse } from "../../api/types";
import type { useTabsStore } from "../../store/tabs";
import { EmptyState } from "../../components/widgets/EmptyState";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { LoadingState } from "../../components/widgets/LoadingState";

interface ProjectListProps {
  useStore: typeof useTabsStore;
}

/** Список проектов сайдбара: выбор проекта + создание нового. */
export function ProjectList({ useStore }: ProjectListProps) {
  const { tabs, openTab, closeTab, selectedProjectId, setSelectedProject } = useStore();
  const [projects, setProjects] = useState<ProjectResponse[] | null>(null);
  const [error, setError] = useState("");

  const tabIds = tabs.map((t) => t.id).join(",");
  useEffect(() => {
    api
      .listProjects()
      .then(setProjects)
      .catch((err) => setError(err instanceof ApiError ? err.message : "Сбой соединения с сервером"));
  }, [tabIds]);

  function select(project: ProjectResponse): void {
    // Выбор проекта не открывает вкладку — это фильтр контекста: имя проекта
    // видно в шапке, а сам пункт подсвечивается в списке (см. ниже).
    setSelectedProject(project.id);
  }

  function createNew(): void {
    openTab({ id: `project-new:${Date.now()}`, kind: "project-new", title: "Новый проект" });
  }

  async function deleteProject(project: ProjectResponse): Promise<void> {
    if (!window.confirm(`Удалить проект «${project.name}»?`)) return;
    try {
      await api.deleteProject(project.id);
      setProjects((prev) => prev?.filter((p) => p.id !== project.id) ?? prev);
      // Закрываем вкладки создания задач удаляемого проекта (они привязаны к нему).
      for (const t of tabs) {
        if (t.kind === "task-new" && t.entityId === project.id) closeTab(t.id);
      }
      if (selectedProjectId === project.id) setSelectedProject(null);
    } catch (err) {
      setError(
        err instanceof ApiError ? err.message : "Сбой соединения с сервером",
      );
    }
  }

  return (
    <div>
      <ErrorLine message={error} />
      {projects === null ? (
        <LoadingState />
      ) : projects.length === 0 ? (
        <EmptyState text="нет проектов" />
      ) : (
        <ul>
          {projects.map((project) => (
            <li key={project.id} className="group flex items-center">
              <button
                type="button"
                aria-current={selectedProjectId === project.id}
                className={`block flex-1 truncate rounded px-1 py-0.5 text-left font-mono text-xs
                  hover:bg-bg-hover hover:text-signal ${
                    selectedProjectId === project.id
                      ? "bg-bg-hover text-signal"
                      : "text-ink"
                  }`}
                onClick={() => select(project)}
              >
                {project.name}
              </button>
              <button
                type="button"
                aria-label={`удалить проект ${project.name}`}
                className="px-1 text-ink-faint opacity-0 group-hover:opacity-100 hover:text-signal"
                onClick={() => void deleteProject(project)}
              >
                ✕
              </button>
            </li>
          ))}
        </ul>
      )}
      <button
        type="button"
        className="mt-1 flex w-full items-center gap-1.5 rounded px-1 py-1 font-mono text-[11px]
          uppercase tracking-wider text-ink-faint hover:bg-bg-hover hover:text-signal"
        onClick={createNew}
      >
        <Plus className="size-3.5" /> проект
      </button>
    </div>
  );
}
