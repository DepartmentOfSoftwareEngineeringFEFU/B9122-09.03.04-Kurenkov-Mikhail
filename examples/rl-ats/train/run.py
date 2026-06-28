"""Задача обучения RL-агента (tabular Q-learning) на датасете OHLCV."""

from __future__ import annotations

import json
import sys

sys.path.insert(0, "/app")
from agent import features as feat
from agent.qlearn import QAgent

from qflow import Context


def main() -> None:
    ctx = Context.from_env()

    episodes = ctx.param_int("episodes", 50)
    lr = ctx.param_float("lr", 0.1)
    gamma = ctx.param_float("gamma", 0.99)
    seed = ctx.param_int("seed", 42)
    fast_w = ctx.param_int("fast_window", 5)
    slow_w = ctx.param_int("slow_window", 20)
    dataset_ver = ctx.param_str("dataset_version", "prod")
    project = ctx.param_str("project", "rl-ats")
    dataset_artifact = ctx.param_str("dataset_artifact", "datasets/test_dataset")
    model_artifact = ctx.param_str("model_artifact", "ml/model")
    epsilon_start = 0.5
    epsilon_end = 0.05

    print(f"train: downloading {dataset_artifact}:{dataset_ver}", flush=True)
    ver_n, bars = ctx.download_json(
        project, dataset_artifact, dataset_ver, "dataset.json"
    )
    closes = [b["c"] for b in bars]
    print(f"train: {len(closes)} bars, dataset_version={ver_n}", flush=True)

    agent = QAgent(lr=lr, gamma=gamma, seed=seed)
    rewards: list[float] = []

    for ep in range(episodes):
        eps = epsilon_start + (epsilon_end - epsilon_start) * ep / max(1, episodes - 1)
        total_reward = 0.0

        for i in range(slow_w, len(closes) - 1):
            window = closes[max(0, i - slow_w) : i + 1]
            f = feat.compute_features(window, fast=fast_w, slow=slow_w)
            state = feat.state_from_features(f)
            if state < 0:
                continue

            action = agent.act_epsilon_greedy(state, eps)
            new_pos = {0: 0, 1: 1, 2: -1}[action]
            next_ret = closes[i + 1] / closes[i] - 1.0
            reward = new_pos * next_ret
            total_reward += reward

            window2 = closes[max(0, i + 1 - slow_w) : i + 2]
            f2 = feat.compute_features(window2, fast=fast_w, slow=slow_w)
            next_state = feat.state_from_features(f2)
            if next_state >= 0:
                agent.update(state, action, reward, next_state)

        rewards.append(total_reward)
        # Лог по эпохе (окно train строит кривую награды из этих строк).
        print(
            f"ep {ep + 1}/{episodes} reward={total_reward:.4f} eps={eps:.3f}",
            flush=True,
        )
        ctx.append_output(
            "train.ndjson", json.dumps({"ep": ep + 1, "reward": total_reward})
        )

    mean_reward = sum(rewards) / len(rewards) if rewards else 0.0
    ctx.append_output("train.ndjson", json.dumps({"mean": mean_reward}))
    print(f"train: done mean_reward={mean_reward:.4f}", flush=True)

    model_payload = {
        **agent.to_dict(),
        "fast_window": fast_w,
        "slow_window": slow_w,
    }
    payload = json.dumps(model_payload, ensure_ascii=False).encode("utf-8")
    result = ctx.push_artifact(
        model_artifact,
        [("model.json", payload)],
        metadata={
            "task": "train",
            "run_id": str(ctx.run_id),
            "input.dataset": str(ver_n),
            "episodes": str(episodes),
            "mean_reward": f"{mean_reward:.6f}",
            "fast_window": str(fast_w),
            "slow_window": str(slow_w),
        },
    )
    print(f"train: pushed {model_artifact} version {result['number']}", flush=True)


if __name__ == "__main__":
    main()
