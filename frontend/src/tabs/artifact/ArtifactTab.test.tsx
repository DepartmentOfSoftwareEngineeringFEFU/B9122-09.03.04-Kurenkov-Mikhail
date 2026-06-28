// @vitest-environment jsdom
import {
  describe,
  it,
  expect,
  beforeAll,
  afterAll,
  afterEach,
  vi,
} from "vitest";
import { render, screen, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { ArtifactTab } from "./ArtifactTab";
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

function setupHandlers() {
  server.use(
    http.get(`${apiBase}/artifacts/7/versions`, () =>
      HttpResponse.json([
        { number: 1, entries: [], metadata: {} },
        { number: 2, entries: [], metadata: {} },
      ]),
    ),
    http.get(`${apiBase}/artifacts/7/aliases`, () =>
      HttpResponse.json([{ name: "latest", number: 2, is_system: true }]),
    ),
  );
}

function openArtifactTab() {
  const useStore = createTabsStore();
  useStore
    .getState()
    .openTab({
      id: "artifact:7",
      kind: "artifact",
      title: "datasets",
      entityId: 7,
    });
  return useStore;
}

describe("<ArtifactTab>", () => {
  it("lists versions sorted by number descending with alias chips", async () => {
    setupHandlers();
    const useStore = openArtifactTab();
    const tab = useStore.getState().tabs[0];
    render(<ArtifactTab tab={tab} useStore={useStore} />);

    const v2 = await screen.findByText("v2");
    const v1 = screen.getByText("v1");
    expect(
      v2.compareDocumentPosition(v1) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(screen.getByText("latest")).toBeInTheDocument();
  });

  it("drills into a version with a breadcrumb on click", async () => {
    setupHandlers();
    const useStore = openArtifactTab();
    const tab = useStore.getState().tabs[0];
    render(<ArtifactTab tab={tab} useStore={useStore} />);

    await screen.findByText("v2");
    await userEvent.click(screen.getByText("v2"));

    const updated = useStore.getState().tabs[0];
    expect(updated.view).toEqual({ kind: "version", entityId: 2 });
    expect(updated.breadcrumb).toEqual([
      { kind: "artifact", id: 7, title: "datasets" },
    ]);
  });

  it("applies VersionRegistered/AliasChanged events from the events context", async () => {
    setupHandlers();
    const useStore = openArtifactTab();
    const tab = useStore.getState().tabs[0];
    const { source, emit } = fakeEventsSource();
    render(
      <EventsProvider client={source}>
        <ArtifactTab tab={tab} useStore={useStore} />
      </EventsProvider>,
    );

    expect(await screen.findByText("v2")).toBeInTheDocument();
    expect(screen.getByText("latest")).toBeInTheDocument();

    act(() => {
      emit("artifact/7", {
        kind: "VersionRegistered",
        artifact_id: 7,
        version: { number: 3, entries: [], metadata: {} } as never,
      });
    });
    expect(await screen.findByText("v3")).toBeInTheDocument();

    act(() => {
      emit("artifact/7", {
        kind: "AliasChanged",
        artifact_id: 7,
        alias: { name: "stable", number: 2, is_system: false } as never,
      });
    });
    expect(await screen.findByText("stable")).toBeInTheDocument();
  });

  it("deletes a version after confirmation", async () => {
    setupHandlers();
    let deleted = "";
    server.use(
      http.delete(`${apiBase}/artifacts/7/versions/:n`, ({ params }) => {
        deleted = params.n as string;
        return new HttpResponse(null, { status: 204 });
      }),
    );
    vi.stubGlobal("confirm", () => true);
    const useStore = openArtifactTab();
    const tab = useStore.getState().tabs[0];
    render(<ArtifactTab tab={tab} useStore={useStore} />);

    await screen.findByText("v1");
    await userEvent.click(screen.getByLabelText("удалить версию v1"));
    expect(deleted).toBe("1");
    expect(screen.queryByText("v1")).not.toBeInTheDocument();
    vi.unstubAllGlobals();
  });

  it("deletes the artifact and closes the tab after confirmation", async () => {
    setupHandlers();
    let deleted = false;
    server.use(
      http.delete(`${apiBase}/artifacts/7`, () => {
        deleted = true;
        return new HttpResponse(null, { status: 204 });
      }),
    );
    vi.stubGlobal("confirm", () => true);
    const useStore = openArtifactTab();
    const tab = useStore.getState().tabs[0];
    render(<ArtifactTab tab={tab} useStore={useStore} />);

    await screen.findByText("v2");
    await userEvent.click(screen.getByText("удалить артефакт"));
    expect(deleted).toBe(true);
    expect(useStore.getState().tabs).toHaveLength(0);
    vi.unstubAllGlobals();
  });

  it("shows an empty state when there are no versions", async () => {
    server.use(
      http.get(`${apiBase}/artifacts/7/versions`, () => HttpResponse.json([])),
      http.get(`${apiBase}/artifacts/7/aliases`, () => HttpResponse.json([])),
    );
    const useStore = openArtifactTab();
    const tab = useStore.getState().tabs[0];
    render(<ArtifactTab tab={tab} useStore={useStore} />);

    expect(await screen.findByText(/нет версий/)).toBeInTheDocument();
  });
});
