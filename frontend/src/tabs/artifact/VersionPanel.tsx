import { useEffect, useState } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { AliasResponse, VersionResponse } from "../../api/types";
import { shortHash } from "../../lib/format";
import { Badge } from "../../components/ui/badge";
import { EmptyState } from "../../components/widgets/EmptyState";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { LoadingState } from "../../components/widgets/LoadingState";

interface VersionPanelProps {
  artifactId: number;
  versionNumber: number;
}

/** Манифест версии артефакта: путь/hash/размер, ссылки на скачивание, алиасы. */
export function VersionPanel({ artifactId, versionNumber }: VersionPanelProps) {
  const [version, setVersion] = useState<VersionResponse | null>(null);
  const [aliases, setAliases] = useState<AliasResponse[]>([]);
  const [newAlias, setNewAlias] = useState("");
  const [error, setError] = useState("");

  async function reloadAliases(): Promise<void> {
    setAliases(await api.listAliases(artifactId));
  }

  async function addAlias(): Promise<void> {
    const name = newAlias.trim();
    if (!name) return;
    try {
      await api.createAlias(artifactId, name, versionNumber);
      setNewAlias("");
      await reloadAliases();
    } catch (err) {
      setError(
        err instanceof ApiError ? err.message : "Сбой соединения с сервером",
      );
    }
  }

  async function removeAlias(name: string): Promise<void> {
    try {
      await api.deleteAlias(artifactId, name);
      await reloadAliases();
    } catch (err) {
      setError(
        err instanceof ApiError ? err.message : "Сбой соединения с сервером",
      );
    }
  }

  useEffect(() => {
    setVersion(null);
    setError("");
    api
      .getVersion(artifactId, versionNumber)
      .then(setVersion)
      .catch((err) =>
        setError(
          err instanceof ApiError ? err.message : "Сбой соединения с сервером",
        ),
      );
    api
      .listAliases(artifactId)
      .then(setAliases)
      .catch(() => {});
  }, [artifactId, versionNumber]);

  if (version === null) {
    return (
      <div className="animate-rise-in p-4">
        <ErrorLine message={error} />
        <LoadingState />
      </div>
    );
  }

  return (
    <div className="animate-rise-in p-4">
      <h1 className="mb-6 font-display text-2xl italic text-ink">
        версия v{version.number}
      </h1>
      <ErrorLine message={error} />
      <div className="mb-4 flex flex-wrap items-center gap-1.5">
        {aliases
          .filter((a) => a.number === version.number)
          .map((a) => (
            <Badge key={a.name} variant="secondary">
              {a.name}
              {!a.is_system && (
                <button
                  type="button"
                  aria-label={`удалить алиас ${a.name}`}
                  className="ml-1 text-ink-faint hover:text-signal"
                  onClick={() => void removeAlias(a.name)}
                >
                  ✕
                </button>
              )}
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
      </div>
      {Object.keys(version.metadata).length > 0 && (
        <div className="mb-4">
          <div className="mb-1 font-mono text-[11px] uppercase tracking-wider text-ink-faint">
            метаданные
          </div>
          <div className="panel divide-y divide-line">
            {Object.entries(version.metadata).map(([k, v]) => (
              <div
                key={k}
                className="flex items-center justify-between gap-3 px-4 py-2 font-mono text-xs"
              >
                <span className="text-ink-faint">{k}</span>
                <span className="text-ink">{v}</span>
              </div>
            ))}
          </div>
        </div>
      )}
      {version.entries.length === 0 ? (
        <EmptyState text="манифест пуст" />
      ) : (
        <div className="panel divide-y divide-line">
          {version.entries.map((e) => (
            <a
              key={e.path}
              href={api.versionFileUrl(artifactId, version.number, e.path)}
              className="flex items-center justify-between gap-3 px-4 py-2.5 font-mono text-xs text-ink transition-colors hover:bg-bg-hover hover:text-signal"
            >
              <span>{e.path}</span>
              <span className="flex gap-3 text-ink-faint">
                <span>{shortHash(e.hash)}</span>
                <span>{e.size} B</span>
              </span>
            </a>
          ))}
        </div>
      )}
    </div>
  );
}
