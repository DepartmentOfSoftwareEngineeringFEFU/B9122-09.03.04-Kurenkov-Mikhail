// WS-клиент `/bus`: межзадачная шина — подписки по топикам и
// публикация сообщений. Структура (reconnect/backoff/StrictMode-safe коннект)
// зеркалит `eventsClient.ts`.
import type { BusClientMsg, BusServerMsg } from "../api/types";
import type { WebSocketLike } from "./eventsClient";

export type { WebSocketLike } from "./eventsClient";

const OPEN = 1;

export type BusHandler = (payload: unknown, meta: { runId: number | null; ts: number }) => void;

export interface BusClientOptions {
  url: string;
  createSocket?: (url: string) => WebSocketLike;
  schedule?: (cb: () => void, ms: number) => ReturnType<typeof setTimeout>;
  cancel?: (handle: ReturnType<typeof setTimeout>) => void;
  initialBackoffMs?: number;
  maxBackoffMs?: number;
}

export class BusClient {
  private readonly url: string;
  private readonly createSocket: (url: string) => WebSocketLike;
  private readonly schedule: (cb: () => void, ms: number) => ReturnType<typeof setTimeout>;
  private readonly cancel: (handle: ReturnType<typeof setTimeout>) => void;
  private readonly initialBackoffMs: number;
  private readonly maxBackoffMs: number;

  private socket: WebSocketLike | null = null;
  private readonly topics = new Map<string, Set<BusHandler>>();
  private readonly pending: BusClientMsg[] = [];
  private backoffMs: number;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private connectTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(opts: BusClientOptions) {
    this.url = opts.url;
    this.createSocket =
      opts.createSocket ?? ((url) => new WebSocket(url) as unknown as WebSocketLike);
    this.schedule = opts.schedule ?? ((cb, ms) => setTimeout(cb, ms));
    this.cancel = opts.cancel ?? ((handle) => clearTimeout(handle));
    this.initialBackoffMs = opts.initialBackoffMs ?? 1000;
    this.maxBackoffMs = opts.maxBackoffMs ?? 30000;
    this.backoffMs = this.initialBackoffMs;
  }

  /// Подписывает `handler` на `topic`. Возвращает функцию отписки.
  subscribe(topic: string, handler: BusHandler): () => void {
    let handlers = this.topics.get(topic);
    const isNewTopic = !handlers;
    if (!handlers) {
      handlers = new Set();
      this.topics.set(topic, handlers);
    }
    handlers.add(handler);

    if (isNewTopic) {
      if (!this.socket) {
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

  /// Публикует `payload` в `topic`. Не требует активной подписки — коннект
  /// по требованию (как при `subscribe`).
  publish(topic: string, payload: unknown): void {
    const msg: BusClientMsg = { type: "Publish", topic, payload };
    if (this.socket?.readyState === OPEN) {
      this.send(msg);
      return;
    }
    this.pending.push(msg);
    if (!this.socket && this.connectTimer === null) this.scheduleConnect();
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

    socket.onopen = () => {
      if (this.socket !== socket) return;
      this.backoffMs = this.initialBackoffMs;
      if (this.topics.size > 0) {
        this.send({ type: "Subscribe", topics: [...this.topics.keys()] });
      }
      for (const msg of this.pending.splice(0)) {
        this.send(msg);
      }
    };

    socket.onmessage = (ev) => {
      if (this.socket !== socket) return;
      const msg = JSON.parse(ev.data) as BusServerMsg;
      if (msg.type === "Error") {
        console.warn(`/bus: ${msg.message}`);
        return;
      }
      for (const handler of this.topics.get(msg.topic) ?? []) {
        handler(msg.payload, { runId: msg.run_id, ts: msg.ts });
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

  private send(msg: BusClientMsg): void {
    this.socket?.send(JSON.stringify(msg));
  }
}

/// Строит URL `/bus` из адреса control plane: http(s) -> ws(s), токен и
/// (опционально) проект — query-параметрами.
export function buildBusUrl(apiBase: string, token: string | null, projectId?: number): string {
  const wsBase = apiBase.replace(/^http/, "ws");
  const params = new URLSearchParams();
  if (token) params.set("token", token);
  if (projectId !== undefined) params.set("project", String(projectId));
  const query = params.toString();
  return `${wsBase}/bus${query ? `?${query}` : ""}`;
}
