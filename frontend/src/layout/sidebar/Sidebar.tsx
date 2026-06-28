import { FolderTree, GitBranch, ListTree, Package } from "lucide-react";
import type { useTabsStore, SidebarSection } from "../../store/tabs";
import { ProjectList } from "./ProjectList";
import { TaskTree } from "./TaskTree";
import { ArtifactTree } from "./ArtifactTree";
import { RepoList } from "./RepoList";

interface SidebarProps {
  useStore: typeof useTabsStore;
}

const SECTIONS: { id: SidebarSection; label: string; Icon: typeof FolderTree }[] = [
  { id: "projects", label: "Проекты", Icon: FolderTree },
  { id: "tasks", label: "Задачи", Icon: ListTree },
  { id: "artifacts", label: "Артефакты", Icon: Package },
  { id: "repos", label: "Репозитории", Icon: GitBranch },
];

/** Левая колонка: иконки секций (аккордеон). */
export function Sidebar({ useStore }: SidebarProps) {
  const { sidebarSection, toggleSidebarSection } = useStore();

  return (
    <aside className="flex h-full border-r border-line bg-bg-raised/40">
      <div className="flex w-12 flex-col items-center gap-1 border-r border-line py-2">
        {SECTIONS.map(({ id, label, Icon }) => (
          <button
            key={id}
            type="button"
            aria-label={label}
            aria-pressed={sidebarSection === id}
            className={`rounded p-2 hover:bg-bg-hover hover:text-signal ${
              sidebarSection === id ? "bg-bg-hover text-signal" : "text-ink-faint"
            }`}
            onClick={() => toggleSidebarSection(id)}
          >
            <Icon className="size-4" />
          </button>
        ))}
      </div>
      {sidebarSection && (
        <div className="w-56 overflow-y-auto p-2">
          <h2 className="mb-1 px-1 font-mono text-[11px] uppercase tracking-wider text-ink-faint">
            {SECTIONS.find((s) => s.id === sidebarSection)?.label}
          </h2>
          {sidebarSection === "projects" && <ProjectList useStore={useStore} />}
          {sidebarSection === "tasks" && <TaskTree useStore={useStore} />}
          {sidebarSection === "artifacts" && <ArtifactTree useStore={useStore} />}
          {sidebarSection === "repos" && <RepoList useStore={useStore} />}
        </div>
      )}
    </aside>
  );
}
