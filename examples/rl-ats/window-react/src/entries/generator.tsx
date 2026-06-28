import { createRoot, type Root } from "react-dom/client";
import { createSdk, getStylesheet, type QflowSdk, type WindowContext } from "@qflow/sdk";
import { useEffect, useRef, useState } from "react";
import type { ISeriesApi } from "lightweight-charts";
import { RunWindow } from "../base/RunWindow";
import { createDarkChart } from "../base/chart";
import { loadRunNdjson } from "../base/runDir";

interface Candle { t: number; o: number; h: number; l: number; c: number }

function GeneratorContent({ sdk, ctx }: { sdk: QflowSdk; ctx: WindowContext }) {
  const host = useRef<HTMLDivElement>(null);
  const [symbol, setSymbol] = useState("…");
  const [count, setCount] = useState(0);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    let cancelled = false;
    let dispose: (() => void) | undefined;
    let unsub: (() => void) | undefined;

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
      const series: ISeriesApi<"Candlestick"> = c.chart.addCandlestickSeries({
        upColor: "#5fbf6a", downColor: "#e5564e",
        wickUpColor: "#5fbf6a", wickDownColor: "#e5564e", borderVisible: false,
      });
      let n = 0;
      // Seed from run dir (replay history on reopen)
      const history = await loadRunNdjson<Candle>(sdk, "candles.ndjson");
      if (cancelled) return;
      if (history.length > 0) {
        series.setData(history.map(k => ({ time: k.t as never, open: k.o, high: k.h, low: k.l, close: k.c })));
        n = history.length;
        setCount(n);
      }
      unsub = sdk.bus.subscribe(`ohlcv/${sym}`, (p: unknown) => {
        const k = p as Candle;
        series.update({ time: k.t as never, open: k.o, high: k.h, low: k.l, close: k.c });
        setCount(++n);
      });
    })();

    return () => { cancelled = true; unsub?.(); dispose?.(); };
  }, [sdk, ctx.runId]);

  return (
    <div>
      <div className="font-mono text-[11px] text-ink-faint mb-1">
        symbol <span className="text-signal">{symbol}</span> · {count} свечей
      </div>
      <div ref={host} className="w-full rounded overflow-hidden" style={{ height: 240 }} />
    </div>
  );
}

class RfGeneratorWindowElement extends HTMLElement {
  private root?: Root;
  set context(ctx: WindowContext) {
    const shadow = this.shadowRoot ?? this.attachShadow({ mode: "open" });
    shadow.adoptedStyleSheets = [getStylesheet()];
    const mount = document.createElement("div");
    shadow.replaceChildren(mount);
    this.root = createRoot(mount);
    const sdk = createSdk(ctx);
    this.root.render(
      <RunWindow sdk={sdk} ctx={ctx} title="RF-ATS · Generator" renderContent={() => <GeneratorContent sdk={sdk} ctx={ctx} />} />
    );
  }
  disconnectedCallback() { this.root?.unmount(); this.root = undefined; }
}
customElements.define("rf-generator-window", RfGeneratorWindowElement);
