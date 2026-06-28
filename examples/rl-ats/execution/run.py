"""Задача исполнения: RL-агент в реальном времени.

Подписывается на ohlcv/{symbol}, разрешает ml/model:prod каждые N баров
(горячая замена при смене псевдонима), торгует жадно, публикует сигналы и
дописывает signals.ndjson — каждая запись содержит model_version.
"""

from __future__ import annotations

import json
import sys

sys.path.insert(0, "/app")
from agent import features as feat
from agent.qlearn import QAgent

from qflow import Context


def _download_model(
    ctx: Context, project: str, artifact: str, alias: str
) -> tuple[QAgent, int, int, int]:
    """Download model, return (agent, version_number, fast_window, slow_window)."""
    ver_n, model_d = ctx.download_json(project, artifact, alias, "model.json")
    agent = QAgent.from_dict(model_d)
    fast_w = model_d.get("fast_window", 5)
    slow_w = model_d.get("slow_window", 20)
    return agent, ver_n, fast_w, slow_w


def main() -> None:
    ctx = Context.from_env()

    symbol = ctx.param_str("symbol", "demo")
    model_alias = ctx.param_str("model_alias", "prod")
    recheck_every = ctx.param_int("recheck_every", 10)
    project = ctx.param_str("project", "rl-ats")
    model_artifact = ctx.param_str("model_artifact", "ml/model")

    ohlcv_topic = f"ohlcv/{symbol}"
    signals_topic = f"signals/{symbol}"

    agent, model_ver, fast_w, slow_w = _download_model(
        ctx, project, model_artifact, model_alias
    )
    print(
        f"execution: run={ctx.run_id} symbol={symbol} model_v={model_ver} "
        f"fast={fast_w} slow={slow_w}",
        flush=True,
    )

    bus = ctx.bus()
    bus.subscribe([ohlcv_topic])

    closes: list[float] = []
    bar_count = 0
    position = 0  # 0=flat, 1=long, -1=short

    while True:
        msg = bus.recv()
        if msg is None:
            print("execution: bus closed", flush=True)
            break
        if msg.get("type") != "Message" or msg.get("topic") != ohlcv_topic:
            continue

        candle = msg["payload"]
        closes.append(float(candle["c"]))
        bar_count += 1

        # Periodically re-resolve prod alias (hot-swap)
        if bar_count % recheck_every == 0:
            try:
                new_agent, new_ver, new_fast, new_slow = _download_model(
                    ctx, project, model_artifact, model_alias
                )
                if new_ver != model_ver:
                    agent, model_ver, fast_w, slow_w = new_agent, new_ver, new_fast, new_slow
                    print(f"execution: hot-swap to model v{model_ver}", flush=True)
            except Exception as e:
                print(f"execution: model re-resolve failed: {e}", flush=True)

        if len(closes) < slow_w:
            continue

        window = closes[-slow_w:]
        f = feat.compute_features(window, fast=fast_w, slow=slow_w)
        state = feat.state_from_features(f)
        if state < 0:
            continue

        action = agent.act_greedy(state)
        new_pos = {0: 0, 1: 1, 2: -1}[action]

        if new_pos != position:
            position = new_pos
            signal = {
                "ts": int(candle["t"]),
                "side": {0: "flat", 1: "long", -1: "short"}[position],
                "price": float(candle["c"]),
                "model_version": model_ver,
            }
            bus.publish(signals_topic, signal)
            ctx.append_output("signals.ndjson", json.dumps(signal))
            print(
                f"signal {signal['side']} @ {signal['price']:.4f} "
                f"t={signal['ts']} model_v={model_ver}",
                flush=True,
            )

    bus.close()
    print("execution: finished", flush=True)


if __name__ == "__main__":
    main()
