import { useEffect, useState } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { AliasResponse, VersionResponse } from "../../api/types";
import type { Tab, useTabsStore } from "../../store/tabs";
import { useEventTopic } from "../../realtime/context";
import { Badge } from "../../components/ui/badge";
import { EmptyState } from "../../components/widgets/EmptyState";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { LoadingState } from "../../components/widgets/LoadingState";

interface ArtifactTabProps {
  tab: Tab;
  useStore: typeof useTabsStore;
}

/** Вкладка артефакта: версии (убыв. по номеру) с чипами алиасов, drill-down в манифест версии. */
export function ArtifactTab({ tab, useStore }: ArtifactTabProps) {
  const { pushView, closeTab } = useStore();
  const artifactId = tab.entityId!;
  const [versions, setVersions] = useState<VersionResponse[] | null>(null);
  const [aliases, setAliases] = useState<AliasResponse[]>([]);
  const [error, setError] = useState("");

  async function deleteArtifact(): Promise<void> {
    if (!window.confirm("Удалить артефакт со всеми версиями?")) return;
    try {
      await api.deleteArtifact(artifactId);
      closeTab(tab.id);
    } catch (err) {
      setError(
        err instanceof ApiError ? err.message : "Сбой соединения с сервером",
      );
    }
  }

  async function deleteVersion(n: number): Promise<void> {
    if (!window.confirm(`Удалить версию v${n}?`)) return;
    try {
      await api.deleteVersion(artifactId, n);
      setVersions((prev) => (prev ? prev.filter((v) => v.number !== n) : prev));
    } catch (err) {
      setError(
        err instanceof ApiError ? err.message : "Сбой соединения с сервером",
      );
    }
  }

  useEffect(() => {
    Promise.all([api.listVersions(artifactId), api.listAliases(artifactId)])
      .then(([v, a]) => {
        setVersions([...v].sort((x, y) => y.number - x.number));
        setAliases(a);
      })
      .catch((err) =>
        setError(
          err instanceof ApiError ? err.message : "Сбой соединения с сервером",
        ),
      );
  }, [artifactId]);

  useEventTopic(`artifact/${artifactId}`, (event) => {
    if (
      event.kind === "VersionRegistered" &&
      event.artifact_id === artifactId
    ) {
      setVersions((prev) =>
        (prev ? [event.version, ...prev] : [event.version]).sort(
          (a, b) => b.number - a.number,
        ),
      );
    } else if (
      event.kind === "AliasChanged" &&
      event.artifact_id === artifactId
    ) {
      setAliases((prev) => [
        ...prev.filter((a) => a.name !== event.alias.name),
        event.alias,
      ]);
    }
  });

  const crumb = { kind: tab.kind, id: tab.entityId, title: tab.title };

  function selectVersion(n: number): void {
    pushView(tab.id, { kind: "version", entityId: n }, crumb);
  }

  return (
    <div className="animate-rise-in p-4">
      <div className="mb-6 flex items-center justify-between gap-3">
        <h1 className="font-display text-2xl italic text-ink">{tab.title}</h1>
        <button
          type="button"
          className="rounded border border-line px-2 py-1 text-xs text-ink-dim hover:border-signal hover:text-signal"
          onClick={() => void deleteArtifact()}
        >
          удалить артефакт
        </button>
      </div>
      <ErrorLine message={error} />
      {versions === null ? (
        <LoadingState />
      ) : versions.length === 0 ? (
        <EmptyState text="нет версий" />
      ) : (
        <div className="panel divide-y divide-line">
          {versions.map((v) => (
            <div
              key={v.number}
              className="flex items-center transition-colors hover:bg-bg-hover"
            >
              <button
                type="button"
                className="flex flex-1 items-center gap-1.5 px-4 py-2.5 text-left"
                onClick={() => selectVersion(v.number)}
              >
                <Badge variant="outline">v{v.number}</Badge>
                {aliases
                  .filter((a) => a.number === v.number)
                  .map((a) => (
                    <Badge key={a.name} variant="secondary">
                      {a.name}
                    </Badge>
                  ))}
              </button>
              <button
                type="button"
                aria-label={`удалить версию v${v.number}`}
                className="px-3 py-2.5 text-ink-faint hover:text-signal"
                onClick={() => void deleteVersion(v.number)}
              >
                ✕
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
