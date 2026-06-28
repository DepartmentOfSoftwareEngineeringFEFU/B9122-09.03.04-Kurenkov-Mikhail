import { useState, type FormEvent } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { Tab, useTabsStore } from "../../store/tabs";
import { ErrorLine } from "../../components/widgets/ErrorLine";

interface ProjectNewTabProps {
  tab: Tab;
  useStore: typeof useTabsStore;
}

/** Форма создания проекта: после ответа сервера проект становится выбранным
 * (фильтр контекста), а вкладка создания закрывается — отдельной вкладки
 * проекта нет. */
export function ProjectNewTab({ tab, useStore }: ProjectNewTabProps) {
  const { closeTab, setSelectedProject } = useStore();
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent): Promise<void> {
    e.preventDefault();
    setError("");
    setBusy(true);
    try {
      const project = await api.createProject(name);
      setSelectedProject(project.id);
      closeTab(tab.id);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Сбой соединения с сервером");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="animate-rise-in p-4">
      <h1 className="mb-4 font-display text-2xl italic text-ink">{tab.title}</h1>
      <form className="panel max-w-sm space-y-4 p-6" onSubmit={submit}>
        <div>
          <label className="label" htmlFor="project-new-name">
            Название
          </label>
          <input
            id="project-new-name"
            className="field"
            value={name}
            onChange={(e) => setName(e.target.value)}
            autoFocus
            required
          />
        </div>
        <ErrorLine message={error} />
        <button className="btn btn-signal w-full" disabled={busy} type="submit">
          {busy ? "…" : "Создать"}
        </button>
      </form>
    </div>
  );
}
