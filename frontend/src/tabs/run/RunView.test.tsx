// @vitest-environment jsdom
import { describe, it, expect, vi, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { RunView } from "./RunView";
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
      if (!set) {
        set = new Set();
        handlers.set(topic, set);
      }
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

// Запуск подтягивает свой образ (#9); тесты без явного образа получают готовый по умолчанию.
const server = setupServer(
  http.get(`${apiBase}/images/:id`, ({ params }) =>
    HttpResponse.json({
      id: Number(params.id),
      task_id: 10,
      profile: "release",
      context_hash: "h",
      image_ref: "ref",
      commit: "0123456789abcdef",
      status: "ready",
      aliases: [],
      started_at: null,
      finished_at: null,
    }),
  ),
);
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

function run(overrides: Record<string, unknown> = {}) {
  return {
    id: 5,
    uuid: "u5",
    task_id: 10,
    task_run_number: 5,
    image_id: 3,
    profile: "release",
    commit: "0123456789abcdef",
    status: "succeeded",
    is_dirty: false,
    is_reproducible: true,
    parameters: { epochs: 5 },
    started_at: 1700000000,
    finished_at: 1700000100,
    initiator: null,
    outputs: [
      { version_id: 1, artifact_name: "ml/model", number: 1 },
      { version_id: 2, artifact_name: "ml/dataset", number: 1 },
    ],
    ...overrides,
  };
}

function taskResponse(overrides: Record<string, unknown> = {}) {
  return {
    id: 10,
    project_id: 1,
    name: "train",
    description: null,
    profiles: ["release"],
    parameters: [],
    window: null,
    ...overrides,
  };
}

function openTaskTab() {
  const useStore = createTabsStore();
  useStore.getState().openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
  return useStore;
}

describe("<RunView>", () => {
  it("renders run context, parameters and log", async () => {
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run())),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: ["line one", "line two"] })),
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
    );
    const useStore = openTaskTab();
    const tab = useStore.getState().tabs[0];
    render(<RunView tab={tab} entityId={5} useStore={useStore} />);

    expect(await screen.findByText("succeeded")).toBeInTheDocument();
    expect(screen.getByText("release")).toBeInTheDocument();
    expect(screen.getByText("0123456789")).toBeInTheDocument();
    expect(screen.getByText("#3")).toBeInTheDocument();
    // Выходы свёрнуты по умолчанию — разворачиваем перед проверкой.
    await userEvent.click(screen.getByRole("button", { name: "выходы" }));
    expect(screen.getByText("ml/model v1")).toBeInTheDocument();
    expect(screen.getByText("ml/dataset v1")).toBeInTheDocument();
    expect(screen.getByText("5")).toBeInTheDocument(); // epochs
    expect(screen.getByText(/line one/)).toBeInTheDocument();
    expect(screen.getByText(/line two/)).toBeInTheDocument();
  });

  it("shows a user initiator in the context", async () => {
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run({ initiator: { kind: "user", id: 7 } }))),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: [] })),
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
    );
    const useStore = openTaskTab();
    const tab = useStore.getState().tabs[0];
    render(<RunView tab={tab} entityId={5} useStore={useStore} />);

    expect(await screen.findByText("пользователь #7")).toBeInTheDocument();
  });

  it("shows a run initiator in the context", async () => {
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run({ initiator: { kind: "run", id: 4 } }))),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: [] })),
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
    );
    const useStore = openTaskTab();
    const tab = useStore.getState().tabs[0];
    render(<RunView tab={tab} entityId={5} useStore={useStore} />);

    expect(await screen.findByText("запуск #4")).toBeInTheDocument();
  });

  it("stops a running run and refetches its status", async () => {
    let status = "running";
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run({ status }))),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: [] })),
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
      http.post(`${apiBase}/runs/5/stop`, () => {
        status = "cancelled";
        return new HttpResponse(null, { status: 204 });
      }),
    );
    const useStore = openTaskTab();
    const tab = useStore.getState().tabs[0];
    render(<RunView tab={tab} entityId={5} useStore={useStore} />);

    expect(await screen.findByText("running")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /stop/i }));

    expect(await screen.findByText("cancelled")).toBeInTheDocument();
  });

  it("restarts a finished run and drills into the new run with a breadcrumb", async () => {
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run())),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: [] })),
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
      http.post(`${apiBase}/runs/5/restart`, () => HttpResponse.json(run({ id: 6, status: "queued" }))),
    );
    const useStore = openTaskTab();
    useStore.getState().pushView("task:10", { kind: "run", entityId: 5 }, { kind: "task", id: 10, title: "train" });
    const tab = useStore.getState().tabs[0];
    render(<RunView tab={tab} entityId={5} useStore={useStore} />);

    await screen.findByText("succeeded");
    await userEvent.click(screen.getByRole("button", { name: /restart/i }));

    await vi.waitFor(() => {
      const updated = useStore.getState().tabs[0];
      expect(updated.view).toEqual({ kind: "run", entityId: 6 });
      expect(updated.breadcrumb).toEqual([
        { kind: "task", id: 10, title: "train" },
        { kind: "run", id: 5, title: "запуск #5" },
      ]);
    });
  });

  it("applies live RunChanged/RunLogs events from the events context", async () => {
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run({ status: "running" }))),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: ["line one"] })),
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
    );
    const useStore = openTaskTab();
    const tab = useStore.getState().tabs[0];
    const { source, emit } = fakeEventsSource();
    render(
      <EventsProvider client={source}>
        <RunView tab={tab} entityId={5} useStore={useStore} />
      </EventsProvider>,
    );

    expect(await screen.findByText("running")).toBeInTheDocument();
    expect(screen.getByText(/line one/)).toBeInTheDocument();

    act(() => {
      emit("run/5", { kind: "RunChanged", run: run({ status: "succeeded" }) as never });
      emit("run/5", { kind: "RunLogs", run_id: 5, lines: ["line two"] });
    });

    expect(await screen.findByText("succeeded")).toBeInTheDocument();
    expect(screen.getByText(/line one/)).toBeInTheDocument();
    expect(screen.getByText(/line two/)).toBeInTheDocument();
  });

  it("surfaces a still-building image with a link into the image tab", async () => {
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run({ status: "queued", image_id: 3 }))),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: [] })),
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
      http.get(`${apiBase}/images/3`, () =>
        HttpResponse.json({
          id: 3,
          uuid: "img-u3",
          task_id: 10,
          task_image_number: 3,
          profile: "release",
          context_hash: "h",
          image_ref: null,
          commit: "0123456789abcdef",
          status: "building",
          aliases: [],
          started_at: null,
          finished_at: null,
        }),
      ),
    );
    const useStore = openTaskTab();
    const tab = useStore.getState().tabs[0];
    render(<RunView tab={tab} entityId={5} useStore={useStore} />);

    expect(await screen.findByText(/образ собирается/i)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /открыть образ/i }));
    expect(useStore.getState().tabs[0].view).toEqual({ kind: "image", entityId: 3 });
  });

  it("renders the task window when the task defines one", async () => {
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run())),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: [] })),
      http.get(`${apiBase}/tasks/10`, () =>
        HttpResponse.json(taskResponse({ window: { url: "./window/dist/index.js", element: "task-window" } })),
      ),
    );
    const useStore = openTaskTab();
    const tab = useStore.getState().tabs[0];
    render(<RunView tab={tab} entityId={5} useStore={useStore} />);

    expect(await screen.findByText("Окно задачи")).toBeInTheDocument();
    expect(await screen.findByText(/окно · task-window/)).toBeInTheDocument();
  });
});
