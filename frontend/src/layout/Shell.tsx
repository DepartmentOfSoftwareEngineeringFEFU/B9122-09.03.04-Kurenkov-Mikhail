import { useEffect, useState } from "react";
import { Moon, Sun } from "lucide-react";
import type { useTabsStore } from "../store/tabs";
import { useTabsStore as defaultUseTabsStore } from "../store/tabs";
import { api } from "../api/config";
import { Sidebar } from "./sidebar/Sidebar";
import { Tabbar } from "./tabbar/Tabbar";
import { TabPanel } from "./TabPanel";

interface ShellProps {
  onLogout: () => void;
  useStore?: typeof useTabsStore;
}

/** Каркас приложения: верхняя панель + сайдбар + табар + содержимое активной вкладки. */
export function Shell({ onLogout, useStore = defaultUseTabsStore }: ShellProps) {
  const { selectedProjectId, theme, toggleTheme } = useStore();
  const [projectName, setProjectName] = useState<string | null>(null);

  useEffect(() => {
    if (selectedProjectId === null) {
      setProjectName(null);
      return;
    }
    let cancelled = false;
    api
      .getProject(selectedProjectId)
      .then((p) => {
        if (!cancelled) setProjectName(p.name);
      })
      .catch(() => {
        // имя проекта — необязательное дополнение, ошибку не показываем
      });
    return () => {
      cancelled = true;
    };
  }, [selectedProjectId]);

  return (
    <div className="flex h-screen flex-col">
      <header
        className="flex items-center justify-between border-b border-line bg-bg/80 px-6 py-3 backdrop-blur"
      >
        <div className="flex items-baseline gap-2" title="control plane">
          <span className="font-display text-2xl italic leading-none text-signal">qflow</span>
          <span className="font-mono text-[10px] uppercase tracking-[0.3em] text-ink-faint">
            control&nbsp;plane
          </span>
          {projectName != null && (
            <span className="ml-3 font-mono text-xs text-ink-dim">/ {projectName}</span>
          )}
        </div>
        <div className="flex items-center gap-2">
          <button
            type="button"
            className="rounded p-2 text-ink-faint hover:bg-bg-hover hover:text-signal"
            aria-label={theme === "dark" ? "Светлая тема" : "Тёмная тема"}
            onClick={toggleTheme}
          >
            {theme === "dark" ? <Sun className="size-4" /> : <Moon className="size-4" />}
          </button>
          <button className="btn" onClick={onLogout}>
            Выйти
          </button>
        </div>
      </header>
      <div className="flex flex-1 overflow-hidden">
        <Sidebar useStore={useStore} />
        <div className="flex flex-1 flex-col overflow-hidden">
          <Tabbar useStore={useStore} />
          <div className="flex-1 overflow-y-auto">
            <TabPanel useStore={useStore} />
          </div>
        </div>
      </div>
    </div>
  );
}
