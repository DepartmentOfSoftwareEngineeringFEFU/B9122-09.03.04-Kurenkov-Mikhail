import { createRoot, type Root } from "react-dom/client";
import { createSdk, getStylesheet, type QflowSdk, type WindowContext } from "@qflow/sdk";
import { useEffect, useRef, useState } from "react";
import { RunWindow } from "../base/RunWindow";
import { createDarkChart } from "../base/chart";
import { loadRunNdjson } from "../base/runDir";

// Лог обучения: `ep <n>/<M> reward=<r> ...` каждую эпоху и `mean_reward=<m>` в конце.
const EP_RE = /ep (\d+)\/\d+ reward=([-\d.eE+]+)/;
const MEAN_RE = /mean_reward=([-\d.eE+]+)/;

interface TrainRecord { ep?: number; reward?: number; mean?: number }

function TrainContent({ sdk, ctx }: { sdk: QflowSdk; ctx: WindowContext }) {
  const host = useRef<HTMLDivElement>(null);
  const [episodes, setEpisodes] = useState(0);
  const [mean, setMean] = useState<string>("…");

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    let cancelled = false;
    let dispose: (() => void) | undefined;
    let unsub: (() => void) | undefined;

    void (async () => {
      const c = createDarkChart(el, 200);
      dispose = c.dispose;
      const series = c.chart.addLineSeries({ color: "#5fbf6a", lineWidth: 2 });
      c.chart.applyOptions({ timeScale: { timeVisible: false, secondsVisible: false } });

      // Seed from run dir (replay history on reopen)
      const history = await loadRunNdjson<TrainRecord>(sdk, "train.ndjson");
      if (cancelled) return;
      const points = history
        .filter((r) => r.ep !== undefined && r.reward !== undefined)
        .map((r) => ({ time: r.ep! as never, value: r.reward! }));
      if (points.length > 0) {
        series.setData(points);
        const lastEpFromHistory = Math.max(...history.filter(r => r.ep !== undefined).map(r => r.ep!));
        setEpisodes(lastEpFromHistory);
      }
      const meanRecord = history.find((r) => r.mean !== undefined);
      if (meanRecord?.mean !== undefined) setMean(meanRecord.mean.toFixed(4));

      let lastEp = points.length > 0 ? Math.max(...points.map(p => p.time as unknown as number)) : 0;

      unsub = sdk.events.subscribe(`run/${ctx.runId}`, (ev: unknown) => {
        const e = ev as { kind?: string; lines?: string[] };
        if (e.kind !== "RunLogs" || !e.lines) return;
        for (const line of e.lines) {
          const ep = EP_RE.exec(line);
          if (ep) {
            const n = Number(ep[1]);
            if (n > lastEp) {
              lastEp = n;
              series.update({ time: n as never, value: Number(ep[2]) });
              setEpisodes(n);
            }
          }
          const m = MEAN_RE.exec(line);
          if (m) setMean(Number(m[1]).toFixed(4));
        }
      });
    })();

    return () => { cancelled = true; unsub?.(); dispose?.(); };
  }, [sdk, ctx.runId]);

  return (
    <div>
      <div className="font-mono text-[11px] text-ink-faint mb-1">
        эпизодов {episodes} · средняя награда <span className="text-signal">{mean}</span>
      </div>
      <div ref={host} className="w-full rounded overflow-hidden" style={{ height: 200 }} />
    </div>
  );
}

class RfTrainWindowElement extends HTMLElement {
  private root?: Root;
  set context(ctx: WindowContext) {
    const shadow = this.shadowRoot ?? this.attachShadow({ mode: "open" });
    shadow.adoptedStyleSheets = [getStylesheet()];
    const mount = document.createElement("div");
    shadow.replaceChildren(mount);
    this.root = createRoot(mount);
    const sdk = createSdk(ctx);
    this.root.render(
      <RunWindow sdk={sdk} ctx={ctx} title="RF-ATS · Train" renderContent={() => <TrainContent sdk={sdk} ctx={ctx} />} />
    );
  }
  disconnectedCallback() { this.root?.unmount(); this.root = undefined; }
}
customElements.define("rf-train-window", RfTrainWindowElement);
