"""Задача бэктеста: жадное разворачивание RL-агента на датасете OHLCV."""

from __future__ import annotations

import io
import json
import math
import sys

import matplotlib

matplotlib.use("Agg")  # non-interactive backend (must be before pyplot import)
import matplotlib.pyplot as plt

sys.path.insert(0, "/app")
from agent import features as feat
from agent.qlearn import QAgent

from qflow import Context


def _draw_chart(equity_full: list[float], metrics: dict) -> bytes:
    fig, (ax1, ax2) = plt.subplots(
        2, 1, figsize=(8, 5), sharex=True, gridspec_kw={"height_ratios": [3, 1]}
    )
    for ax in (ax1, ax2):
        ax.set_facecolor("#16213e")
        ax.tick_params(colors="#888", labelsize=8)
        for spine in ax.spines.values():
            spine.set_edgecolor("#333")

    ax1.plot(equity_full, color="#5fbf6a", linewidth=1)
    ax1.set_ylabel("Equity", color="#aaa", fontsize=9)
    ax1.set_title(
        f"PnL {metrics['pnl']:.4f}  Sharpe {metrics['sharpe']:.2f}  "
        f"MaxDD {metrics['max_dd'] * 100:.1f}%  Trades {metrics['n_trades']}",
        color="#ccc",
        fontsize=9,
    )

    # Drawdown
    running_peak: list[float] = []
    cur_peak = equity_full[0]
    for v in equity_full:
        cur_peak = max(cur_peak, v)
        running_peak.append(cur_peak)
    dd = [(p - v) / p * 100 for p, v in zip(running_peak, equity_full)]
    ax2.fill_between(range(len(dd)), dd, 0, color="#e5564e", alpha=0.5)
    ax2.set_ylabel("DD %", color="#aaa", fontsize=9)
    ax2.set_xlabel("Bar", color="#aaa", fontsize=9)

    plt.tight_layout(pad=0.5)
    buf = io.BytesIO()
    plt.savefig(buf, format="png", dpi=100, transparent=True)
    plt.close(fig)
    buf.seek(0)
    return buf.read()


def compute_metrics(
    closes: list[float],
    positions: list[int],
    returns: list[float],
) -> dict:
    if not returns:
        return {
            "pnl": 0.0,
            "sharpe": 0.0,
            "max_dd": 0.0,
            "n_trades": 0,
            "mean_reward": 0.0,
        }

    pnl = sum(p * r for p, r in zip(positions, returns))
    mean_r = sum(returns) / len(returns) if returns else 0.0
    std_r = (
        math.sqrt(sum((r - mean_r) ** 2 for r in returns) / len(returns))
        if len(returns) > 1
        else 1e-9
    )
    sharpe = (mean_r / std_r) * math.sqrt(252) if std_r > 0 else 0.0

    # max drawdown on equity curve
    equity = 1.0
    peak = 1.0
    max_dd = 0.0
    for p, r in zip(positions, returns):
        equity *= 1 + p * r
        if equity > peak:
            peak = equity
        dd = (peak - equity) / peak
        if dd > max_dd:
            max_dd = dd

    n_trades = sum(
        1 for i in range(1, len(positions)) if positions[i] != positions[i - 1]
    )

    return {
        "pnl": round(pnl, 6),
        "sharpe": round(sharpe, 4),
        "max_dd": round(max_dd, 6),
        "n_trades": n_trades,
        "mean_reward": round(mean_r, 6),
    }


def main() -> None:
    ctx = Context.from_env()

    dataset_ver = ctx.param_str("dataset_version", "prod")
    model_ver = ctx.param_str("model_version", "prod")
    project = ctx.param_str("project", "rl-ats")
    dataset_artifact = ctx.param_str("dataset_artifact", "datasets/test_dataset")
    model_artifact = ctx.param_str("model_artifact", "ml/model")
    report_artifact = ctx.param_str("report_artifact", "ml/backtest_report")

    print(f"backtest: downloading {dataset_artifact}:{dataset_ver}", flush=True)
    dataset_ver_n, bars = ctx.download_json(
        project, dataset_artifact, dataset_ver, "dataset.json"
    )
    closes = [b["c"] for b in bars]

    print(f"backtest: downloading {model_artifact}:{model_ver}", flush=True)
    model_ver_n, model_d = ctx.download_json(project, model_artifact, model_ver, "model.json")
    fast_w = model_d.get("fast_window", 5)
    slow_w = model_d.get("slow_window", 20)
    agent = QAgent.from_dict(model_d)

    print(f"backtest: {len(closes)} bars, fast={fast_w}, slow={slow_w}", flush=True)

    positions: list[int] = []
    bar_returns: list[float] = []

    for i in range(slow_w, len(closes) - 1):
        window = closes[max(0, i - slow_w) : i + 1]
        f = feat.compute_features(window, fast=fast_w, slow=slow_w)
        state = feat.state_from_features(f)
        if state < 0:
            continue
        action = agent.act_greedy(state)
        pos = {0: 0, 1: 1, 2: -1}[action]
        ret = closes[i + 1] / closes[i] - 1.0
        positions.append(pos)
        bar_returns.append(ret)

    metrics = compute_metrics(closes, positions, bar_returns)
    print(f"backtest: {json.dumps(metrics)}", flush=True)

    # Кривая капитала для окна бэктеста (downsample до ≤200 точек).
    equity_full: list[float] = []
    eq = 1.0
    for p, r in zip(positions, bar_returns):
        eq *= 1 + p * r
        equity_full.append(round(eq, 6))
    step = max(1, len(equity_full) // 200)
    equity = equity_full[::step]

    report = {
        "run_id": ctx.run_id,
        "model_version": model_ver_n,
        "dataset_version": dataset_ver_n,
        "equity": equity,
        **metrics,
    }
    report_bytes = json.dumps(report, ensure_ascii=False).encode()

    ctx.write_output_bytes("report.json", report_bytes)

    try:
        chart_png = _draw_chart(equity_full, metrics)
        ctx.write_output_bytes("chart.png", chart_png)
        print("backtest: chart written to run dir", flush=True)
    except Exception as e:
        print(f"backtest: chart failed (non-fatal): {e}", flush=True)

    result = ctx.push_artifact(
        report_artifact,
        [("report.json", report_bytes)],
        metadata={
            "task": "backtest",
            "run_id": str(ctx.run_id),
            "input.model": str(model_ver_n),
            "input.dataset": str(dataset_ver_n),
            "pnl": str(metrics["pnl"]),
            "sharpe": str(metrics["sharpe"]),
            "max_dd": str(metrics["max_dd"]),
            "n_trades": str(metrics["n_trades"]),
        },
    )
    print(f"backtest: pushed {report_artifact} version {result['number']}", flush=True)


if __name__ == "__main__":
    main()
