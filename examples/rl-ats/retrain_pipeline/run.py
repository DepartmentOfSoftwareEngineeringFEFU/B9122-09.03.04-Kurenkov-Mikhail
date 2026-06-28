"""Оркестрирует: train → promote prod alias → backtest.

Использует вложенные запуски (ctx.create_run): initiator_run_id ставится
автоматически через текущий токен запуска.
"""

from __future__ import annotations

import time

from qflow import Context


def _poll(ctx: Context, run_id: int, label: str, interval: float = 3.0) -> dict:
    """Poll run until terminal status. Returns final RunView."""
    while True:
        run = ctx.get_run(run_id)
        status = run.get("status", "")
        print(f"pipeline: {label} run={run_id} status={status}", flush=True)
        if status in ("succeeded", "failed", "stopped"):
            return run
        time.sleep(interval)


def main() -> None:
    ctx = Context.from_env()
    episodes = ctx.param_int("episodes", 50)
    promote = ctx.param_bool("promote", True)
    train_task_name = ctx.param_str("train_task", "train")
    backtest_task_name = ctx.param_str("backtest_task", "backtest")
    model_artifact = ctx.param_str("model_artifact", "ml/model")

    # 1. Find train + backtest tasks
    train_task = ctx.find_task_by_name(train_task_name)
    backtest_task = ctx.find_task_by_name(backtest_task_name)

    # 2. Nested train run
    print(f"pipeline: starting ml/train episodes={episodes}", flush=True)
    train_run = ctx.create_run(train_task["id"], "release", {"episodes": episodes})
    train_run_id = train_run["id"]
    print(f"pipeline: train_run_id={train_run_id}", flush=True)
    ctx.append_output("pipeline.ndjson", f'{{"step":"train","run_id":{train_run_id}}}')

    final_train = _poll(ctx, train_run_id, "train")
    if final_train.get("status") != "succeeded":
        raise RuntimeError(f"train run {train_run_id} failed")

    # 3. Find produced model version from train run outputs (reliable — bound even on Unchanged)
    model_ver_n: int | None = None
    for ref in final_train.get("outputs", []):
        if isinstance(ref, dict) and ref.get("artifact_name") == model_artifact:
            model_ver_n = ref["number"]
            break

    if model_ver_n is None:
        raise RuntimeError(f"{model_artifact} not found in outputs of run {train_run_id}")

    print(f"pipeline: train produced {model_artifact} v{model_ver_n}", flush=True)
    ctx.append_output(
        "pipeline.ndjson",
        f'{{"step":"model_version","number":{model_ver_n}}}',
    )

    # 4. Nested backtest run against the new version
    print(f"pipeline: starting ml/backtest model_version={model_ver_n}", flush=True)
    backtest_run = ctx.create_run(
        backtest_task["id"],
        "release",
        {"model_version": str(model_ver_n)},
    )
    backtest_run_id = backtest_run["id"]
    print(f"pipeline: backtest_run_id={backtest_run_id}", flush=True)
    ctx.append_output(
        "pipeline.ndjson", f'{{"step":"backtest","run_id":{backtest_run_id}}}'
    )

    final_bt = _poll(ctx, backtest_run_id, "backtest")
    if final_bt.get("status") != "succeeded":
        raise RuntimeError(f"backtest run {backtest_run_id} failed")

    # 5. Promote prod alias
    if promote:
        ctx.set_artifact_alias(model_artifact, "prod", model_ver_n)
        print(f"pipeline: promoted {model_artifact}:prod → v{model_ver_n}", flush=True)
        ctx.append_output(
            "pipeline.ndjson",
            f'{{"step":"promote","alias":"prod","version":{model_ver_n}}}',
        )

    print("pipeline: done", flush=True)
    ctx.append_output("pipeline.ndjson", '{"step":"done"}')


if __name__ == "__main__":
    main()
