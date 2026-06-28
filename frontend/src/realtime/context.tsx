// Контекст WS-клиента `/events`: даёт компонентам подписку на
// топик на время своего жизненного цикла — без провайдера или с `topic=null`
// хук тихо ничего не делает (например, в тестах без обёртки).
import { createContext, useContext, useEffect, useRef, type ReactNode } from "react";
import type { EventHandler } from "./eventsClient";

export interface EventsSource {
  subscribe(topic: string, handler: EventHandler): () => void;
}

const EventsContext = createContext<EventsSource | null>(null);

export function EventsProvider({
  client,
  children,
}: {
  client: EventsSource;
  children: ReactNode;
}) {
  return <EventsContext.Provider value={client}>{children}</EventsContext.Provider>;
}

/// Подписывает `handler` на `topic`, пока компонент смонтирован.
export function useEventTopic(topic: string | null, handler: EventHandler): void {
  const client = useContext(EventsContext);
  const handlerRef = useRef(handler);
  handlerRef.current = handler;

  useEffect(() => {
    if (!client || !topic) return;
    return client.subscribe(topic, (event) => handlerRef.current(event));
  }, [client, topic]);
}
