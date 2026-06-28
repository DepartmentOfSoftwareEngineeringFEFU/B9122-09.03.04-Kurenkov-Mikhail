// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { RepoList } from "./RepoList";
import { createTabsStore } from "../../store/tabs";
import { apiBase } from "../../api/config";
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

describe("<RepoList>", () => {
  it("renders connected repos with a folding file tree, collapsed by default", async () => {
    server.use(
      http.get(`${apiBase}/repos`, () =>
        HttpResponse.json([
          { id: 1, name: "demo", root_path: "/repos/demo", current_commit: "abc", status: "connected" },
          { id: 2, name: "stale", root_path: "/repos/stale", current_commit: "def", status: "disconnected" },
        ]),
      ),
      http.get(`${apiBase}/repos/1/tree`, () =>
        HttpResponse.json(["Containerfile", "src/main.rs"]),
      ),
    );
    render(<RepoList useStore={createTabsStore()} />);

    expect(await screen.findByText("demo")).toBeInTheDocument();
    expect(screen.queryByText("stale")).not.toBeInTheDocument();

    expect(await screen.findByText("Containerfile")).toBeInTheDocument();
    expect(screen.getByText("src")).toBeInTheDocument();
    expect(screen.queryByText("main.rs")).not.toBeInTheDocument();

    await userEvent.click(screen.getByText("src"));
    expect(screen.getByText("main.rs")).toBeInTheDocument();
  });

  it("shows an empty state when there are no connected repos", async () => {
    server.use(http.get(`${apiBase}/repos`, () => HttpResponse.json([])));
    render(<RepoList useStore={createTabsStore()} />);

    expect(await screen.findByText(/нет репозиториев/i)).toBeInTheDocument();
  });

  it("adds and removes repos via RepoConnected/RepoDisconnected events", async () => {
    server.use(
      http.get(`${apiBase}/repos`, () => HttpResponse.json([])),
      http.get(`${apiBase}/repos/1/tree`, () => HttpResponse.json([])),
    );
    const { source, emit } = fakeEventsSource();
    render(
      <EventsProvider client={source}>
        <RepoList useStore={createTabsStore()} />
      </EventsProvider>,
    );
    expect(await screen.findByText(/нет репозиториев/i)).toBeInTheDocument();

    act(() => {
      emit("repos", {
        kind: "RepoConnected",
        repo: { id: 1, name: "demo", root_path: "/r", current_commit: "abc", status: "connected" } as never,
      });
    });
    expect(await screen.findByText("demo")).toBeInTheDocument();

    act(() => { emit("repos", { kind: "RepoDisconnected", id: 1 }); });
    expect(await screen.findByText(/нет репозиториев/i)).toBeInTheDocument();
  });
});
