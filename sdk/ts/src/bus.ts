/** Клиент межзадачной шины `/bus`: подписки по топикам и публикация. */

import type { BusHandler } from "./types.js";

export type { BusHandler };

export interface BusClientOptions {
  url: string;
  createSocket?: (url: string) => WebSocket;
}

const OPEN = 1;

interface BusClientMsg {
  type: "Subscribe" | "Unsubscribe" | "Publish";
  topics?: string[];
  topic?: string;
  payload?: unknown;
}

export class BusClient {
  private readonly url: string;
  private readonly createSocket: (url: string) => WebSocket;
  private socket: WebSocket | null = null;
  private readonly topics = new Map<string, Set<BusHandler>>();
  private readonly pending: BusClientMsg[] = [];

  constructor(opts: BusClientOptions) {
    this.url = opts.url;
    this.createSocket = opts.createSocket ?? ((u) => new WebSocket(u));
    this.connect();
  }

  private connect(): void {
    const ws = this.createSocket(this.url);
    this.socket = ws;
    ws.onopen = () => {
      for (const msg of this.pending.splice(0)) this.send(msg);
      for (const topic of this.topics.keys()) {
        this.send({ type: "Subscribe", topics: [topic] });
      }
    };
    ws.onmessage = (e: MessageEvent) => {
      const msg = JSON.parse(e.data as string) as {
        type: string;
        topic?: string;
        payload?: unknown;
      };
      if (msg.type === "Message" && msg.topic) {
        const handlers = this.topics.get(msg.topic);
        if (handlers) handlers.forEach((h) => h(msg.payload));
      }
    };
  }

  subscribe(topic: string, handler: BusHandler): () => void {
    let handlers = this.topics.get(topic);
    if (!handlers) {
      handlers = new Set();
      this.topics.set(topic, handlers);
      this.send({ type: "Subscribe", topics: [topic] });
    }
    handlers.add(handler);
    return () => {
      handlers!.delete(handler);
      if (handlers!.size === 0) {
        this.topics.delete(topic);
        this.send({ type: "Unsubscribe", topics: [topic] });
      }
    };
  }

  publish(topic: string, payload: unknown): void {
    this.send({ type: "Publish", topic, payload });
  }

  private send(msg: BusClientMsg): void {
    if (this.socket?.readyState === OPEN) {
      this.socket.send(JSON.stringify(msg));
    } else {
      this.pending.push(msg);
    }
  }
}
