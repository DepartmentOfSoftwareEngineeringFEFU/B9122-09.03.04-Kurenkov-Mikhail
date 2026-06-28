import { useEffect, useState, type FormEvent } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { RepoResponse } from "../../api/types";
import type { Tab, useTabsStore } from "../../store/tabs";
import { EmptyState } from "../../components/widgets/EmptyState";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { LoadingState } from "../../components/widgets/LoadingState";

interface TaskNewTabProps {
  tab: Tab;
  useStore: typeof useTabsStore;
}

const DEFAULT_CONFIG_PATH = "qflow.yaml";

/** Форма регистрации задачи: подключённый репозиторий + путь к конфигу, promote после ответа сервера. */
export function TaskNewTab({ tab, useStore }: TaskNewTabProps) {
  const { promoteTab } = useStore();
  const projectId = tab.entityId!;
  const [repos, setRepos] = useState<RepoResponse[] | null>(null);
  const [repoId, setRepoId] = useState("");
  const [configPath, setConfigPath] = useState(DEFAULT_CONFIG_PATH);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api
      .listRepos()
      .then((all) => {
        const connected = all.filter((r) => r.status === "connected");
        setRepos(connected);
        if (connected.length > 0) setRepoId(String(connected[0].id));
      })
      .catch((err) => setError(err instanceof ApiError ? err.message : "Сбой соединения с сервером"));
  }, []);

  async function submit(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!repoId) return;
    setError("");
    setBusy(true);
    try {
      const task = await api.registerTask(projectId, Number(repoId), configPath);
      promoteTab(tab.id, { id: `task:${task.id}`, kind: "task", title: task.name, entityId: task.id });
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
          <label className="label" htmlFor="task-new-repo">
            Репозиторий
          </label>
          {repos === null ? (
            <LoadingState />
          ) : repos.length === 0 ? (
            <EmptyState text="нет подключённых репозиториев" />
          ) : (
            <select
              id="task-new-repo"
              className="field"
              value={repoId}
              onChange={(e) => setRepoId(e.target.value)}
            >
              {repos.map((repo) => (
                <option key={repo.id} value={repo.id}>
                  {repo.name}
                </option>
              ))}
            </select>
          )}
        </div>
        <div>
          <label className="label" htmlFor="task-new-config-path">
            Путь к конфигу
          </label>
          <input
            id="task-new-config-path"
            className="field"
            value={configPath}
            onChange={(e) => setConfigPath(e.target.value)}
            required
          />
        </div>
        <ErrorLine message={error} />
        <button className="btn btn-signal w-full" disabled={busy || !repoId} type="submit">
          {busy ? "…" : "Создать"}
        </button>
      </form>
    </div>
  );
}
