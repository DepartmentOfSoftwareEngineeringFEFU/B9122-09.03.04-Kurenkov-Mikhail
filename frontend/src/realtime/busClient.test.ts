// @vitest-environment node
import { describe, it, expect, vi } from "vitest";
import { BusClient, buildBusUrl, type WebSocketLike } from "./busClient";

function manualScheduler() {
  let nextId = 1;
  const queue: Array<{ id: number; cb: () => void }> = [];
  const schedule = (cb: () => void) => {
    const id = nextId++;
    queue.push({ id, cb });
    return id as unknown as ReturnType<typeof setTimeout>;
  };
  const cancel = (handle: ReturnType<typeof setTimeout>) => {
    const i = queue.findIndex((e) => e.id === (handle as unknown as number));
    if (i >= 0) queue.splice(i, 1);
  };
  const flush = () => {
    const entries = queue.splice(0);
    for (const e of entries) e.cb();
  };
  return { schedule, cancel, flush, pending: () => queue.length };
}

class FakeSocket implements WebSocketLike {
  static OPEN = 1;
  static CONNECTING = 0;
  static CLOSED = 3;
  readyState = FakeSocket.CONNECTING;
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((ev: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  sent: unknown[] = [];

  constructor(readonly url: string) {}

  send(data: string): void {
    this.sent.push(JSON.parse(data));
  }
  close(): void {
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.();
  }
  open(): void {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.();
  }
  remoteClose(): void {
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.();
  }
  receive(msg: unknown): void {
    this.onmessage?.({ data: JSON.stringify(msg) });
  }
}

function setup() {
  const sockets: FakeSocket[] = [];
  const createSocket = (url: string) => {
    const s = new FakeSocket(url);
    sockets.push(s);
    return s;
  };
  const sched = manualScheduler();
  const client = new BusClient({
    url: "ws://api/bus?token=t",
    createSocket,
    schedule: sched.schedule,
    cancel: sched.cancel,
    initialBackoffMs: 100,
    maxBackoffMs: 800,
  });
  return { sockets, sched, client };
}

describe("buildBusUrl", () => {
  it("converts http(s) base to ws(s) and appends token and project", () => {
    expect(buildBusUrl("http://127.0.0.1:8080", "abc", 3)).toBe(
      "ws://127.0.0.1:8080/bus?token=abc&project=3",
    );
    expect(buildBusUrl("https://api.example.com", "abc")).toBe(
      "wss://api.example.com/bus?token=abc",
    );
  });

  it("omits all params when token and project are absent", () => {
    expect(buildBusUrl("http://127.0.0.1:8080", null)).toBe("ws://127.0.0.1:8080/bus");
  });
});

describe("BusClient", () => {
  it("defers the first connect a tick, then opens one socket and sends Subscribe on open", () => {
    const { sockets, sched, client } = setup();
    client.subscribe("ohlcv/demo", () => {});
    expect(sockets).toHaveLength(0);

    sched.flush();
    expect(sockets).toHaveLength(1);
    expect(sockets[0]!.sent).toEqual([]);

    sockets[0]!.open();
    expect(sockets[0]!.sent).toEqual([{ type: "Subscribe", topics: ["ohlcv/demo"] }]);
  });

  it("dispatches Message payloads only to handlers of the matching topic", () => {
    const { sockets, sched, client } = setup();
    const a = vi.fn();
    const b = vi.fn();
    client.subscribe("ohlcv/demo", a);
    client.subscribe("signals/sma", b);
    sched.flush();
    sockets[0]!.open();

    sockets[0]!.receive({
      type: "Message",
      topic: "ohlcv/demo",
      payload: { close: 1 },
      run_id: 5,
      ts: 1000,
    });

    expect(a).toHaveBeenCalledWith({ close: 1 }, { runId: 5, ts: 1000 });
    expect(b).not.toHaveBeenCalled();
  });

  it("warns on Error messages without dispatching to handlers", () => {
    const { sockets, sched, client } = setup();
    const handler = vi.fn();
    client.subscribe("ohlcv/demo", handler);
    sched.flush();
    sockets[0]!.open();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});

    sockets[0]!.receive({ type: "Error", message: "bad topic" });

    expect(handler).not.toHaveBeenCalled();
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });

  it("unsubscribes and closes the socket once no topics remain", () => {
    const { sockets, sched, client } = setup();
    const unsub = client.subscribe("ohlcv/demo", () => {});
    sched.flush();
    sockets[0]!.open();
    sockets[0]!.sent.length = 0;

    unsub();
    expect(sockets[0]!.sent).toEqual([{ type: "Unsubscribe", topics: ["ohlcv/demo"] }]);
    expect(sockets[0]!.readyState).toBe(FakeSocket.CLOSED);
  });

  it("sends Publish immediately on an open socket", () => {
    const { sockets, sched, client } = setup();
    client.subscribe("ohlcv/demo", () => {});
    sched.flush();
    sockets[0]!.open();
    sockets[0]!.sent.length = 0;

    client.publish("ohlcv/demo", { close: 42 });
    expect(sockets[0]!.sent).toEqual([
      { type: "Publish", topic: "ohlcv/demo", payload: { close: 42 } },
    ]);
  });

  it("connects on demand and flushes a pending publish once open, without any subscription", () => {
    const { sockets, sched, client } = setup();
    client.publish("ohlcv/demo", { close: 1 });
    expect(sockets).toHaveLength(0);

    sched.flush();
    expect(sockets).toHaveLength(1);
    expect(sockets[0]!.sent).toEqual([]);

    sockets[0]!.open();
    expect(sockets[0]!.sent).toEqual([
      { type: "Publish", topic: "ohlcv/demo", payload: { close: 1 } },
    ]);
  });

  it("reconnects with backoff and re-subscribes all active topics", () => {
    const { sockets, sched, client } = setup();
    client.subscribe("ohlcv/demo", () => {});
    client.subscribe("signals/sma", () => {});
    sched.flush();
    sockets[0]!.open();

    sockets[0]!.remoteClose();
    expect(sched.pending()).toBe(1);

    sched.flush();
    expect(sockets).toHaveLength(2);

    sockets[1]!.open();
    expect(sockets[1]!.sent).toEqual([
      { type: "Subscribe", topics: ["ohlcv/demo", "signals/sma"] },
    ]);
  });

  it("ignores callbacks from a socket the client has already superseded", () => {
    const { sockets, sched, client } = setup();
    client.subscribe("ohlcv/demo", () => {});
    sched.flush();
    sockets[0]!.open();

    sockets[0]!.remoteClose();
    sched.flush();
    sockets[1]!.open();
    expect(sockets).toHaveLength(2);

    sockets[0]!.onclose?.();
    expect(sched.pending()).toBe(0);

    const handler = vi.fn();
    client.subscribe("signals/sma", handler);
    sockets[1]!.receive({
      type: "Message",
      topic: "signals/sma",
      payload: { v: 1 },
      run_id: null,
      ts: 1,
    });
    expect(handler).toHaveBeenCalledWith({ v: 1 }, { runId: null, ts: 1 });
  });
});
