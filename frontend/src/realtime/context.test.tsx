// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { EventsProvider, useEventTopic, type EventsSource } from "./context";
import type { EventHandler } from "./eventsClient";

function fakeSource() {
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
    emit: (topic: string, event: Parameters<EventHandler>[0]) => {
      for (const h of handlers.get(topic) ?? []) h(event);
    },
    subscriberCount: (topic: string) => handlers.get(topic)?.size ?? 0,
  };
}

describe("useEventTopic", () => {
  it("forwards events from the matching topic to the latest handler", () => {
    const { source, emit } = fakeSource();
    const handler = vi.fn();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <EventsProvider client={source}>{children}</EventsProvider>
    );
    renderHook(() => useEventTopic("run/1", handler), { wrapper });

    const event = { kind: "RunChanged", run: { id: 1 } } as unknown as Parameters<EventHandler>[0];
    emit("run/1", event);
    expect(handler).toHaveBeenCalledWith(event);

    emit("run/2", event);
    expect(handler).toHaveBeenCalledTimes(1);
  });

  it("unsubscribes on unmount", () => {
    const { source, subscriberCount } = fakeSource();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <EventsProvider client={source}>{children}</EventsProvider>
    );
    const { unmount } = renderHook(() => useEventTopic("run/1", vi.fn()), { wrapper });
    expect(subscriberCount("run/1")).toBe(1);

    unmount();
    expect(subscriberCount("run/1")).toBe(0);
  });

  it("does nothing without a provider or with a null topic", () => {
    expect(() => renderHook(() => useEventTopic("run/1", vi.fn()))).not.toThrow();

    const { source, subscriberCount } = fakeSource();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <EventsProvider client={source}>{children}</EventsProvider>
    );
    renderHook(() => useEventTopic(null, vi.fn()), { wrapper });
    expect(subscriberCount("run/1")).toBe(0);
  });
});
