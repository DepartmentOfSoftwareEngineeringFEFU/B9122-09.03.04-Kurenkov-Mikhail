import { createRoot, type Root } from "react-dom/client";
import { createSdk, getStylesheet, type QflowSdk, type WindowContext } from "@qflow/sdk";
import { useEffect, useRef, useState } from "react";
import type { ISeriesApi, SeriesMarker, Time } from "lightweight-charts";
import { RunWindow } from "../base/RunWindow";
import { createDarkChart } from "../base/chart";
import { loadRunNdjson } from "../base/runDir";

interface Candle { t: number; o: number; h: number; l: number; c: number }
interface Signal { ts: number; side: string; price: number; model_version: number }

function ExecutionContent({ sdk, ctx }: { sdk: QflowSdk; ctx: WindowContext }) {
  const host = useRef<HTMLDivElement>(null);
  const [symbol, setSymbol] = useState("…");
  const [modelVer, setModelVer] = useState<number | null>(null);
  const [signals, setSignals] = useState<Signal[]>([]);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    let cancelled = false;
    let dispose: (() => void) | undefined;
    const unsubs: Array<() => void> = [];

    void (async () => {
      let sym = "demo";
      try {
        const run = await sdk.getRun(ctx.runId);
        sym = (run.parameters?.symbol as string) || "demo";
      } catch {}
      if (cancelled) return;
      setSymbol(sym);

      const c = createDarkChart(el, 240);
      dispose = c.dispose;
      const price: ISeriesApi<"Candlestick"> = c.chart.addCandlestickSeries({
        upColor: "#5fbf6a", downColor: "#e5564e",
        wickUpColor: "#5fbf6a", wickDownColor: "#e5564e", borderVisible: false,
      });
      const markers: SeriesMarker<Time>[] = [];

      // Seed signals from run dir
      const sigHistory = await loadRunNdjson<Signal>(sdk, "signals.ndjson");
      if (cancelled) return;
      if (sigHistory.length > 0) {
        setSignals(sigHistory);
        setModelVer(sigHistory[sigHistory.length - 1].model_version);
      }

      unsubs.push(sdk.bus.subscribe(`ohlcv/${sym}`, (p: unknown) => {
        const k = p as Candle;
        price.update({ time: k.t as never, open: k.o, high: k.h, low: k.l, close: k.c });
      }));

      unsubs.push(sdk.bus.subscribe(`signals/${sym}`, (p: unknown) => {
        const s = p as Signal;
        setModelVer(s.model_version);
        setSignals((prev) => [...prev.slice(-49), s]);
        if (s.side === "long" || s.side === "short") {
          markers.push({
            time: s.ts as never,
            position: s.side === "long" ? "belowBar" : "aboveBar",
            color: s.side === "long" ? "#5fbf6a" : "#e5564e",
            shape: s.side === "long" ? "arrowUp" : "arrowDown",
            text: `v${s.model_version}`,
          });
          price.setMarkers(markers);
        }
      }));
    })();

    return () => { cancelled = true; unsubs.forEach((u) => u()); dispose?.(); };
  }, [sdk, ctx.runId]);

  return (
    <div className="space-y-1">
      <div className="font-mono text-[11px] text-ink-faint flex gap-2 items-baseline">
        <span>symbol <span className="text-signal">{symbol}</span></span>
        {modelVer !== null && (
          <span>model <span className="bg-ink-faint/15 text-ink px-1 rounded">v{modelVer}</span></span>
        )}
        <span>{signals.length} сигналов</span>
      </div>
      <div ref={host} className="w-full rounded overflow-hidden" style={{ height: 240 }} />
      <div className="font-mono text-[10px] space-y-px max-h-24 overflow-y-auto">
        {signals.slice().reverse().map((s, i) => (
          <div key={i} className={`flex gap-2 ${s.side === "long" ? "text-signal" : s.side === "short" ? "text-error" : "text-ink-faint"}`}>
            <span>{new Date(s.ts * 1000).toLocaleTimeString()}</span>
            <span className="w-9">{s.side}</span>
            <span>{s.price.toFixed(4)}</span>
            <span className="text-ink-faint">v{s.model_version}</span>
          </div>
        ))}
      </div>
    </div>
  );
}

class RfExecutionWindowElement extends HTMLElement {
  private root?: Root;
  set context(ctx: WindowContext) {
    const shadow = this.shadowRoot ?? this.attachShadow({ mode: "open" });
    shadow.adoptedStyleSheets = [getStylesheet()];
    const mount = document.createElement("div");
    shadow.replaceChildren(mount);
    this.root = createRoot(mount);
    const sdk = createSdk(ctx);
    this.root.render(
      <RunWindow sdk={sdk} ctx={ctx} title="RF-ATS · Execution" renderContent={() => <ExecutionContent sdk={sdk} ctx={ctx} />} />
    );
  }
  disconnectedCallback() { this.root?.unmount(); this.root = undefined; }
}
customElements.define("rf-execution-window", RfExecutionWindowElement);
