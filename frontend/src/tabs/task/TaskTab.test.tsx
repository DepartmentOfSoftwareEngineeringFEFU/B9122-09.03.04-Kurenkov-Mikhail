// @vitest-environment jsdom
import {
  describe,
  it,
  expect,
  vi,
  beforeAll,
  afterAll,
  afterEach,
} from "vitest";
import { render, screen, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { TaskTab } from "./TaskTab";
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

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

function taskResponse() {
  return {
    id: 10,
    project_id: 1,
    name: "train",
    description: "обучение модели",
    profiles: ["release"],
    parameters: [],
    window: null,
  };
}

function run(overrides: Record<string, unknown> = {}) {
  return {
    id: 1,
    uuid: "u1",
    task_id: 10,
    task_run_number: 1,
    image_id: null,
    profile: "release",
    commit: "0123456789abcdef",
    status: "succeeded",
    is_dirty: false,
    is_reproducible: true,
    parameters: {},
    started_at: 1700000000,
    finished_at: 1700000100,
    initiator: null,
    outputs: [],
    ...overrides,
  };
}

function image(overrides: Record<string, unknown> = {}) {
  return {
    id: 1,
    uuid: "img-u1",
    task_id: 10,
    task_image_number: 1,
    profile: "release",
    context_hash: "h",
    image_ref: "ref",
    commit: "0123456789abcdef",
    status: "ready",
    aliases: ["latest-release"],
    started_at: null,
    finished_at: null,
    ...overrides,
  };
}

function setupHandlers() {
  server.use(
    http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
    http.get(`${apiBase}/tasks/10/runs`, () => HttpResponse.json([run()])),
    http.get(`${apiBase}/tasks/10/images`, () => HttpResponse.json([image()])),
  );
}

describe("<TaskTab>", () => {
  it("loads and renders the task, its images and runs", async () => {
    setupHandlers();
    const useStore = createTabsStore();
    useStore
      .getState()
      .openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
    const tab = useStore.getState().tabs[0];
    render(<TaskTab tab={tab} useStore={useStore} />);

    expect(await screen.findByText("обучение модели")).toBeInTheDocument();
    expect(screen.getByText("succeeded")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: /образы/i }));
    expect(screen.getByText("ready")).toBeInTheDocument();
    expect(screen.getByText("latest-release")).toBeInTheDocument();
  });

  it("pushes a run view with breadcrumb when a run row is clicked", async () => {
    setupHandlers();
    const useStore = createTabsStore();
    useStore
      .getState()
      .openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
    const tab = useStore.getState().tabs[0];
    render(<TaskTab tab={tab} useStore={useStore} />);

    await screen.findByText("succeeded");
    await userEvent.click(screen.getByRole("button", { name: /succeeded/i }));

    const updated = useStore.getState().tabs[0];
    expect(updated.view).toEqual({ kind: "run", entityId: 1 });
    expect(updated.breadcrumb).toEqual([
      { kind: "task", id: 10, title: "train" },
    ]);
  });

  it("applies TaskChanged/RunCreated/ImageChanged events from the events context", async () => {
    setupHandlers();
    const useStore = createTabsStore();
    useStore
      .getState()
      .openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
    const tab = useStore.getState().tabs[0];
    const { source, emit } = fakeEventsSource();
    render(
      <EventsProvider client={source}>
        <TaskTab tab={tab} useStore={useStore} />
      </EventsProvider>,
    );

    expect(await screen.findByText("обучение модели")).toBeInTheDocument();

    act(() => {
      emit("task/10", {
        kind: "TaskChanged",
        task: { ...taskResponse(), description: "обновлённое описание" },
      });
    });
    expect(await screen.findByText("обновлённое описание")).toBeInTheDocument();

    act(() => {
      emit("task/10", {
        kind: "RunCreated",
        run: run({ id: 2, status: "queued" }) as never,
      });
    });
    expect(await screen.findByText("queued")).toBeInTheDocument();

    act(() => {
      emit("task/10", {
        kind: "ImageChanged",
        image: image({ id: 2, status: "building", aliases: [] }) as never,
      });
    });
    await userEvent.click(screen.getByRole("button", { name: /образы/i }));
    expect(await screen.findByText("building")).toBeInTheDocument();
  });

  it("lets the user pick which profile to build on the images sub-tab", async () => {
    server.use(
      http.get(`${apiBase}/tasks/10`, () =>
        HttpResponse.json({
          ...taskResponse(),
          profiles: ["release", "debug"],
        }),
      ),
      http.get(`${apiBase}/tasks/10/runs`, () => HttpResponse.json([])),
      http.get(`${apiBase}/tasks/10/images`, () => HttpResponse.json([])),
    );
    const useStore = createTabsStore();
    useStore
      .getState()
      .openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
    const tab = useStore.getState().tabs[0];
    render(<TaskTab tab={tab} useStore={useStore} />);

    await screen.findByText("обучение модели");
    await userEvent.click(screen.getByRole("button", { name: /образы/i }));

    const select = screen.getByLabelText(
      /профиль сборки/i,
    ) as HTMLSelectElement;
    expect(Array.from(select.options).map((o) => o.value)).toEqual([
      "release",
      "debug",
    ]);
  });

  it("deletes an image from the images sub-tab after confirmation", async () => {
    setupHandlers();
    let deleted = "";
    server.use(
      http.delete(`${apiBase}/images/:id`, ({ params }) => {
        deleted = params.id as string;
        return new HttpResponse(null, { status: 204 });
      }),
    );
    vi.stubGlobal("confirm", () => true);
    const useStore = createTabsStore();
    useStore
      .getState()
      .openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
    const tab = useStore.getState().tabs[0];
    render(<TaskTab tab={tab} useStore={useStore} />);

    await screen.findByText("обучение модели");
    await userEvent.click(screen.getByRole("button", { name: /образы/i }));
    await screen.findByText("ready");
    await userEvent.click(screen.getByLabelText(/удалить образ #1/));
    expect(deleted).toBe("1");
    await vi.waitFor(() => {
      expect(screen.queryByText("ready")).not.toBeInTheDocument();
    });
    vi.unstubAllGlobals();
  });

  it("deletes the task after confirmation and closes the tab", async () => {
    setupHandlers();
    let deleted = "";
    server.use(
      http.delete(`${apiBase}/tasks/:id`, ({ params }) => {
        deleted = params.id as string;
        return new HttpResponse(null, { status: 204 });
      }),
    );
    vi.stubGlobal("confirm", () => true);
    const useStore = createTabsStore();
    useStore
      .getState()
      .openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
    const tab = useStore.getState().tabs[0];
    render(<TaskTab tab={tab} useStore={useStore} />);

    await screen.findByText("обучение модели");
    await userEvent.click(screen.getByRole("button", { name: /удалить задачу/i }));

    expect(deleted).toBe("10");
    await vi.waitFor(() => {
      expect(useStore.getState().tabs).toHaveLength(0);
    });
    vi.unstubAllGlobals();
  });

  it("shows the server error when deleting a task with images/runs is refused", async () => {
    setupHandlers();
    server.use(
      http.delete(`${apiBase}/tasks/:id`, () =>
        HttpResponse.json(
          { code: "conflict", message: "у задачи 10 есть образы" },
          { status: 409 },
        ),
      ),
    );
    vi.stubGlobal("confirm", () => true);
    const useStore = createTabsStore();
    useStore
      .getState()
      .openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
    const tab = useStore.getState().tabs[0];
    render(<TaskTab tab={tab} useStore={useStore} />);

    await screen.findByText("обучение модели");
    await userEvent.click(screen.getByRole("button", { name: /удалить задачу/i }));

    expect(await screen.findByText("у задачи 10 есть образы")).toBeInTheDocument();
    expect(useStore.getState().tabs).toHaveLength(1);
    vi.unstubAllGlobals();
  });

  it("creates a run and drills into it", async () => {
    setupHandlers();
    server.use(
      http.post(`${apiBase}/tasks/10/runs`, () =>
        HttpResponse.json(run({ id: 99, status: "queued" })),
      ),
    );
    const useStore = createTabsStore();
    useStore
      .getState()
      .openTab({ id: "task:10", kind: "task", title: "train", entityId: 10 });
    const tab = useStore.getState().tabs[0];
    render(<TaskTab tab={tab} useStore={useStore} />);

    await screen.findByText("обучение модели");
    await userEvent.click(screen.getByRole("button", { name: /запустить/i }));

    await vi.waitFor(() => {
      expect(useStore.getState().tabs[0].view).toEqual({
        kind: "run",
        entityId: 99,
      });
    });
  });
});
