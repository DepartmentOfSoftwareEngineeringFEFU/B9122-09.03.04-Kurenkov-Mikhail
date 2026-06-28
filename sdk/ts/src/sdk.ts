/** `createSdk` — точка входа для кода окна задачи. */

import { BusClient } from "./bus.js";
import { apiRequest, busUrl, eventsUrl } from "./http.js";
import type {
  BusHandler,
  EventHandler,
  ParamValue,
  QflowSdk,
  RunLogsResponse,
  RunView,
  VersionResponse,
  WindowContext,
} from "./types.js";

export interface SdkOptions {
  createSocket?: (url: string) => WebSocket;
  createEventsSocket?: (url: string) => WebSocket;
}

export function createSdk(context: WindowContext, opts: SdkOptions = {}): QflowSdk {
  const { apiBase, token, taskId, projectId } = context;

  function req<T>(method: string, path: string, body?: unknown): Promise<T> {
    return apiRequest<T>(apiBase, token, method, path, body);
  }

  const busClient = new BusClient({
    url: busUrl(apiBase, token, projectId),
    createSocket: opts.createSocket,
  });

  const eventsHandlers = new Map<string, Set<EventHandler>>();
  const eventsWs = (opts.createEventsSocket ?? ((u) => new WebSocket(u)))(
    eventsUrl(apiBase, token),
  );
  eventsWs.onopen = () => {
    const topics = Array.from(eventsHandlers.keys());
    if (topics.length > 0) {
      eventsWs.send(JSON.stringify({ type: "Subscribe", topics }));
    }
  };
  eventsWs.onmessage = (e: MessageEvent) => {
    const msg = JSON.parse(e.data as string) as { topic?: string; event?: unknown };
    if (msg.topic) {
      const handlers = eventsHandlers.get(msg.topic);
      if (handlers) handlers.forEach((h) => h(msg.event));
    }
  };

  return {
    context,
    listRuns: (tid = taskId) => req<RunView[]>("GET", `/tasks/${tid}/runs`),
    getRun: (id) => req<RunView>("GET", `/runs/${id}`),
    getRunLogs: (id) => req<RunLogsResponse>("GET", `/runs/${id}/logs`),
    createRun: (tid, profile, params = {}) =>
      req<RunView>("POST", `/tasks/${tid}/runs`, { profile, parameters: params }),
    stopRun: (id) => req<void>("POST", `/runs/${id}/stop`),
    pauseRun: (id) => req<void>("POST", `/runs/${id}/pause`),
    resumeRun: (id) => req<void>("POST", `/runs/${id}/resume`),
    listVersions: (artifactId) =>
      req<VersionResponse[]>("GET", `/artifacts/${artifactId}/versions`),
    getVersion: (artifactId, n) =>
      req<VersionResponse>("GET", `/artifacts/${artifactId}/versions/${n}`),
    bus: {
      subscribe: (topic, handler) => busClient.subscribe(topic, handler as BusHandler),
      publish: (topic, payload) => busClient.publish(topic, payload),
    },
    events: {
      subscribe: (topic, handler) => {
        let hs = eventsHandlers.get(topic);
        if (!hs) {
          hs = new Set();
          eventsHandlers.set(topic, hs);
          if (eventsWs.readyState === WebSocket.OPEN) {
            eventsWs.send(JSON.stringify({ type: "Subscribe", topics: [topic] }));
          }
        }
        hs.add(handler);
        return () => {
          hs!.delete(handler);
          if (hs!.size === 0) {
            eventsHandlers.delete(topic);
            if (eventsWs.readyState === WebSocket.OPEN) {
              eventsWs.send(JSON.stringify({ type: "Unsubscribe", topics: [topic] }));
            }
          }
        };
      },
    },
  };
}
