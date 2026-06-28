"""Тесты логики построения графа зависимостей."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

from depgraph import build_graph


def _tasks():
    return [{"id": 1, "name": "ml/train"}, {"id": 2, "name": "ml/backtest"}]


def _runs():
    return {
        1: [{"id": 10, "status": "succeeded", "profile": "release",
              "initiator": {"kind": "user", "id": 7}, "outputs": [1], "inputs": []}],
        2: [{"id": 11, "status": "succeeded", "profile": "release",
              "initiator": {"kind": "run", "id": 10}, "outputs": [2], "inputs": [1]}],
    }


def _artifact_versions():
    return [
        {
            "artifact_id": 100,
            "artifact_name": "ml/model",
            "number": 1,
            "version_id": 1,
            "metadata": {"run_id": "10", "task": "train"},
        },
        {
            "artifact_id": 101,
            "artifact_name": "ml/backtest_report",
            "number": 1,
            "version_id": 2,
            "metadata": {"run_id": "11", "task": "backtest"},
        },
        {
            "artifact_id": 102,
            "artifact_name": "datasets/test_dataset",
            "number": 1,
            "version_id": 3,
            "metadata": {},
        },
    ]


def test_all_runs_become_nodes():
    g = build_graph(_tasks(), _runs(), _artifact_versions())
    run_nodes = [n for n in g["nodes"] if n["type"] == "run"]
    assert {n["run_id"] for n in run_nodes} == {10, 11}


def test_all_artifact_versions_become_nodes():
    g = build_graph(_tasks(), _runs(), _artifact_versions())
    av_nodes = [n for n in g["nodes"] if n["type"] == "artifact_version"]
    assert len(av_nodes) == 3


def test_produced_edge_exists():
    g = build_graph(_tasks(), _runs(), _artifact_versions())
    edges = g["edges"]
    produced = [e for e in edges if e["relation"] == "produced"]
    sources = {e["source"] for e in produced}
    assert "run_10" in sources


def test_started_by_edge_exists():
    g = build_graph(_tasks(), _runs(), _artifact_versions())
    edges = g["edges"]
    sb = [e for e in edges if e["relation"] == "started_by" and e["source"].startswith("run_")]
    assert len(sb) == 1
    assert sb[0]["source"] == "run_10"
    assert sb[0]["target"] == "run_11"


def test_consumed_by_edge_exists():
    g = build_graph(_tasks(), _runs(), _artifact_versions())
    consumed = [e for e in g["edges"] if e["relation"] == "consumed_by"]
    assert len(consumed) == 1
    assert consumed[0]["source"] == "artifact_100_v1"
    assert consumed[0]["target"] == "run_11"


def test_empty_input_produces_empty_graph():
    g = build_graph([], {}, [])
    assert g["nodes"] == []
    assert g["edges"] == []


def test_run_without_initiator_no_started_by_edge():
    g = build_graph(
        [{"id": 1, "name": "ml/train"}],
        {1: [{"id": 5, "status": "succeeded", "profile": "release",
               "initiator": None, "outputs": [], "inputs": []}]},
        [],
    )
    sb = [e for e in g["edges"] if e["relation"] == "started_by"]
    assert sb == []


def test_user_initiator_creates_user_node_and_edge():
    g = build_graph(_tasks(), _runs(), _artifact_versions())
    user_nodes = [n for n in g["nodes"] if n["type"] == "user"]
    assert {n["user_id"] for n in user_nodes} == {7}
    sb = [e for e in g["edges"] if e["relation"] == "started_by"]
    user_sb = [e for e in sb if e["source"] == "user_7"]
    assert len(user_sb) == 1
    assert user_sb[0]["target"] == "run_10"


def test_same_user_initiator_deduplicated_to_one_node():
    runs = {
        1: [
            {"id": 10, "status": "succeeded", "profile": "release",
             "initiator": {"kind": "user", "id": 7}, "outputs": [], "inputs": []},
            {"id": 11, "status": "succeeded", "profile": "release",
             "initiator": {"kind": "user", "id": 7}, "outputs": [], "inputs": []},
        ],
    }
    g = build_graph([{"id": 1, "name": "ml/train"}], runs, [])
    user_nodes = [n for n in g["nodes"] if n["type"] == "user"]
    assert len(user_nodes) == 1
    sb = [e for e in g["edges"] if e["relation"] == "started_by"]
    assert {e["target"] for e in sb} == {"run_10", "run_11"}
    assert {e["source"] for e in sb} == {"user_7"}
