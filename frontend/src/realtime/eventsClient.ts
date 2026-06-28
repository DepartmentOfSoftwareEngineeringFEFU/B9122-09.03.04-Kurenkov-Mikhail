// WS-клиент `/events`: подписки по топикам с подсчётом
// подписчиков, переподключение с экспоненциальным backoff и автоповтором
// подписок после реконнекта. Socket/таймеры инъектируются для тестируемости.
import type { EventClientMsg, EventDto, EventServerMsg } from "../api/types";

const OPEN = 1;

export interface WebSocketLike {
  readyState: number;
  onopen: (() => void) | null;
  onclose: (() => void) | null;
  onmessage: ((ev: { data: string }) => void) | null;
  onerror: (() => void) | null;
  send(data: string): void;
  close(): void;
}

export type EventHandler = (event: EventDto) => void;

export interface EventsClientOptions {
  url: string;
  createSocket?: (url: string) => WebSocketLike;
  schedule?: (cb: () => void, ms: number) => ReturnType<typeof setTimeout>;
  cancel?: (handle: ReturnType<typeof setTimeout>) => void;
  initialBackoffMs?: number;
  maxBackoffMs?: number;
}

export class EventsClient {
  private readonly url: string;
  private readonly createSocket: (url: string) => WebSocketLike;
  private readonly schedule: (cb: () => void, ms: number) => ReturnType<typeof setTimeout>;
  private readonly cancel: (handle: ReturnType<typeof setTimeout>) => void;
  private readonly initialBackoffMs: number;
  private readonly maxBackoffMs: number;

  private socket: WebSocketLike | null = null;
  private readonly topics = new Map<string, Set<EventHandler>>();
  private backoffMs: number;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private connectTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(opts: EventsClientOptions) {
    this.url = opts.url;
    this.createSocket =
      opts.createSocket ?? ((url) => new WebSocket(url) as unknown as WebSocketLike);
    // Браузерные setTimeout/clearTimeout требуют this===window; bare-ссылка,
    // вызванная как `this.schedule(...)`, роняет TypeError. Оборачиваем в стрелки.
    this.schedule = opts.schedule ?? ((cb, ms) => setTimeout(cb, ms));
    this.cancel = opts.cancel ?? ((handle) => clearTimeout(handle));
    this.initialBackoffMs = opts.initialBackoffMs ?? 1000;
    this.maxBackoffMs = opts.maxBackoffMs ?? 30000;
    this.backoffMs = this.initialBackoffMs;
  }

  /// Подписывает `handler` на `topic`. Возвращает функцию отписки.
  subscribe(topic: string, handler: EventHandler): () => void {
    let handlers = this.topics.get(topic);
    const isNewTopic = !handlers;
    if (!handlers) {
      handlers = new Set();
      this.topics.set(topic, handlers);
    }
    handlers.add(handler);

    if (isNewTopic) {
      if (!this.socket) {
        // Откладываем коннект на тик: StrictMode монтирует→размонтирует→монтирует
        // синхронно, и отложенный коннект отменяется в teardown — так первый
        // эфемерный маунт не создаёт сокет, который тут же рвётся (шум в консоли).
        if (this.connectTimer === null) this.scheduleConnect();
      } else if (this.socket.readyState === OPEN) {
        this.send({ type: "Subscribe", topics: [topic] });
      }
      // иначе socket в CONNECTING / коннект отложен — onopen пошлёт все топики
    }

    return () => {
      const set = this.topics.get(topic);
      if (!set || !set.delete(handler) || set.size > 0) return;
      this.topics.delete(topic);
      if (this.socket?.readyState === OPEN) {
        this.send({ type: "Unsubscribe", topics: [topic] });
      }
      if (this.topics.size === 0) {
        if (this.reconnectTimer) {
          this.cancel(this.reconnectTimer);
          this.reconnectTimer = null;
        }
        if (this.connectTimer) {
          this.cancel(this.connectTimer);
          this.connectTimer = null;
        }
        this.socket?.close();
        this.socket = null;
      }
    };
  }

  private scheduleConnect(): void {
    this.connectTimer = this.schedule(() => {
      this.connectTimer = null;
      this.connect();
    }, 0);
  }

  private connect(): void {
    const socket = this.createSocket(this.url);
    this.socket = socket;

    // Колбэки осиротевшего сокета (после реконнекта/StrictMode-перемонтирования)
    // обращаются к уже не текущему сокету — игнорируем их, иначе старый onclose
    // обнулит живой сокет и запланирует лишний реконнект.
    socket.onopen = () => {
      if (this.socket !== socket) return;
      this.backoffMs = this.initialBackoffMs;
      if (this.topics.size > 0) {
        this.send({ type: "Subscribe", topics: [...this.topics.keys()] });
      }
    };

    socket.onmessage = (ev) => {
      if (this.socket !== socket) return;
      const msg = JSON.parse(ev.data) as EventServerMsg;
      if (msg.type !== "Event") return;
      for (const handler of this.topics.get(msg.topic) ?? []) {
        handler(msg.event);
      }
    };

    socket.onclose = () => {
      if (this.socket !== socket) return;
      this.socket = null;
      if (this.topics.size === 0) return;
      this.reconnectTimer = this.schedule(() => {
        this.reconnectTimer = null;
        this.connect();
      }, this.backoffMs);
      this.backoffMs = Math.min(this.backoffMs * 2, this.maxBackoffMs);
    };
  }

  private send(msg: EventClientMsg): void {
    this.socket?.send(JSON.stringify(msg));
  }
}

/// Строит URL `/events` из адреса control plane: http(s) -> ws(s),
/// токен — query-параметром (браузерный WS не шлёт Authorization).
export function buildEventsUrl(apiBase: string, token: string | null): string {
  const wsBase = apiBase.replace(/^http/, "ws");
  const query = token ? `?token=${encodeURIComponent(token)}` : "";
  return `${wsBase}/events${query}`;
}
