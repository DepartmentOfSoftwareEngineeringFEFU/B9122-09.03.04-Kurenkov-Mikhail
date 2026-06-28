import { createRoot, type Root } from "react-dom/client";
import { createSdk, getStylesheet, type QflowSdk, type WindowContext } from "@qflow/sdk";
import { useEffect, useState } from "react";
import { RunWindow } from "../base/RunWindow";

interface Step { step: string; run_id?: number; number?: number; version?: number; alias?: string }

const LABEL: Record<string, string> = {
  train: "Обучение",
  model_version: "Версия модели",
  promote: "Продвижение prod",
  backtest: "Бэктест",
  done: "Готово",
};

function PipelineContent({ sdk, ctx }: { sdk: QflowSdk; ctx: WindowContext }) {
  const [steps, setSteps] = useState<Step[]>([]);

  // Шаги пишутся в pipeline.ndjson каталога вывода запуска (а не в stdout) —
  // перечитываем файл при каждом событии запуска.
  useEffect(() => {
    let cancelled = false;
    const poll = async () => {
      try {
        const res = await sdk.authFetch(`/runs/${ctx.runId}/file/pipeline.ndjson`);
        if (!res.ok) return;
        const text = await res.text();
        const parsed = text.split("\n").filter(Boolean)
          .map((l) => { try { return JSON.parse(l) as Step; } catch { return null; } })
          .filter((s): s is Step => s !== null);
        if (!cancelled) setSteps(parsed);
      } catch {}
    };
    void poll();
    const unsub = sdk.events.subscribe(`run/${ctx.runId}`, (ev: unknown) => {
      const e = ev as { kind?: string };
      if (e.kind === "RunLogs" || e.kind === "RunChanged") void poll();
    });
    return () => { cancelled = true; unsub(); };
  }, [sdk, ctx.runId]);

  const done = steps.some((s) => s.step === "done");
  return (
    <div className="font-mono text-xs space-y-1">
      {steps.length === 0 && <div className="text-ink-faint">ожидание шагов…</div>}
      {steps.map((s, i) => {
        const last = i === steps.length - 1;
        const active = last && !done;
        return (
          <div key={i} className="flex gap-2 items-baseline">
            <span className={`w-2 h-2 rounded-full ${s.step === "done" ? "bg-signal" : active ? "bg-signal animate-pulse" : "bg-ink-faint/50"}`} />
            <span className="text-ink">{LABEL[s.step] ?? s.step}</span>
            {s.run_id !== undefined && <span className="text-ink-faint">run #{s.run_id}</span>}
            {s.number !== undefined && <span className="text-ink-faint">v{s.number}</span>}
            {s.version !== undefined && <span className="text-ink-faint">v{s.version}</span>}
            {s.alias && <span className="bg-signal/15 text-signal px-1 rounded">{s.alias}</span>}
          </div>
        );
      })}
    </div>
  );
}

class RfPipelineWindowElement extends HTMLElement {
  private root?: Root;
  set context(ctx: WindowContext) {
    const shadow = this.shadowRoot ?? this.attachShadow({ mode: "open" });
    shadow.adoptedStyleSheets = [getStylesheet()];
    const mount = document.createElement("div");
    shadow.replaceChildren(mount);
    this.root = createRoot(mount);
    const sdk = createSdk(ctx);
    this.root.render(
      <RunWindow sdk={sdk} ctx={ctx} title="RF-ATS · Pipeline" renderContent={() => <PipelineContent sdk={sdk} ctx={ctx} />} />
    );
  }
  disconnectedCallback() { this.root?.unmount(); this.root = undefined; }
}
customElements.define("rf-pipeline-window", RfPipelineWindowElement);
