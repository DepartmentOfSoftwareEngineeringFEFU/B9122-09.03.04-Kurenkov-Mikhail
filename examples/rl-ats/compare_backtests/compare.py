"""Сравнение нескольких backtest-отчётов: строит side-by-side таблицу метрик."""

from __future__ import annotations

METRIC_KEYS = ["pnl", "sharpe", "max_dd", "n_trades", "mean_reward"]


def compare(reports: list[dict]) -> dict:
    """Given a list of backtest report dicts, return a comparison dict.

    Each report must have keys: run_id, pnl, sharpe, max_dd, n_trades.
    Returns: {"metrics": METRIC_KEYS, "rows": [{"run_id": ..., "pnl": ..., ...}, ...]}
    """
    rows = []
    for r in reports:
        rows.append(
            {
                "run_id": r.get("run_id"),
                "pnl": r.get("pnl", 0.0),
                "sharpe": r.get("sharpe", 0.0),
                "max_dd": r.get("max_dd", 0.0),
                "n_trades": r.get("n_trades", 0),
                "mean_reward": r.get("mean_reward", 0.0),
                "model_version": r.get("model_version"),
                "dataset_version": r.get("dataset_version"),
            }
        )
    # sort by pnl descending
    rows.sort(key=lambda x: x["pnl"], reverse=True)
    return {"metrics": METRIC_KEYS, "rows": rows}
