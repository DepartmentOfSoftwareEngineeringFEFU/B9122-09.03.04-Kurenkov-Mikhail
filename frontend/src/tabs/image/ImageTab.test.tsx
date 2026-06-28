// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, act, fireEvent } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { ImageTab } from "./ImageTab";
import { apiBase } from "../../api/config";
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

function image(overrides: Record<string, unknown> = {}) {
  return {
    id: 3,
    uuid: "img-u3",
    task_id: 10,
    task_image_number: 3,
    profile: "release",
    context_hash: "h",
    image_ref: "registry/qflow/train:release",
    commit: "0123456789abcdef",
    status: "ready",
    aliases: ["latest-release"],
    started_at: 1700000000,
    finished_at: 1700000100,
    ...overrides,
  };
}

describe("<ImageTab>", () => {
  it("renders image context, aliases and build log", async () => {
    server.use(
      http.get(`${apiBase}/images/3`, () => HttpResponse.json(image())),
      http.get(`${apiBase}/images/3/logs`, () =>
        HttpResponse.json({ lines: ["step 1", "step 2"] }),
      ),
    );
    render(<ImageTab entityId={3} />);

    expect(await screen.findByText("ready")).toBeInTheDocument();
    expect(screen.getByText("release")).toBeInTheDocument();
    expect(screen.getByText("0123456789")).toBeInTheDocument();
    expect(screen.getByText("latest-release")).toBeInTheDocument();
    expect(screen.getByText(/step 1/)).toBeInTheDocument();
    expect(screen.getByText(/step 2/)).toBeInTheDocument();
  });

  it("applies live ImageChanged/ImageLogs events from the events context", async () => {
    server.use(
      http.get(`${apiBase}/images/3`, () =>
        HttpResponse.json(image({ status: "building" })),
      ),
      http.get(`${apiBase}/images/3/logs`, () =>
        HttpResponse.json({ lines: ["step 1"] }),
      ),
    );
    const { source, emit } = fakeEventsSource();
    render(
      <EventsProvider client={source}>
        <ImageTab entityId={3} />
      </EventsProvider>,
    );

    expect(await screen.findByText("building")).toBeInTheDocument();
    expect(screen.getByText(/step 1/)).toBeInTheDocument();

    act(() => {
      emit("image/3", {
        kind: "ImageChanged",
        image: image({ status: "ready" }) as never,
      });
      emit("image/3", { kind: "ImageLogs", image_id: 3, lines: ["step 2"] });
    });

    expect(await screen.findByText("ready")).toBeInTheDocument();
    expect(screen.getByText(/step 1/)).toBeInTheDocument();
    expect(screen.getByText(/step 2/)).toBeInTheDocument();
  });

  it("adds and removes an alias via the editor", async () => {
    let aliases = ["latest-release"];
    let posted = "";
    let deleted = "";
    server.use(
      http.get(`${apiBase}/images/3`, () =>
        HttpResponse.json(image({ aliases })),
      ),
      http.get(`${apiBase}/images/3/logs`, () =>
        HttpResponse.json({ lines: [] }),
      ),
      http.post(`${apiBase}/images/3/aliases`, async ({ request }) => {
        const body = (await request.json()) as { name: string };
        posted = body.name;
        aliases = [...aliases, body.name];
        return new HttpResponse(null, { status: 204 });
      }),
      http.delete(`${apiBase}/images/3/aliases/:name`, ({ params }) => {
        deleted = params.name as string;
        aliases = aliases.filter((a) => a !== deleted);
        return new HttpResponse(null, { status: 204 });
      }),
    );
    render(<ImageTab entityId={3} />);

    await screen.findByText("latest-release");
    fireEvent.change(screen.getByLabelText("новый алиас"), {
      target: { value: "prod" },
    });
    fireEvent.click(screen.getByText("+ алиас"));
    expect(await screen.findByText("prod")).toBeInTheDocument();
    expect(posted).toBe("prod");

    fireEvent.click(screen.getByLabelText("удалить алиас latest-release"));
    await act(async () => {});
    expect(deleted).toBe("latest-release");
  });

  it("renders without aliases and with an empty log", async () => {
    server.use(
      http.get(`${apiBase}/images/4`, () =>
        HttpResponse.json(image({ id: 4, aliases: [], status: "building" })),
      ),
      http.get(`${apiBase}/images/4/logs`, () =>
        HttpResponse.json({ lines: [] }),
      ),
    );
    render(<ImageTab entityId={4} />);

    expect(await screen.findByText("building")).toBeInTheDocument();
    expect(screen.getByText(/журнал пуст/)).toBeInTheDocument();
  });

  it("stops a building image via the Stop button", async () => {
    let cancelled = false;
    server.use(
      http.get(`${apiBase}/images/4`, () =>
        HttpResponse.json(
          image({ id: 4, aliases: [], status: cancelled ? "failed" : "building" }),
        ),
      ),
      http.get(`${apiBase}/images/4/logs`, () =>
        HttpResponse.json({ lines: [] }),
      ),
      http.post(`${apiBase}/images/4/cancel`, () => {
        cancelled = true;
        return new HttpResponse(null, { status: 204 });
      }),
    );
    render(<ImageTab entityId={4} />);

    const stop = await screen.findByRole("button", { name: "Stop" });
    expect(stop).toBeEnabled();
    fireEvent.click(stop);

    expect(await screen.findByText("failed")).toBeInTheDocument();
  });

  it("disables the Stop button for a ready image", async () => {
    server.use(
      http.get(`${apiBase}/images/3`, () => HttpResponse.json(image())),
      http.get(`${apiBase}/images/3/logs`, () =>
        HttpResponse.json({ lines: [] }),
      ),
    );
    render(<ImageTab entityId={3} />);

    expect(await screen.findByRole("button", { name: "Stop" })).toBeDisabled();
  });
});
