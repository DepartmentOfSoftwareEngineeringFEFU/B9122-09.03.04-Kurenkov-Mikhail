"""Задача датасета: генерирует синтетический OHLCV и публикует как артефакт datasets/test_dataset."""

from __future__ import annotations

import json
import sys

sys.path.insert(0, "/app")
from generate_dataset import generate

from qflow import Context


def main() -> None:
    ctx = Context.from_env()

    bars = ctx.param_int("bars", 100000)
    seed = ctx.param_int("seed", 42)
    volatility = ctx.param_float("volatility", 0.015)
    alias = ctx.param_str("alias", "prod")
    dataset_artifact = ctx.param_str("dataset_artifact", "datasets/test_dataset")

    print(f"dataset: generating {bars} bars (seed={seed}, vol={volatility})", flush=True)
    data = generate(n_bars=bars, seed=seed, volatility=volatility)

    payload = json.dumps(data, ensure_ascii=False).encode("utf-8")
    ver = ctx.push_artifact(dataset_artifact, [("dataset.json", payload)])
    print(f"dataset: pushed {dataset_artifact} version {ver['number']}", flush=True)

    if alias:
        ctx.set_artifact_alias(dataset_artifact, alias, ver["number"])
        print(f"dataset: alias '{alias}' → v{ver['number']}", flush=True)


if __name__ == "__main__":
    main()
