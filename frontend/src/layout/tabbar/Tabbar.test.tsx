import { describe, it, expect } from "vitest";
import { render, screen, within, fireEvent } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Tabbar } from "./Tabbar";
import { createTabsStore } from "../../store/tabs";

function setup() {
  const useStore = createTabsStore();
  useStore.setState({
    tabs: [
      { id: "artifact:1", kind: "artifact", title: "alpha", entityId: 1 },
      { id: "task:10", kind: "task", title: "train", entityId: 10 },
      { id: "run:5", kind: "run", title: "запуск 5", entityId: 5 },
    ],
    activeTabId: "task:10",
  });
  return useStore;
}

describe("<Tabbar>", () => {
  it("renders tabs and marks the active one", () => {
    const useStore = setup();
    render(<Tabbar useStore={useStore} />);

    expect(screen.getByRole("tab", { name: /alpha/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /train/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: /запуск 5/ })).toHaveAttribute("aria-selected", "false");
  });

  it("activates a tab on click", async () => {
    const useStore = setup();
    render(<Tabbar useStore={useStore} />);

    await userEvent.click(screen.getByRole("tab", { name: /alpha/ }));
    expect(useStore.getState().activeTabId).toBe("artifact:1");
  });

  it("closes a tab via the × button without activating it", async () => {
    const useStore = setup();
    render(<Tabbar useStore={useStore} />);

    const tab = screen.getByRole("tab", { name: /alpha/ });
    await userEvent.click(within(tab).getByRole("button", { name: /закрыть/i }));

    expect(useStore.getState().tabs.map((t) => t.id)).toEqual(["task:10", "run:5"]);
    expect(useStore.getState().activeTabId).toBe("task:10");
  });

  it("reorders tabs by dragging via pointer events", () => {
    const useStore = setup();
    render(<Tabbar useStore={useStore} />);

    const first = screen.getByRole("tab", { name: /alpha/ });
    const third = screen.getByRole("tab", { name: /запуск 5/ });

    fireEvent.pointerDown(first);
    fireEvent.pointerEnter(third);
    fireEvent.pointerUp(third);

    expect(useStore.getState().tabs.map((t) => t.id)).toEqual(["task:10", "run:5", "artifact:1"]);
  });
});
