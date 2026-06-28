import { useEffect, useRef } from "react";

const NEAR_BOTTOM_PX = 24;

/** Возвращает ref для скроллируемого контейнера: скроллит его в конец при изменении `dep`,
 * но только если пользователь уже был у нижнего края (не сбивает ручной скролл вверх). */
export function useAutoScroll<E extends HTMLElement, D>(dep: D) {
  const ref = useRef<E | null>(null);
  const nearBottom = useRef(true);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const onScroll = () => {
      nearBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < NEAR_BOTTOM_PX;
    };
    el.addEventListener("scroll", onScroll);
    return () => el.removeEventListener("scroll", onScroll);
  }, []);

  useEffect(() => {
    const el = ref.current;
    if (!el || !nearBottom.current) return;
    el.scrollTop = el.scrollHeight;
  }, [dep]);

  return ref;
}
