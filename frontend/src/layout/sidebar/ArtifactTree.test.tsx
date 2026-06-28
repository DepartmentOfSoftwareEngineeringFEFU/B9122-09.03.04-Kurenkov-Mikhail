// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { ArtifactTree } from "./ArtifactTree";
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

describe("<ArtifactTree>", () => {
  it("shows a placeholder when no project is selected", () => {
    const useStore = createTabsStore();
    render(<ArtifactTree useStore={useStore} />);
    expect(screen.getByText(/выберите проект/i)).toBeInTheDocument();
  });

  it("renders the artifact tree and opens an artifact tab on click", async () => {
    server.use(
      http.get(`${apiBase}/projects/1/artifacts`, () =>
        HttpResponse.json([
          { id: 20, project_id: 1, name: "strategies/trend_follower/model" },
          { id: 21, project_id: 1, name: "report" },
        ]),
      ),
    );
    const useStore = createTabsStore();
    useStore.getState().setSelectedProject(1);
    render(<ArtifactTree useStore={useStore} />);

    await screen.findByText("strategies");
    expect(screen.getByRole("button", { name: "report" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "model" })).not.toBeInTheDocument();

    await userEvent.click(screen.getByText("strategies"));
    await userEvent.click(screen.getByText("trend_follower"));
    const leaf = screen.getByRole("button", { name: "model" });

    await userEvent.click(leaf);
    const tab = useStore.getState().tabs.find((t) => t.kind === "artifact");
    expect(tab).toMatchObject({ kind: "artifact", entityId: 20, title: "strategies/trend_follower/model" });
  });

  it("adds an artifact via ArtifactCreated event", async () => {
    server.use(http.get(`${apiBase}/projects/1/artifacts`, () => HttpResponse.json([])));
    const useStore = createTabsStore();
    useStore.getState().setSelectedProject(1);
    const { source, emit } = fakeEventsSource();
    render(
      <EventsProvider client={source}>
        <ArtifactTree useStore={useStore} />
      </EventsProvider>,
    );
    expect(await screen.findByText(/нет артефактов/i)).toBeInTheDocument();

    act(() => {
      emit("project/1", { kind: "ArtifactCreated", artifact: { id: 20, project_id: 1, name: "model" } as never });
    });
    expect(await screen.findByRole("button", { name: "model" })).toBeInTheDocument();
  });

  it("shows an empty state when the project has no artifacts", async () => {
    server.use(http.get(`${apiBase}/projects/1/artifacts`, () => HttpResponse.json([])));
    const useStore = createTabsStore();
    useStore.getState().setSelectedProject(1);
    render(<ArtifactTree useStore={useStore} />);

    expect(await screen.findByText(/нет артефактов/i)).toBeInTheDocument();
  });
});
