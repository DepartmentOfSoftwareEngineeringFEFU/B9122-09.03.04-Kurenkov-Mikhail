"""Тесты логики сравнения backtest-отчётов."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

from compare import METRIC_KEYS, compare


def test_compare_single_report():
    reports = [{"run_id": 1, "pnl": 0.1, "sharpe": 1.5, "max_dd": 0.05, "n_trades": 10}]
    result = compare(reports)
    assert result["metrics"] == METRIC_KEYS
    assert len(result["rows"]) == 1
    assert result["rows"][0]["run_id"] == 1
    assert result["rows"][0]["pnl"] == pytest.approx(0.1)


def test_compare_sorts_by_pnl_descending():
    reports = [
        {"run_id": 1, "pnl": 0.05, "sharpe": 1.0, "max_dd": 0.1, "n_trades": 5},
        {"run_id": 2, "pnl": 0.20, "sharpe": 2.0, "max_dd": 0.05, "n_trades": 8},
        {"run_id": 3, "pnl": -0.10, "sharpe": -1.0, "max_dd": 0.2, "n_trades": 3},
    ]
    result = compare(reports)
    pnls = [r["pnl"] for r in result["rows"]]
    assert pnls == sorted(pnls, reverse=True)
    assert result["rows"][0]["run_id"] == 2


def test_compare_missing_keys_default_zero():
    reports = [{"run_id": 99}]
    result = compare(reports)
    row = result["rows"][0]
    assert row["pnl"] == 0.0
    assert row["n_trades"] == 0


def test_compare_empty_returns_empty_rows():
    result = compare([])
    assert result["rows"] == []
    assert result["metrics"] == METRIC_KEYS


import pytest
