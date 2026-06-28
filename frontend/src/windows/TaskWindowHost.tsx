import { useEffect, useRef, useState } from "react";
import { apiBase } from "../api/config";
import { getToken } from "../auth/token";
import type { WindowContext } from "../sdk";

const defaultImporter = (u: string): Promise<unknown> => import(/* @vite-ignore */ u);

export interface TaskWindowHostProps {
  url: string;
  element: string;
  taskId: number;
  projectId: number;
  runId: number;
  /** Импортёр модуля окна; подменяется в тестах. */
  importer?: (url: string) => Promise<unknown>;
}

/// Абсолютный URL модуля окна. Внешний `http(s)://` — как есть; иначе путь
/// раздачи файла версии артефакта (§3.7.5) от базы control plane, с токеном в
/// query (браузерный `import()` не шлёт заголовок Authorization).
function resolveUrl(url: string): string {
  if (/^https?:\/\//.test(url)) return url;
  const path = url.replace(/^\.?\//, "");
  const base = `${apiBase}/${path}`;
  const token = getToken();
  return token ? `${base}?token=${encodeURIComponent(token)}` : base;
}

/// Граница ИЗОЛЯЦИИ ОТКАЗОВ окна задачи (не безопасности — Shadow DOM окна даёт
/// лишь инкапсуляцию разметки; код окна работает с правами сессии). Динамически
/// импортирует ESM-модуль окна, монтирует его custom element и прокидывает
/// контекст. Любая ошибка загрузки/монтирования ловится и не роняет host.
export function TaskWindowHost({
  url,
  element,
  taskId,
  projectId,
  runId,
  importer = defaultImporter,
}: TaskWindowHostProps) {
  const slotRef = useRef<HTMLDivElement>(null);
  const [error, setError] = useState("");
  const [mounted, setMounted] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setError("");
    setMounted(false);

    async function mount(): Promise<void> {
      try {
        await importer(resolveUrl(url));
        if (element && !customElements.get(element)) {
          throw new Error(`элемент <${element}> не зарегистрирован модулем`);
        }
        const el = document.createElement(element);
        (el as unknown as { context: WindowContext }).context = {
          apiBase,
          token: getToken(),
          taskId,
          projectId,
          runId,
        };
        slotRef.current?.replaceChildren(el); // connectedCallback окна — внутри try/catch
        if (!cancelled) setMounted(true);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : "сбой окна");
      }
    }
    void mount();

    return () => {
      cancelled = true;
    };
  }, [url, element, taskId, projectId, runId, importer]);

  return (
    <div className="panel overflow-hidden">
      <div className="flex items-center justify-between border-b border-line px-3 py-1.5 font-mono text-[10px] uppercase tracking-wider text-ink-faint">
        <span>окно · {element || "—"}</span>
        <span className={error ? "text-state-failed" : "text-state-running"}>
          {error ? "сбой" : mounted ? "активно" : "загрузка"}
        </span>
      </div>
      {error && (
        <div className="p-4 font-mono text-xs text-state-failed">окно не загружено: {error}</div>
      )}
      <div ref={slotRef} className={`p-3 ${error ? "hidden" : ""}`} />
    </div>
  );
}
