import { useEffect, useState } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { RepoResponse } from "../../api/types";
import type { useTabsStore } from "../../store/tabs";
import { useEventTopic } from "../../realtime/context";
import { buildTree } from "../../trees/buildTree";
import { TreeView } from "./TreeNode";
import { EmptyState } from "../../components/widgets/EmptyState";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { LoadingState } from "../../components/widgets/LoadingState";

interface PathItem {
  id: number;
  name: string;
}

interface RepoListProps {
  useStore: typeof useTabsStore;
}

/** Подключённые репозитории — для каждого дерево файлов рабочей копии (свёрнуто по умолчанию). */
export function RepoList({ useStore }: RepoListProps) {
  const { expandedPaths, toggleTreePath } = useStore();
  const [repos, setRepos] = useState<RepoResponse[] | null>(null);
  const [trees, setTrees] = useState<Record<number, PathItem[]>>({});
  const [error, setError] = useState("");

  useEffect(() => {
    api
      .listRepos()
      .then(setRepos)
      .catch((err) => setError(err instanceof ApiError ? err.message : "Сбой соединения с сервером"));
  }, []);

  useEventTopic("repos", (event) => {
    if (event.kind === "RepoConnected") {
      setRepos((prev) => (prev ? [...prev, event.repo] : [event.repo]));
    } else if (event.kind === "RepoDisconnected") {
      setRepos((prev) => prev?.filter((r) => r.id !== event.id) ?? prev);
    }
  });

  const connected = repos?.filter((r) => r.status === "connected") ?? [];
  const connectedIds = connected.map((r) => r.id).join(",");

  useEffect(() => {
    for (const repo of connected) {
      if (trees[repo.id]) continue;
      api
        .getRepoTree(repo.id)
        .then((paths) =>
          setTrees((prev) => ({
            ...prev,
            [repo.id]: paths.map((path, i) => ({ id: i, name: path })),
          })),
        )
        .catch(() => {
          // дерево файлов — необязательное дополнение, ошибку не показываем
        });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [connectedIds]);

  if (repos === null) return <LoadingState />;

  return (
    <div>
      <ErrorLine message={error} />
      {connected.length === 0 ? (
        <EmptyState text="нет репозиториев" />
      ) : (
        <ul>
          {connected.map((repo) => (
            <li key={repo.id}>
              <div className="truncate px-1 py-0.5 font-mono text-xs text-ink-dim">{repo.name}</div>
              {trees[repo.id] && (
                <TreeView
                  nodes={buildTree(trees[repo.id])}
                  onSelect={() => {}}
                  keyPrefix={`repo:${repo.id}`}
                  expanded={expandedPaths}
                  onToggle={toggleTreePath}
                />
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
