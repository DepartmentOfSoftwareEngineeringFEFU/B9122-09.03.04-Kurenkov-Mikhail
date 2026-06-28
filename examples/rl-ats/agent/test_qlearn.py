"""Тесты чистой логики RL-агента (pytest, без сети и ввода-вывода)."""

import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).parent))

from features import N_STATES, compute_features, state_from_features
from qlearn import QAgent


# --- features ---

def test_features_returns_none_before_slow_window():
    closes = [100.0] * 10
    assert compute_features(closes, fast=5, slow=20) is None


def test_features_returns_tuple_after_slow_window():
    closes = [100.0] * 20
    f = compute_features(closes)
    assert f is not None
    assert isinstance(f, tuple) and len(f) == 2


def test_state_from_features_in_range():
    closes = [100.0] * 20
    f = compute_features(closes)
    s = state_from_features(f)
    assert 0 <= s < N_STATES


def test_state_from_none_returns_minus_one():
    assert state_from_features(None) == -1


def test_ratio_bucket_rising_trend():
    slow_w = 20
    closes = list(range(80, 80 + slow_w))  # fast avg > slow avg
    f = compute_features(closes, fast=5, slow=slow_w)
    assert f is not None
    ratio_bucket, _ = f
    assert ratio_bucket >= 3  # positive ratio → upper buckets


def test_ratio_bucket_falling_trend():
    slow_w = 20
    closes = list(range(80 + slow_w, 80, -1))  # fast avg < slow avg
    f = compute_features(closes, fast=5, slow=slow_w)
    assert f is not None
    ratio_bucket, _ = f
    assert ratio_bucket <= 1  # negative ratio → lower buckets


# --- QAgent ---

def test_agent_greedy_selects_best_action():
    agent = QAgent(seed=0)
    agent.q[0] = [0.0, 0.0, 1.0]
    assert agent.act_greedy(0) == 2


def test_agent_update_increases_targeted_q():
    agent = QAgent(lr=1.0, gamma=0.0, seed=0)
    agent.update(0, 1, 1.0, 0)
    assert agent.q[0][1] == pytest.approx(1.0)


def test_agent_update_decrements_penalised_q():
    agent = QAgent(lr=1.0, gamma=0.0, seed=0)
    agent.q[0] = [0.5, 0.5, 0.5]
    agent.update(0, 0, -1.0, 0)
    assert agent.q[0][0] < 0


def test_epsilon_greedy_explores_with_high_epsilon():
    agent = QAgent(seed=42)
    agent.q[0] = [100.0, 0.0, 0.0]  # greedy always picks 0
    actions = {agent.act_epsilon_greedy(0, 1.0) for _ in range(50)}
    assert len(actions) > 1


def test_epsilon_greedy_exploits_with_zero_epsilon():
    agent = QAgent(seed=42)
    agent.q[0] = [0.0, 100.0, 0.0]
    results = [agent.act_epsilon_greedy(0, 0.0) for _ in range(10)]
    assert all(r == 1 for r in results)


# --- serialization ---

def test_round_trip_serialization(tmp_path):
    agent = QAgent(lr=0.2, gamma=0.95, seed=7)
    agent.q[3] = [0.1, 0.5, -0.2]
    d = agent.to_dict()
    agent2 = QAgent.from_dict(d)
    assert agent2.lr == agent.lr
    assert agent2.gamma == agent.gamma
    assert agent2.q[3] == agent.q[3]


def test_model_io_save_load(tmp_path):
    sys.path.insert(0, str(Path(__file__).parent))
    import model_io  # noqa: PLC0415

    agent = QAgent(seed=1)
    agent.q[0] = [1.0, 2.0, 3.0]
    p = tmp_path / "model.json"
    model_io.save(agent, p)
    loaded = model_io.load(p)
    assert loaded.q[0] == [1.0, 2.0, 3.0]
