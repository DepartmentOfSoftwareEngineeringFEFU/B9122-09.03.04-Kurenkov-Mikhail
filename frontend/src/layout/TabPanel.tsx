import type { useTabsStore } from "../store/tabs";
import { EmptyState } from "../components/widgets/EmptyState";
import { ProjectNewTab } from "../tabs/project-new/ProjectNewTab";
import { TaskNewTab } from "../tabs/task-new/TaskNewTab";
import { TaskTab } from "../tabs/task/TaskTab";
import { RunView } from "../tabs/run/RunView";
import { ImageTab } from "../tabs/image/ImageTab";
import { ArtifactTab } from "../tabs/artifact/ArtifactTab";
import { VersionPanel } from "../tabs/artifact/VersionPanel";

interface TabPanelProps {
  useStore: typeof useTabsStore;
}

/** Содержимое активной вкладки по `kind`/`view`, с drill-down breadcrumb. */
export function TabPanel({ useStore }: TabPanelProps) {
  const { tabs, activeTabId, popView } = useStore();
  const tab = tabs.find((t) => t.id === activeTabId);

  if (!tab) return <EmptyState text="нет открытых вкладок" />;

  if (tab.kind === "project-new") return <ProjectNewTab tab={tab} useStore={useStore} />;
  if (tab.kind === "task-new") return <TaskNewTab tab={tab} useStore={useStore} />;

  const kind = tab.view?.kind ?? tab.kind;
  const crumb = tab.breadcrumb?.[tab.breadcrumb.length - 1];

  let content = null;
  if (kind === "task") {
    content = <TaskTab tab={tab} useStore={useStore} />;
  } else if (kind === "run") {
    content = <RunView tab={tab} entityId={tab.view?.entityId ?? tab.entityId!} useStore={useStore} />;
  } else if (kind === "image") {
    content = <ImageTab entityId={tab.view?.entityId ?? tab.entityId!} />;
  } else if (kind === "artifact") {
    content = <ArtifactTab tab={tab} useStore={useStore} />;
  } else if (kind === "version") {
    content = <VersionPanel artifactId={tab.entityId!} versionNumber={tab.view!.entityId} />;
  }

  return (
    <div>
      {tab.view && crumb && (
        <button
          type="button"
          className="m-4 mb-0 font-mono text-[11px] uppercase tracking-wider text-ink-faint hover:text-signal"
          onClick={() => popView(tab.id)}
        >
          ← {crumb.title}
        </button>
      )}
      {content}
    </div>
  );
}
