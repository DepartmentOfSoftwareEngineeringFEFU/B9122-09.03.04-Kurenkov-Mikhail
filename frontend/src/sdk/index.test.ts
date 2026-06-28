// @vitest-environment node
import { describe, it, expect, vi, beforeAll, afterAll, afterEach } from "vitest";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { createSdk } from "./index";
import type { WebSocketLike } from "../realtime/eventsClient";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

const BASE = "http://sdk.test";
const ctx = { apiBase: BASE, token: "run-scoped", taskId: 7, projectId: 3, runId: 5 };

describe("window SDK", () => {
  it("exposes the context", () => {
    expect(createSdk(ctx).context.taskId).toBe(7);
  });

  it("lists runs for the context task by default with bearer token", async () => {
    let auth: string | null = null;
    server.use(
      http.get(`${BASE}/tasks/7/runs`, ({ request }) => {
        auth = request.headers.get("authorization");
        return HttpResponse.json([{ id: 1, task_id: 7 }]);
      }),
    );
    const runs = await createSdk(ctx).listRuns();
    expect(auth).toBe("Bearer run-scoped");
    expect(runs).toHaveLength(1);
  });

  it("reads a version", async () => {
    server.use(
      http.get(`${BASE}/artifacts/9/versions/2`, () =>
        HttpResponse.json({ number: 2, entries: [], metadata: {} }),
      ),
    );
    const v = await createSdk(ctx).getVersion(9, 2);
    expect(v.number).toBe(2);
  });

  it("manages a run (stop)", async () => {
    let hit = false;
    server.use(
      http.post(`${BASE}/runs/5/stop`, () => {
        hit = true;
        return new HttpResponse(null, { status: 204 });
      }),
    );
    await createSdk(ctx).stopRun(5);
    expect(hit).toBe(true);
  });
});

// EventsClient откладывает первый коннект на тик; в тестах прогоняем его сразу.
const runNow = (cb: () => void): ReturnType<typeof setTimeout> => {
  cb();
  return 0 as unknown as ReturnType<typeof setTimeout>;
};

class FakeSocket implements WebSocketLike {
  static OPEN = 1;
  readyState = 0;
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((ev: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  sent: unknown[] = [];

  constructor(readonly url: string) {}

  send(data: string): void {
    this.sent.push(JSON.parse(data));
  }
  close(): void {}
  open(): void {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.();
  }
  receive(msg: unknown): void {
    this.onmessage?.({ data: JSON.stringify(msg) });
  }
}

describe("window SDK events", () => {
  it("opens /events with the context's apiBase and token", () => {
    const sockets: FakeSocket[] = [];
    const sdk = createSdk(ctx, {
      createSocket: (url) => {
        const s = new FakeSocket(url);
        sockets.push(s);
        return s;
      },
      schedule: runNow,
    });

    sdk.events.subscribe("run/5", () => {});
    expect(sockets[0]!.url).toBe("ws://sdk.test/events?token=run-scoped");
  });

  it("forwards events for the subscribed topic and stops on unsubscribe", () => {
    const sockets: FakeSocket[] = [];
    const sdk = createSdk(ctx, {
      createSocket: (url) => {
        const s = new FakeSocket(url);
        sockets.push(s);
        return s;
      },
      schedule: runNow,
    });

    const handler = vi.fn();
    const unsub = sdk.events.subscribe("run/5", handler);
    sockets[0]!.open();

    const event = { kind: "RunChanged", run: { id: 5 } };
    sockets[0]!.receive({ type: "Event", topic: "run/5", event });
    expect(handler).toHaveBeenCalledWith(event);

    unsub();
    sockets[0]!.receive({ type: "Event", topic: "run/5", event });
    expect(handler).toHaveBeenCalledTimes(1);
  });
});

describe("window SDK bus", () => {
  it("opens /bus with the context's apiBase, token and project", () => {
    const sockets: FakeSocket[] = [];
    const sdk = createSdk(
      ctx,
      {},
      {
        createSocket: (url) => {
          const s = new FakeSocket(url);
          sockets.push(s);
          return s;
        },
        schedule: runNow,
      },
    );

    sdk.bus.subscribe("ohlcv/demo", () => {});
    expect(sockets[0]!.url).toBe("ws://sdk.test/bus?token=run-scoped&project=3");
  });

  it("forwards bus messages for the subscribed topic and stops on unsubscribe", () => {
    const sockets: FakeSocket[] = [];
    const sdk = createSdk(
      ctx,
      {},
      {
        createSocket: (url) => {
          const s = new FakeSocket(url);
          sockets.push(s);
          return s;
        },
        schedule: runNow,
      },
    );

    const handler = vi.fn();
    const unsub = sdk.bus.subscribe("ohlcv/demo", handler);
    sockets[0]!.open();

    sockets[0]!.receive({
      type: "Message",
      topic: "ohlcv/demo",
      payload: { close: 1 },
      run_id: 5,
      ts: 1000,
    });
    expect(handler).toHaveBeenCalledWith({ close: 1 }, { runId: 5, ts: 1000 });

    unsub();
    sockets[0]!.receive({
      type: "Message",
      topic: "ohlcv/demo",
      payload: { close: 2 },
      run_id: 5,
      ts: 1001,
    });
    expect(handler).toHaveBeenCalledTimes(1);
  });

  it("publishes a message, connecting on demand", () => {
    const sockets: FakeSocket[] = [];
    const sdk = createSdk(
      ctx,
      {},
      {
        createSocket: (url) => {
          const s = new FakeSocket(url);
          sockets.push(s);
          return s;
        },
        schedule: runNow,
      },
    );

    sdk.bus.publish("ohlcv/demo", { close: 1 });
    sockets[0]!.open();
    expect(sockets[0]!.sent).toEqual([
      { type: "Publish", topic: "ohlcv/demo", payload: { close: 1 } },
    ]);
  });
});
