// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { TabPanel } from "./TabPanel";
import { createTabsStore } from "../store/tabs";
import { apiBase } from "../api/config";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

function taskResponse() {
  return {
    id: 10,
    project_id: 1,
    name: "train",
    description: null,
    profiles: ["release"],
    parameters: [],
    window: null,
  };
}

function run() {
  return {
    id: 5,
    uuid: "u5",
    task_id: 10,
    task_run_number: 5,
    image_id: null,
    profile: "release",
    commit: "abc",
    status: "succeeded",
    is_dirty: false,
    is_reproducible: true,
    parameters: {},
    started_at: null,
    finished_at: null,
    initiator: null,
    outputs: [],
  };
}

function image() {
  return {
    id: 3,
    uuid: "img-u3",
    task_id: 10,
    task_image_number: 3,
    profile: "release",
    context_hash: "h",
    image_ref: "ref",
    commit: "0123456789abcdef",
    status: "ready",
    aliases: [],
    started_at: null,
    finished_at: null,
  };
}

describe("<TabPanel>", () => {
  it("shows an empty state when there is no active tab", () => {
    const useStore = createTabsStore();
    render(<TabPanel useStore={useStore} />);
    expect(screen.getByText(/нет открытых вкладок/i)).toBeInTheDocument();
  });

  it("renders ImageTab for a drilled-down image with a back breadcrumb", async () => {
    server.use(
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
      http.get(`${apiBase}/tasks/10/runs`, () => HttpResponse.json([])),
      http.get(`${apiBase}/tasks/10/images`, () => HttpResponse.json([])),
      http.get(`${apiBase}/images/3`, () => HttpResponse.json(image())),
      http.get(`${apiBase}/images/3/logs`, () => HttpResponse.json({ lines: [] })),
    );
    const useStore = createTabsStore();
    useStore.setState({
      tabs: [
        {
          id: "task:10",
          kind: "task",
          title: "train",
          entityId: 10,
          view: { kind: "image", entityId: 3 },
          breadcrumb: [{ kind: "task", id: 10, title: "train" }],
        },
      ],
      activeTabId: "task:10",
    });
    render(<TabPanel useStore={useStore} />);

    expect(await screen.findByText("образ #3")).toBeInTheDocument();
    const back = screen.getByRole("button", { name: /train/i });

    await userEvent.click(back);

    const tab = useStore.getState().tabs[0];
    expect(tab.view).toBeUndefined();
    expect(tab.breadcrumb).toEqual([]);
  });

  it("renders ArtifactTab for kind 'artifact' and drills into VersionPanel", async () => {
    server.use(
      http.get(`${apiBase}/artifacts/7/versions`, () =>
        HttpResponse.json([{ number: 2, entries: [], metadata: {} }]),
      ),
      http.get(`${apiBase}/artifacts/7/aliases`, () => HttpResponse.json([])),
      http.get(`${apiBase}/artifacts/7/versions/2`, () =>
        HttpResponse.json({ number: 2, entries: [], metadata: {} }),
      ),
    );
    const useStore = createTabsStore();
    useStore.setState({
      tabs: [{ id: "artifact:7", kind: "artifact", title: "datasets", entityId: 7 }],
      activeTabId: "artifact:7",
    });
    render(<TabPanel useStore={useStore} />);

    expect(await screen.findByText("v2")).toBeInTheDocument();
    await userEvent.click(screen.getByText("v2"));

    expect(await screen.findByText("версия v2")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /datasets/i })).toBeInTheDocument();
  });

  it("renders TaskTab for kind 'task'", async () => {
    server.use(
      http.get(`${apiBase}/tasks/10`, () => HttpResponse.json(taskResponse())),
      http.get(`${apiBase}/tasks/10/runs`, () => HttpResponse.json([])),
      http.get(`${apiBase}/tasks/10/images`, () => HttpResponse.json([])),
    );
    const useStore = createTabsStore();
    useStore.setState({
      tabs: [{ id: "task:10", kind: "task", title: "train", entityId: 10 }],
      activeTabId: "task:10",
    });
    render(<TabPanel useStore={useStore} />);

    expect(await screen.findByText(/Запуски/i)).toBeInTheDocument();
  });

  it("renders RunView for a drilled-down run with a back breadcrumb", async () => {
    server.use(
      http.get(`${apiBase}/runs/5`, () => HttpResponse.json(run())),
      http.get(`${apiBase}/runs/5/logs`, () => HttpResponse.json({ lines: [] })),
    );
    const useStore = createTabsStore();
    useStore.setState({
      tabs: [
        {
          id: "task:10",
          kind: "task",
          title: "train",
          entityId: 10,
          view: { kind: "run", entityId: 5 },
          breadcrumb: [{ kind: "task", id: 10, title: "train" }],
        },
      ],
      activeTabId: "task:10",
    });
    render(<TabPanel useStore={useStore} />);

    expect(await screen.findByText(/запуск #5/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /train/i })).toBeInTheDocument();
  });
});
