"""Тесты SDK запусков (Python): create_run, stop_run."""

import json
import urllib.request

import pytest

from qflow.runs import create_run, stop_run


class FakeResponse:
    def __init__(self, payload: bytes):
        self._payload = payload

    def read(self) -> bytes:
        return self._payload

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def test_create_run_posts_to_runs_endpoint(monkeypatch):
    captured: dict = {}
    payload = json.dumps({"id": 42, "status": "queued"}).encode()

    def fake_urlopen(req):
        captured["method"] = req.get_method()
        captured["url"] = req.full_url
        captured["body"] = json.loads(req.data)
        captured["auth"] = req.get_header("Authorization")
        return FakeResponse(payload)

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)

    result = create_run("http://localhost:8080", "tok", 7, "release", {"symbol": "BTC"})

    assert captured["method"] == "POST"
    assert captured["url"] == "http://localhost:8080/tasks/7/runs"
    assert captured["body"] == {"profile": "release", "parameters": {"symbol": "BTC"}}
    assert captured["auth"] == "Bearer tok"
    assert result["id"] == 42


def test_create_run_empty_params(monkeypatch):
    captured: dict = {}

    def fake_urlopen(req):
        captured["body"] = json.loads(req.data)
        return FakeResponse(json.dumps({"id": 1, "status": "queued"}).encode())

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)
    create_run("http://localhost:8080", "tok", 1, "debug", {})
    assert captured["body"]["parameters"] == {}


def test_stop_run_posts_to_stop_endpoint(monkeypatch):
    captured: dict = {}

    def fake_urlopen(req):
        captured["method"] = req.get_method()
        captured["url"] = req.full_url
        return FakeResponse(b"")

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)

    stop_run("http://localhost:8080", "tok", 42)

    assert captured["method"] == "POST"
    assert captured["url"] == "http://localhost:8080/runs/42/stop"
