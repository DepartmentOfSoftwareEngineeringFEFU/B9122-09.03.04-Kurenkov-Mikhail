import { createRoot, type Root } from "react-dom/client";
import { createSdk, getStylesheet, type QflowSdk, type WindowContext } from "@qflow/sdk";
import { useEffect, useState } from "react";
import { RunWindow } from "../base/RunWindow";
import { loadArtifactJson } from "../base/artifacts";

interface Row { run_id: number | null; pnl: number; sharpe: number; max_dd: number; n_trades: number }

function CompareContent({ sdk, ctx }: { sdk: QflowSdk; ctx: WindowContext }) {
  const [rows, setRows] = useState<Row[] | null>(null);

  useEffect(() => {
    let cancelled = false;
    const poll = async () => {
      const data = await loadArtifactJson<{ rows: Row[] }>(
        sdk, "ml/backtest_comparison", "comparison.json", ctx.runId,
      );
      if (!cancelled && data) setRows(data.rows ?? []);
    };
    void poll();
    const unsub = sdk.events.subscribe(`run/${ctx.runId}`, (ev: unknown) => {
      if ((ev as { kind?: string }).kind === "RunChanged") void poll();
    });
    return () => { cancelled = true; unsub(); };
  }, [sdk, ctx.runId]);

  if (!rows) return <div className="font-mono text-xs text-ink-faint">загрузка таблицы…</div>;
  if (rows.length === 0) return <div className="font-mono text-xs text-ink-faint">нет отчётов для сравнения</div>;

  const best = rows.reduce((a, b) => (b.pnl > a.pnl ? b : a), rows[0]);
  return (
    <div className="font-mono text-xs overflow-x-auto">
      <table className="border-collapse w-full">
        <thead>
          <tr className="text-ink-faint border-b border-line">
            <th className="pr-3 text-left">run</th>
            <th className="pr-3 text-right">PnL</th>
            <th className="pr-3 text-right">Sharpe</th>
            <th className="pr-3 text-right">MaxDD</th>
            <th className="text-right">Сделок</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r, i) => (
            <tr key={i} className={`border-b border-line/40 ${r === best ? "bg-signal/10" : ""}`}>
              <td className="pr-3 text-ink-faint">#{r.run_id ?? "—"}{r === best && <span className="text-signal"> ★</span>}</td>
              <td className={`pr-3 text-right ${r.pnl >= 0 ? "text-signal" : "text-error"}`}>{r.pnl.toFixed(4)}</td>
              <td className="pr-3 text-right">{r.sharpe.toFixed(2)}</td>
              <td className="pr-3 text-right">{(r.max_dd * 100).toFixed(1)}%</td>
              <td className="text-right">{r.n_trades}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

class RfCompareWindowElement extends HTMLElement {
  private root?: Root;
  set context(ctx: WindowContext) {
    const shadow = this.shadowRoot ?? this.attachShadow({ mode: "open" });
    shadow.adoptedStyleSheets = [getStylesheet()];
    const mount = document.createElement("div");
    shadow.replaceChildren(mount);
    this.root = createRoot(mount);
    const sdk = createSdk(ctx);
    this.root.render(
      <RunWindow sdk={sdk} ctx={ctx} title="RF-ATS · Compare" renderContent={() => <CompareContent sdk={sdk} ctx={ctx} />} />
    );
  }
  disconnectedCallback() { this.root?.unmount(); this.root = undefined; }
}
customElements.define("rf-compare-window", RfCompareWindowElement);
