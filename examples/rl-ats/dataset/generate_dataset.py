"""Генератор синтетического OHLCV-датасета для rl-ats.

Эмитит JSON-массив свечей в stdout. Параметры — аргументы командной строки
(или переменные окружения): --bars N, --seed S, --volatility V.
Использование: python generate_dataset.py [--bars 1000] [--seed 42] > dataset.json
"""

from __future__ import annotations

import argparse
import json
import math
import random
import sys
import time


def generate(
    n_bars: int = 100000,
    seed: int = 42,
    volatility: float = 0.015,
    start_price: float = 100.0,
    start_ts: int | None = None,
    interval_s: int = 3600,
) -> list[dict]:
    rng = random.Random(seed)
    ts = start_ts if start_ts is not None else int(time.time()) - n_bars * interval_s
    price = start_price
    bars = []
    for _ in range(n_bars):
        ret = rng.gauss(0, volatility)
        open_ = price
        close = price * math.exp(ret)
        high = max(open_, close) * (1 + abs(rng.gauss(0, volatility / 2)))
        low = min(open_, close) * (1 - abs(rng.gauss(0, volatility / 2)))
        volume = int(rng.uniform(100, 10000))
        bars.append(
            {
                "t": ts,
                "o": round(open_, 4),
                "h": round(high, 4),
                "l": round(low, 4),
                "c": round(close, 4),
                "v": volume,
            }
        )
        price = close
        ts += interval_s
    return bars


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate synthetic OHLCV dataset")
    parser.add_argument("--bars", type=int, default=100000)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--volatility", type=float, default=0.015)
    args = parser.parse_args()
    bars = generate(n_bars=args.bars, seed=args.seed, volatility=args.volatility)
    json.dump(bars, sys.stdout, ensure_ascii=False)


if __name__ == "__main__":
    main()
