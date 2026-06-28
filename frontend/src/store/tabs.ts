import { create } from "zustand";
import { persist } from "zustand/middleware";

export type TabKind =
  | "project-new"
  | "task-new"
  | "task"
  | "run"
  | "image"
  | "artifact"
  | "version";

export interface BreadcrumbEntry {
  kind: TabKind;
  id?: number;
  title: string;
}

export interface Tab {
  id: string;
  kind: TabKind;
  title: string;
  entityId?: number;
  view?: { kind: "run" | "image" | "version"; entityId: number };
  breadcrumb?: BreadcrumbEntry[];
}

export type SidebarSection = "projects" | "tasks" | "artifacts" | "repos";

export type Theme = "dark" | "light";

export interface TabsState {
  tabs: Tab[];
  activeTabId: string | null;
  sidebarSection: SidebarSection | null;
  selectedProjectId: number | null;
  // Раскрытость веток дерева сайдбара по ключу `${секция}:${path}` — переживает
  // переключение секций (компоненты дерева размонтируются) и перезагрузку.
  expandedPaths: Record<string, boolean>;
  // Тема оформления; синхронизируется с классом `light` на <html> (см. App.tsx).
  theme: Theme;
  openTab(tab: Tab): void;
  closeTab(id: string): void;
  setActiveTab(id: string): void;
  reorderTabs(from: number, to: number): void;
  promoteTab(tempId: string, patch: Partial<Tab> & { id: string }): void;
  updateTab(id: string, patch: Partial<Pick<Tab, "title">>): void;
  pushView(tabId: string, view: NonNullable<Tab["view"]>, crumb: BreadcrumbEntry): void;
  popView(tabId: string): void;
  toggleSidebarSection(section: SidebarSection): void;
  setSelectedProject(id: number | null): void;
  toggleTreePath(key: string): void;
  toggleTheme(): void;
}

export function createTabsStore() {
  return create<TabsState>()(
    persist(
      (set, get) => ({
        tabs: [],
        activeTabId: null,
        sidebarSection: null,
        selectedProjectId: null,
        expandedPaths: {},
        theme: "dark",

        openTab(tab) {
          const { tabs } = get();
          if (tabs.some((t) => t.id === tab.id)) {
            set({ activeTabId: tab.id });
            return;
          }
          set({ tabs: [...tabs, tab], activeTabId: tab.id });
        },

        closeTab(id) {
          const { tabs, activeTabId } = get();
          const index = tabs.findIndex((t) => t.id === id);
          if (index === -1) return;

          const nextTabs = tabs.filter((t) => t.id !== id);
          let nextActiveTabId = activeTabId;
          if (activeTabId === id) {
            const neighbor = tabs[index + 1] ?? tabs[index - 1];
            nextActiveTabId = neighbor?.id ?? null;
          }
          set({ tabs: nextTabs, activeTabId: nextActiveTabId });
        },

        setActiveTab(id) {
          const { tabs } = get();
          if (!tabs.some((t) => t.id === id)) return;
          set({ activeTabId: id });
        },

        reorderTabs(from, to) {
          const { tabs } = get();
          const next = [...tabs];
          const [moved] = next.splice(from, 1);
          next.splice(to, 0, moved);
          set({ tabs: next });
        },

        promoteTab(tempId, patch) {
          const { tabs, activeTabId } = get();
          const index = tabs.findIndex((t) => t.id === tempId);
          if (index === -1) return;

          const next = [...tabs];
          next[index] = { ...next[index], ...patch };
          set({
            tabs: next,
            activeTabId: activeTabId === tempId ? patch.id : activeTabId,
          });
        },

        pushView(tabId, view, crumb) {
          const { tabs } = get();
          set({
            tabs: tabs.map((t) =>
              t.id === tabId
                ? { ...t, view, breadcrumb: [...(t.breadcrumb ?? []), crumb] }
                : t,
            ),
          });
        },

        popView(tabId) {
          const { tabs } = get();
          set({
            tabs: tabs.map((t) => {
              if (t.id !== tabId) return t;
              const breadcrumb = t.breadcrumb ?? [];
              const rest = breadcrumb.slice(0, -1);
              const last = rest[rest.length - 1];
              return {
                ...t,
                breadcrumb: rest,
                view:
                  last && last.id !== undefined
                    ? { kind: last.kind as "run" | "image" | "version", entityId: last.id }
                    : undefined,
              };
            }),
          });
        },

        updateTab(id, patch) {
          const { tabs } = get();
          set({ tabs: tabs.map((t) => (t.id === id ? { ...t, ...patch } : t)) });
        },

        toggleSidebarSection(section) {
          const { sidebarSection } = get();
          set({ sidebarSection: sidebarSection === section ? null : section });
        },

        setSelectedProject(id) {
          set({ selectedProjectId: id });
        },

        toggleTreePath(key) {
          const { expandedPaths } = get();
          set({ expandedPaths: { ...expandedPaths, [key]: !expandedPaths[key] } });
        },

        toggleTheme() {
          set({ theme: get().theme === "dark" ? "light" : "dark" });
        },
      }),
      {
        name: "qflow.tabs.v1",
        partialize: (state) => ({
          tabs: state.tabs,
          activeTabId: state.activeTabId,
          sidebarSection: state.sidebarSection,
          selectedProjectId: state.selectedProjectId,
          expandedPaths: state.expandedPaths,
          theme: state.theme,
        }),
      },
    ),
  );
}

export const useTabsStore = createTabsStore();
