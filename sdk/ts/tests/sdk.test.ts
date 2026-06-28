import { describe, expect, it, vi } from "vitest";
import { busUrl, eventsUrl } from "../src/http.js";
import { BusClient } from "../src/bus.js";
import { createSdk } from "../src/sdk.js";
import type { WindowContext } from "../src/types.js";

// --- http helpers ---

describe("busUrl", () => {
  it("rewriting http→ws и добавляет query", () => {
    expect(busUrl("http://localhost:8080", "tok", 1)).toBe(
      "ws://localhost:8080/bus?token=tok&project=1",
    );
  });

  it("rewriting https→wss", () => {
    expect(busUrl("https://api.example", "tok", 2)).toBe(
      "wss://api.example/bus?token=tok&project=2",
    );
  });

  it("без токена не добавляет token= в query", () => {
    const u = busUrl("http://localhost:8080", null, 5);
    expect(u).toBe("ws://localhost:8080/bus?project=5");
    expect(u).not.toContain("token=");
  });
});

describe("eventsUrl", () => {
  it("конвертирует http в ws и добавляет token", () => {
    expect(eventsUrl("http://localhost:8080", "tok")).toBe(
      "ws://localhost:8080/events?token=tok",
    );
  });
  it("конвертирует https в wss", () => {
    expect(eventsUrl("https://example.com", null)).toBe(
      "wss://example.com/events",
    );
  });
});

// --- BusClient ---

function makeFakeWs() {
  const sent: unknown[] = [];
  let onopen: (() => void) | null = null;
  let onmessage: ((e: MessageEvent) => void) | null = null;

  const ws = {
    readyState: 1,
    send: (data: string) => sent.push(JSON.parse(data)),
    set onopen(cb: (() => void) | null) {
      onopen = cb;
    },
    set onmessage(cb: ((e: MessageEvent) => void) | null) {
      onmessage = cb;
    },
    triggerOpen: () => onopen?.(),
    triggerMessage: (payload: unknown) =>
      onmessage?.({ data: JSON.stringify(payload) } as MessageEvent),
  };
  return { ws, sent, triggerOpen: () => ws.triggerOpen(), triggerMessage: ws.triggerMessage };
}

describe("BusClient", () => {
  it("отправляет Subscribe при подписке после открытия сокета", () => {
    const { ws, sent, triggerOpen } = makeFakeWs();
    const client = new BusClient({ url: "ws://x", createSocket: () => ws as unknown as WebSocket });
    triggerOpen();
    client.subscribe("ohlcv/demo", () => {});
    expect(sent).toContainEqual({ type: "Subscribe", topics: ["ohlcv/demo"] });
  });

  it("вызывает handler при получении Message", () => {
    const { ws, triggerOpen, triggerMessage } = makeFakeWs();
    const client = new BusClient({ url: "ws://x", createSocket: () => ws as unknown as WebSocket });
    triggerOpen();
    const received: unknown[] = [];
    client.subscribe("signals/demo", (p) => received.push(p));
    triggerMessage({ type: "Message", topic: "signals/demo", payload: { side: "buy" } });
    expect(received).toEqual([{ side: "buy" }]);
  });

  it("отправляет Publish через сокет", () => {
    const { ws, sent, triggerOpen } = makeFakeWs();
    const client = new BusClient({ url: "ws://x", createSocket: () => ws as unknown as WebSocket });
    triggerOpen();
    client.publish("signals/demo", { side: "sell" });
    expect(sent).toContainEqual({ type: "Publish", topic: "signals/demo", payload: { side: "sell" } });
  });

  it("отписка удаляет handler и отправляет Unsubscribe", () => {
    const { ws, sent, triggerOpen } = makeFakeWs();
    const client = new BusClient({ url: "ws://x", createSocket: () => ws as unknown as WebSocket });
    triggerOpen();
    const unsub = client.subscribe("ohlcv/demo", () => {});
    unsub();
    expect(sent).toContainEqual({ type: "Unsubscribe", topics: ["ohlcv/demo"] });
  });
});

// --- createSdk ---

const TEST_CONTEXT: WindowContext = {
  apiBase: "http://localhost:8080",
  token: "test-token",
  taskId: 1,
  projectId: 7,
  runId: 3,
};

function makeFetchMock(response: unknown, status = 200) {
  return vi.fn().mockResolvedValue({
    ok: status >= 200 && status < 300,
    status,
    text: () => Promise.resolve(JSON.stringify(response)),
  });
}

describe("createSdk", () => {
  it("listRuns вызывает GET /tasks/{taskId}/runs", async () => {
    const runs = [{ id: 1, status: "done" }];
    const fetchMock = makeFetchMock(runs);
    const { ws, triggerOpen } = makeFakeWs();
    const mockWs = () => ws as unknown as WebSocket;

    const sdk = createSdk(TEST_CONTEXT, {
      createSocket: mockWs,
      createEventsSocket: mockWs,
    });

    global.fetch = fetchMock as unknown as typeof fetch;
    triggerOpen();

    const result = await sdk.listRuns();
    expect(fetchMock).toHaveBeenCalledWith(
      "http://localhost:8080/tasks/1/runs",
      expect.objectContaining({ method: "GET" }),
    );
    expect(result).toEqual(runs);
  });

  it("createRun отправляет profile и parameters", async () => {
    const run = { id: 42, status: "queued" };
    const fetchMock = makeFetchMock(run);
    const { ws } = makeFakeWs();
    const mockWs = () => ws as unknown as WebSocket;

    const sdk = createSdk(TEST_CONTEXT, { createSocket: mockWs, createEventsSocket: mockWs });
    global.fetch = fetchMock as unknown as typeof fetch;

    await sdk.createRun(1, "release", { symbol: "BTC" });

    const call = fetchMock.mock.calls[0];
    const body = JSON.parse(call[1].body as string);
    expect(body).toEqual({ profile: "release", parameters: { symbol: "BTC" } });
    expect(call[0]).toBe("http://localhost:8080/tasks/1/runs");
  });

  it("stopRun отправляет POST /runs/{id}/stop", async () => {
    const fetchMock = makeFetchMock(null);
    const { ws } = makeFakeWs();
    const mockWs = () => ws as unknown as WebSocket;

    const sdk = createSdk(TEST_CONTEXT, { createSocket: mockWs, createEventsSocket: mockWs });
    global.fetch = fetchMock as unknown as typeof fetch;

    await sdk.stopRun(42);
    expect(fetchMock).toHaveBeenCalledWith(
      "http://localhost:8080/runs/42/stop",
      expect.objectContaining({ method: "POST" }),
    );
  });

  it("context доступен на возвращаемом объекте", () => {
    const { ws } = makeFakeWs();
    const mockWs = () => ws as unknown as WebSocket;
    const sdk = createSdk(TEST_CONTEXT, { createSocket: mockWs, createEventsSocket: mockWs });
    expect(sdk.context).toBe(TEST_CONTEXT);
  });

  it("bus.subscribe возвращает функцию отписки", () => {
    const { ws, triggerOpen } = makeFakeWs();
    const mockWs = () => ws as unknown as WebSocket;
    const sdk = createSdk(TEST_CONTEXT, { createSocket: mockWs, createEventsSocket: mockWs });
    triggerOpen();
    const unsub = sdk.bus.subscribe("ohlcv/demo", () => {});
    expect(typeof unsub).toBe("function");
    unsub();
  });

  it("events.subscribe отправляет Subscribe и доставляет событие через msg.event", () => {
    const busSent: unknown[] = [];
    const eventsSent: unknown[] = [];
    let eventsOnOpen: (() => void) | null = null;
    let eventsOnMessage: ((e: MessageEvent) => void) | null = null;

    const busWs = {
      readyState: 1,
      send: (d: string) => busSent.push(JSON.parse(d)),
      set onopen(cb: () => void) { cb(); },
      set onmessage(_cb: unknown) {},
    };
    const eventsWs = {
      readyState: 1,
      send: (d: string) => eventsSent.push(JSON.parse(d)),
      set onopen(cb: () => void) { eventsOnOpen = cb; },
      set onmessage(cb: (e: MessageEvent) => void) { eventsOnMessage = cb; },
    };

    const sdk = createSdk(TEST_CONTEXT, {
      createSocket: () => busWs as unknown as WebSocket,
      createEventsSocket: () => eventsWs as unknown as WebSocket,
    });

    const received: unknown[] = [];
    sdk.events.subscribe("run/3", (ev) => received.push(ev));

    expect(eventsSent).toContainEqual({ type: "Subscribe", topics: ["run/3"] });

    const payload = { kind: "RunLogs", run_id: 3, lines: ["episode=1 reward=0.5"] };
    eventsOnMessage?.({ data: JSON.stringify({ topic: "run/3", event: payload }) } as MessageEvent);

    expect(received).toEqual([payload]);
    void eventsOnOpen;
  });

  it("events onopen отправляет Subscribe для всех существующих топиков", () => {
    const eventsSent: unknown[] = [];
    let eventsOnOpen: (() => void) | null = null;

    const makeWs = (s: unknown[]) => ({
      readyState: 0,
      send: (d: string) => s.push(JSON.parse(d)),
      set onopen(cb: () => void) { eventsOnOpen = cb; },
      set onmessage(_cb: unknown) {},
    });

    const sdk = createSdk(TEST_CONTEXT, {
      createSocket: () => ({ readyState: 1, send: () => {}, set onopen(cb: () => void) { cb(); }, set onmessage(_c: unknown) {} }) as unknown as WebSocket,
      createEventsSocket: () => makeWs(eventsSent) as unknown as WebSocket,
    });

    sdk.events.subscribe("run/3", () => {});
    sdk.events.subscribe("task/1", () => {});

    eventsOnOpen?.();

    const subMsgs = eventsSent.filter((m) => (m as { type: string }).type === "Subscribe");
    const topics = subMsgs.flatMap((m) => (m as { topics: string[] }).topics);
    expect(topics).toContain("run/3");
    expect(topics).toContain("task/1");
  });
});
