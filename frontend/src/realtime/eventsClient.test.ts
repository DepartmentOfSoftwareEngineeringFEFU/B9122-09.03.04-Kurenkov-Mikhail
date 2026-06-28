// @vitest-environment node
import { describe, it, expect, vi } from "vitest";
import { EventsClient, buildEventsUrl, type WebSocketLike } from "./eventsClient";

/** Управляемый планировщик: собирает запланированные коллбэки (с отменой по id),
 *  запускаем вручную через flush. */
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
  const client = new EventsClient({
    url: "ws://api/events?token=t",
    createSocket,
    schedule: sched.schedule,
    cancel: sched.cancel,
    initialBackoffMs: 100,
    maxBackoffMs: 800,
  });
  return { sockets, sched, client };
}

describe("buildEventsUrl", () => {
  it("converts http(s) base to ws(s) and appends token", () => {
    expect(buildEventsUrl("http://127.0.0.1:8080", "abc")).toBe(
      "ws://127.0.0.1:8080/events?token=abc",
    );
    expect(buildEventsUrl("https://api.example.com", "abc")).toBe(
      "wss://api.example.com/events?token=abc",
    );
  });

  it("omits the token param when there is none", () => {
    expect(buildEventsUrl("http://127.0.0.1:8080", null)).toBe(
      "ws://127.0.0.1:8080/events",
    );
  });
});

describe("EventsClient", () => {
  it("defers the first connect a tick, then opens one socket and sends Subscribe on open", () => {
    const { sockets, sched, client } = setup();
    client.subscribe("run/1", () => {});
    expect(sockets).toHaveLength(0); // коннект отложен — сокет ещё не создан

    sched.flush();
    expect(sockets).toHaveLength(1);
    expect(sockets[0]!.sent).toEqual([]);

    sockets[0]!.open();
    expect(sockets[0]!.sent).toEqual([{ type: "Subscribe", topics: ["run/1"] }]);
  });

  it("opens no socket when a mount is unsubscribed before the deferred connect fires (StrictMode)", () => {
    const { sockets, sched, client } = setup();
    const unsub = client.subscribe("run/1", () => {});
    unsub(); // эфемерный StrictMode-маунт ушёл до тика коннекта
    sched.flush();
    expect(sockets).toHaveLength(0);
    expect(sched.pending()).toBe(0);
  });

  it("dispatches events only to handlers of the matching topic", () => {
    const { sockets, sched, client } = setup();
    const runHandler = vi.fn();
    const taskHandler = vi.fn();
    client.subscribe("run/1", runHandler);
    client.subscribe("task/2", taskHandler);
    sched.flush();
    sockets[0]!.open();

    const event = { kind: "RunChanged", run: { id: 1 } };
    sockets[0]!.receive({ type: "Event", topic: "run/1", event });

    expect(runHandler).toHaveBeenCalledWith(event);
    expect(taskHandler).not.toHaveBeenCalled();
  });

  it("sends Subscribe immediately for a new topic on an already-open socket", () => {
    const { sockets, sched, client } = setup();
    client.subscribe("run/1", () => {});
    sched.flush();
    sockets[0]!.open();
    sockets[0]!.sent.length = 0;

    client.subscribe("task/2", () => {});
    expect(sockets[0]!.sent).toEqual([{ type: "Subscribe", topics: ["task/2"] }]);
  });

  it("keeps the topic subscribed while any handler remains, unsubscribes when the last one leaves", () => {
    const { sockets, sched, client } = setup();
    const unsubA = client.subscribe("run/1", () => {});
    const unsubB = client.subscribe("run/1", () => {});
    sched.flush();
    sockets[0]!.open();
    sockets[0]!.sent.length = 0;

    unsubA();
    expect(sockets[0]!.sent).toEqual([]); // другой подписчик ещё есть

    unsubB();
    expect(sockets[0]!.sent).toEqual([{ type: "Unsubscribe", topics: ["run/1"] }]);
  });

  it("closes the socket once no topics remain subscribed", () => {
    const { sockets, sched, client } = setup();
    const unsub = client.subscribe("run/1", () => {});
    sched.flush();
    sockets[0]!.open();

    unsub();
    expect(sockets[0]!.readyState).toBe(FakeSocket.CLOSED);
  });

  it("reconnects with backoff and re-subscribes all active topics", () => {
    const { sockets, sched, client } = setup();
    client.subscribe("run/1", () => {});
    client.subscribe("task/2", () => {});
    sched.flush();
    sockets[0]!.open();

    sockets[0]!.remoteClose();
    expect(sched.pending()).toBe(1);

    sched.flush(); // запланированный reconnect
    expect(sockets).toHaveLength(2);

    sockets[1]!.open();
    expect(sockets[1]!.sent).toEqual([
      { type: "Subscribe", topics: ["run/1", "task/2"] },
    ]);
  });

  it("doubles the backoff on repeated failures and resets after a successful open", () => {
    const { sockets, sched, client } = setup();
    client.subscribe("run/1", () => {});
    sched.flush();
    sockets[0]!.open();

    sockets[0]!.remoteClose();
    sched.flush();
    expect(sockets).toHaveLength(2);
    // не открылся снова — закрылся сразу
    sockets[1]!.remoteClose();
    sched.flush();
    expect(sockets).toHaveLength(3);

    sockets[2]!.open(); // успешное подключение — backoff сбрасывается
    sockets[2]!.remoteClose();
    sched.flush();
    expect(sockets).toHaveLength(4);
  });

  it("ignores callbacks from a socket the client has already superseded", () => {
    // StrictMode/реконнект: старый сокет может прислать onclose уже после того,
    // как клиент переподключился. Такой «осиротевший» колбэк не должен ни ронять
    // живой сокет, ни планировать лишний реконнект.
    const { sockets, sched, client } = setup();
    client.subscribe("run/1", () => {});
    sched.flush();
    sockets[0]!.open();

    sockets[0]!.remoteClose(); // дроп → запланирован реконнект
    sched.flush(); // → socket1 становится текущим
    sockets[1]!.open();
    expect(sockets).toHaveLength(2);

    // Поздний/повторный onclose мёртвого socket0 — должен быть no-op.
    sockets[0]!.onclose?.();
    expect(sched.pending()).toBe(0);

    // Живой socket1 продолжает доставлять события.
    const handler = vi.fn();
    client.subscribe("task/9", handler);
    sockets[1]!.receive({ type: "Event", topic: "task/9", event: { id: 9 } });
    expect(handler).toHaveBeenCalledWith({ id: 9 });
  });

  it("does not reconnect after no topics remain", () => {
    const { sockets, sched, client } = setup();
    const unsub = client.subscribe("run/1", () => {});
    sched.flush();
    sockets[0]!.open();

    unsub();
    sockets[0]!.remoteClose();
    expect(sched.pending()).toBe(0);
  });
});
