// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, act, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { TaskTree } from "./TaskTree";
import { apiBase } from "../../api/config";
import { createTabsStore } from "../../store/tabs";
import { EventsProvider, type EventsSource } from "../../realtime/context";
import type { EventHandler } from "../../realtime/eventsClient";
import type { EventDto } from "../../api/types";

function fakeEventsSource() {
  const handlers = new Map<string, Set<EventHandler>>();
  const source: EventsSource = {
    subscribe(topic, handler) {
      let set = handlers.get(topic);
      if (!set) { set = new Set(); handlers.set(topic, set); }
      set.add(handler);
      return () => set!.delete(handler);
    },
  };
  return {
    source,
    emit: (topic: string, event: EventDto) => {
      for (const h of handlers.get(topic) ?? []) h(event);
    },
  };
}

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

function task(id: number, name: string) {
  return { id, project_id: 1, name, description: null, profiles: [], parameters: [], window: null };
}

describe("<TaskTree>", () => {
  it("shows a placeholder when no project is selected", () => {
    const useStore = createTabsStore();
    render(<TaskTree useStore={useStore} />);
    expect(screen.getByText(/выберите проект/i)).toBeInTheDocument();
  });

  it("renders the task tree and opens a task tab on click", async () => {
    server.use(
      http.get(`${apiBase}/projects/1/tasks`, () =>
        HttpResponse.json([task(10, "strategies/trend_follower/train"), task(11, "report")]),
      ),
    );
    const useStore = createTabsStore();
    useStore.getState().setSelectedProject(1);
    render(<TaskTree useStore={useStore} />);

    await screen.findByText("strategies");
    expect(screen.getByRole("button", { name: "report" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "train" })).not.toBeInTheDocument();

    await userEvent.click(screen.getByText("strategies"));
    await userEvent.click(screen.getByText("trend_follower"));
    const leaf = screen.getByRole("button", { name: "train" });

    await userEvent.click(leaf);
    const tab = useStore.getState().tabs.find((t) => t.kind === "task");
    expect(tab).toMatchObject({ kind: "task", entityId: 10, title: "strategies/trend_follower/train" });
  });

  it("adds a task via TaskRegistered and updates name via TaskChanged", async () => {
    server.use(
      http.get(`${apiBase}/projects/1/tasks`, () => HttpResponse.json([task(10, "train")])),
    );
    const useStore = createTabsStore();
    useStore.getState().setSelectedProject(1);
    const { source, emit } = fakeEventsSource();
    render(
      <EventsProvider client={source}>
        <TaskTree useStore={useStore} />
      </EventsProvider>,
    );

    expect(await screen.findByRole("button", { name: "train" })).toBeInTheDocument();

    act(() => { emit("project/1", { kind: "TaskRegistered", task: task(11, "report") as never }); });
    expect(await screen.findByRole("button", { name: "report" })).toBeInTheDocument();

    act(() => { emit("project/1", { kind: "TaskChanged", task: { ...task(10, "train"), name: "train_v2" } as never }); });
    expect(await screen.findByRole("button", { name: "train_v2" })).toBeInTheDocument();
  });

  it("opens a task-new tab scoped to the selected project via the + button", async () => {
    server.use(http.get(`${apiBase}/projects/1/tasks`, () => HttpResponse.json([])));
    const useStore = createTabsStore();
    useStore.getState().setSelectedProject(1);
    render(<TaskTree useStore={useStore} />);

    await waitFor(() => expect(screen.getByText(/нет задач/i)).toBeInTheDocument());
    await userEvent.click(screen.getByRole("button", { name: /задача/i }));

    const tab = useStore.getState().tabs.find((t) => t.kind === "task-new");
    expect(tab).toMatchObject({ kind: "task-new", entityId: 1 });
  });
});
