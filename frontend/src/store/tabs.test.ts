import { describe, it, expect } from "vitest";
import { createTabsStore, type Tab } from "./tabs";

function task(id: string, entityId: number, title = `Task ${entityId}`): Tab {
  return { id, kind: "task", title, entityId };
}

describe("tabs store", () => {
  it("starts empty", () => {
    const store = createTabsStore();
    const s = store.getState();
    expect(s.tabs).toEqual([]);
    expect(s.activeTabId).toBeNull();
    expect(s.sidebarSection).toBeNull();
    expect(s.selectedProjectId).toBeNull();
    expect(s.expandedPaths).toEqual({});
    expect(s.theme).toBe("dark");
  });

  it("toggleTheme switches between dark and light", () => {
    const store = createTabsStore();
    expect(store.getState().theme).toBe("dark");

    store.getState().toggleTheme();
    expect(store.getState().theme).toBe("light");

    store.getState().toggleTheme();
    expect(store.getState().theme).toBe("dark");
  });

  it("openTab adds a new tab and focuses it", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));
    store.getState().openTab(task("task:2", 2));

    const s = store.getState();
    expect(s.tabs.map((t) => t.id)).toEqual(["task:1", "task:2"]);
    expect(s.activeTabId).toBe("task:2");
  });

  it("openTab focuses an existing tab instead of duplicating", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));
    store.getState().openTab(task("task:2", 2));
    store.getState().openTab(task("task:1", 1));

    const s = store.getState();
    expect(s.tabs).toHaveLength(2);
    expect(s.activeTabId).toBe("task:1");
  });

  it("closeTab activates the next tab when the active tab closes", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));
    store.getState().openTab(task("task:2", 2));
    store.getState().openTab(task("task:3", 3));
    store.getState().setActiveTab("task:2");

    store.getState().closeTab("task:2");

    const s = store.getState();
    expect(s.tabs.map((t) => t.id)).toEqual(["task:1", "task:3"]);
    expect(s.activeTabId).toBe("task:3");
  });

  it("closeTab activates the previous tab when closing the last tab", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));
    store.getState().openTab(task("task:2", 2));

    store.getState().closeTab("task:2");

    const s = store.getState();
    expect(s.tabs.map((t) => t.id)).toEqual(["task:1"]);
    expect(s.activeTabId).toBe("task:1");
  });

  it("closeTab clears activeTabId when no tabs remain", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));

    store.getState().closeTab("task:1");

    const s = store.getState();
    expect(s.tabs).toEqual([]);
    expect(s.activeTabId).toBeNull();
  });

  it("closeTab does not change activeTabId when an inactive tab closes", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));
    store.getState().openTab(task("task:2", 2));
    store.getState().setActiveTab("task:1");

    store.getState().closeTab("task:2");

    expect(store.getState().activeTabId).toBe("task:1");
  });

  it("setActiveTab is a no-op for an unknown id", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));

    store.getState().setActiveTab("task:404");

    expect(store.getState().activeTabId).toBe("task:1");
  });

  it("reorderTabs moves a tab to a new position", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));
    store.getState().openTab(task("task:2", 2));
    store.getState().openTab(task("task:3", 3));

    store.getState().reorderTabs(0, 2);

    expect(store.getState().tabs.map((t) => t.id)).toEqual([
      "task:2",
      "task:3",
      "task:1",
    ]);
  });

  it("promoteTab replaces a tab in place and keeps focus", () => {
    const store = createTabsStore();
    store.getState().openTab({ id: "task-new:123", kind: "task-new", title: "Новая задача" });
    store.getState().openTab(task("task:9", 9));
    store.getState().setActiveTab("task-new:123");

    store.getState().promoteTab("task-new:123", {
      id: "task:42",
      kind: "task",
      title: "Task 42",
      entityId: 42,
    });

    const s = store.getState();
    expect(s.tabs.map((t) => t.id)).toEqual(["task:42", "task:9"]);
    expect(s.tabs[0]).toMatchObject({ kind: "task", entityId: 42 });
    expect(s.activeTabId).toBe("task:42");
  });

  it("toggleSidebarSection toggles a section open and closed", () => {
    const store = createTabsStore();

    store.getState().toggleSidebarSection("tasks");
    expect(store.getState().sidebarSection).toBe("tasks");

    store.getState().toggleSidebarSection("tasks");
    expect(store.getState().sidebarSection).toBeNull();

    store.getState().toggleSidebarSection("tasks");
    store.getState().toggleSidebarSection("artifacts");
    expect(store.getState().sidebarSection).toBe("artifacts");
  });

  it("toggleTreePath expands and collapses a tree branch by key", () => {
    const store = createTabsStore();
    expect(store.getState().expandedPaths).toEqual({});

    store.getState().toggleTreePath("tasks:strategies");
    expect(store.getState().expandedPaths["tasks:strategies"]).toBe(true);

    // одноимённая ветка в другой секции — независимый ключ.
    store.getState().toggleTreePath("artifacts:strategies");
    expect(store.getState().expandedPaths["artifacts:strategies"]).toBe(true);
    expect(store.getState().expandedPaths["tasks:strategies"]).toBe(true);

    store.getState().toggleTreePath("tasks:strategies");
    expect(store.getState().expandedPaths["tasks:strategies"]).toBe(false);
  });

  it("setSelectedProject sets and clears the selected project", () => {
    const store = createTabsStore();

    store.getState().setSelectedProject(7);
    expect(store.getState().selectedProjectId).toBe(7);

    store.getState().setSelectedProject(null);
    expect(store.getState().selectedProjectId).toBeNull();
  });

  it("pushView/popView drill into and back out of a tab", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:42", 42, "Task 42"));

    store.getState().pushView(
      "task:42",
      { kind: "run", entityId: 7 },
      { kind: "task", id: 42, title: "Task 42" },
    );

    let tab = store.getState().tabs[0];
    expect(tab.view).toEqual({ kind: "run", entityId: 7 });
    expect(tab.breadcrumb).toEqual([{ kind: "task", id: 42, title: "Task 42" }]);

    store.getState().popView("task:42");

    tab = store.getState().tabs[0];
    expect(tab.view).toBeUndefined();
    expect(tab.breadcrumb).toEqual([]);
  });

  it("persists tabs and sidebar state to localStorage", () => {
    const store = createTabsStore();
    store.getState().openTab(task("task:1", 1));

    const raw = localStorage.getItem("qflow.tabs.v1");
    expect(raw).not.toBeNull();
    const persisted = JSON.parse(raw!);
    expect(persisted.state.tabs.map((t: Tab) => t.id)).toEqual(["task:1"]);
    expect(persisted.state.activeTabId).toBe("task:1");
  });
});
