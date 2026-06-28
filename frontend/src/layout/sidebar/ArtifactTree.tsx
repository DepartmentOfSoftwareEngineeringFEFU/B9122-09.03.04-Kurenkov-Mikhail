import { useEffect, useState } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { ArtifactResponse } from "../../api/types";
import type { useTabsStore } from "../../store/tabs";
import { useEventTopic } from "../../realtime/context";
import { buildTree } from "../../trees/buildTree";
import { TreeView } from "./TreeNode";
import { EmptyState } from "../../components/widgets/EmptyState";
import { ErrorLine } from "../../components/widgets/ErrorLine";
import { LoadingState } from "../../components/widgets/LoadingState";

interface ArtifactTreeProps {
  useStore: typeof useTabsStore;
}

/** Дерево артефактов выбранного проекта: drill-down по `/`-сегментам имени. */
export function ArtifactTree({ useStore }: ArtifactTreeProps) {
  const { selectedProjectId, openTab, tabs, expandedPaths, toggleTreePath } = useStore();
  const [artifacts, setArtifacts] = useState<ArtifactResponse[] | null>(null);
  const [error, setError] = useState("");

  const tabIds = tabs.map((t) => t.id).join(",");
  useEffect(() => {
    if (selectedProjectId === null) {
      setArtifacts(null);
      return;
    }
    setArtifacts(null);
    api
      .listArtifacts(selectedProjectId)
      .then(setArtifacts)
      .catch((err) => setError(err instanceof ApiError ? err.message : "Сбой соединения с сервером"));
  }, [selectedProjectId, tabIds]);

  useEventTopic(selectedProjectId ? `project/${selectedProjectId}` : null, (event) => {
    if (event.kind === "ArtifactCreated") {
      setArtifacts((prev) => (prev ? [...prev, event.artifact] : [event.artifact]));
    }
  });

  if (selectedProjectId === null) {
    return <EmptyState text="выберите проект" />;
  }

  function select(artifact: ArtifactResponse): void {
    openTab({ id: `artifact:${artifact.id}`, kind: "artifact", title: artifact.name, entityId: artifact.id });
  }

  if (artifacts === null) return <LoadingState />;

  return (
    <div>
      <ErrorLine message={error} />
      {artifacts.length === 0 ? (
        <EmptyState text="нет артефактов" />
      ) : (
        <TreeView
          nodes={buildTree(artifacts)}
          onSelect={select}
          keyPrefix="artifacts"
          expanded={expandedPaths}
          onToggle={toggleTreePath}
        />
      )}
    </div>
  );
}
