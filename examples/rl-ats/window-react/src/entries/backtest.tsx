import { createRoot, type Root } from "react-dom/client";
import { createSdk, getStylesheet, type QflowSdk, type WindowContext } from "@qflow/sdk";
import { useEffect, useRef, useState } from "react";
import { RunWindow } from "../base/RunWindow";
import { createDarkChart } from "../base/chart";
import { loadArtifactJson } from "../base/artifacts";
import { loadRunJson } from "../base/runDir";

interface Report {
  pnl: number; sharpe: number; max_dd: number; n_trades: number;
  model_version?: number; equity?: number[];
}

function Metric({ label, value, good }: { label: string; value: string; good?: boolean }) {
  return (
    <div className="flex flex-col">
      <span className="text-[10px] uppercase tracking-wider text-ink-faint">{label}</span>
      <span className={`text-sm ${good === undefined ? "text-ink" : good ? "text-signal" : "text-error"}`}>{value}</span>
    </div>
  );
}

function BacktestContent({ sdk, ctx }: { sdk: QflowSdk; ctx: WindowContext }) {
  const host = useRef<HTMLDivElement>(null);
  const [report, setReport] = useState<Report | null>(null);
  const [waiting, setWaiting] = useState(true);
  const [chartUrl, setChartUrl] = useState<string | null>(null);

  // Отчёт появляется по завершении — перечитываем при смене статуса запуска.
  useEffect(() => {
    let cancelled = false;
    const poll = async () => {
      // Try run dir first (fast: available as soon as run writes it)
      let r = await loadRunJson<Report>(sdk, "report.json");
      if (!r) {
        // Fall back to artifact (for older runs or when run dir isn't populated)
        r = await loadArtifactJson<Report>(sdk, "ml/backtest_report", "report.json", ctx.runId);
      }
      if (!cancelled && r) { setReport(r); setWaiting(false); }
    };
    void poll();
    const unsub = sdk.events.subscribe(`run/${ctx.runId}`, (ev: unknown) => {
      const e = ev as { kind?: string };
      if (e.kind === "RunChanged") void poll();
    });
    return () => { cancelled = true; unsub(); };
  }, [sdk, ctx.runId]);

  useEffect(() => {
    let url: string | null = null;
    let cancelled = false;

    const load = async () => {
      const res = await sdk.runFile("chart.png");
      if (cancelled || !res.ok) return;
      const blob = await res.blob();
      if (cancelled) return;
      if (url) URL.revokeObjectURL(url);
      url = URL.createObjectURL(blob);
      setChartUrl(url);
    };

    void load();
    const unsub = sdk.events.subscribe(`run/${ctx.runId}`, (ev: unknown) => {
      const e = ev as { kind?: string };
      if (e.kind === "RunChanged") void load();
    });

    return () => {
      cancelled = true;
      unsub();
      if (url) URL.revokeObjectURL(url);
    };
  }, [sdk, ctx.runId]);

  useEffect(() => {
    const el = host.current;
    if (!el || !report?.equity || report.equity.length < 2) return;
    const c = createDarkChart(el, 180);
    c.chart.applyOptions({ timeScale: { timeVisible: false, secondsVisible: false } });
    const series = c.chart.addAreaSeries({
      lineColor: "#5fbf6a", topColor: "rgba(95,191,106,0.25)", bottomColor: "rgba(95,191,106,0)", lineWidth: 2,
    });
    series.setData(report.equity.map((v, i) => ({ time: (i + 1) as never, value: v })));
    c.chart.timeScale().fitContent();
    return () => c.dispose();
  }, [report]);

  if (!report) {
    return <div className="font-mono text-xs text-ink-faint">{waiting ? "ожидание отчёта…" : "отчёт не найден"}</div>;
  }
  return (
    <div className="space-y-2">
      <div className="grid grid-cols-4 gap-3 font-mono">
        <Metric label="PnL" value={report.pnl.toFixed(4)} good={report.pnl >= 0} />
        <Metric label="Sharpe" value={report.sharpe.toFixed(2)} good={report.sharpe >= 0} />
        <Metric label="MaxDD" value={`${(report.max_dd * 100).toFixed(1)}%`} />
        <Metric label="Сделок" value={String(report.n_trades)} />
      </div>
      {report.equity && report.equity.length > 1 && (
        <div ref={host} className="w-full rounded overflow-hidden" style={{ height: 180 }} />
      )}
      {chartUrl && (
        <img src={chartUrl} alt="backtest chart" className="w-full rounded" />
      )}
    </div>
  );
}

class RfBacktestWindowElement extends HTMLElement {
  private root?: Root;
  set context(ctx: WindowContext) {
    const shadow = this.shadowRoot ?? this.attachShadow({ mode: "open" });
    shadow.adoptedStyleSheets = [getStylesheet()];
    const mount = document.createElement("div");
    shadow.replaceChildren(mount);
    this.root = createRoot(mount);
    const sdk = createSdk(ctx);
    this.root.render(
      <RunWindow sdk={sdk} ctx={ctx} title="RF-ATS · Backtest" renderContent={() => <BacktestContent sdk={sdk} ctx={ctx} />} />
    );
  }
  disconnectedCallback() { this.root?.unmount(); this.root = undefined; }
}
customElements.define("rf-backtest-window", RfBacktestWindowElement);
