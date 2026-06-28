"""Тесты SDK артефактов (Python): push_artifact, download_artifact."""

import hashlib
import json
import urllib.error
import urllib.request
from pathlib import Path

import pytest

from qflow.artifacts import download_artifact, push_artifact, sha256_hex


class FakeResponse:
    def __init__(self, payload: bytes):
        self._payload = payload

    def read(self) -> bytes:
        return self._payload

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def _hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _fake_server(responses: list[tuple[str, str, bytes]]):
    """Возвращает `urlopen`, отдающий ответы по очереди из `responses`.
    Каждый элемент — `(expected_method, expected_url_suffix, response_bytes)`.
    """
    calls: list[dict] = []

    def fake_urlopen(req):
        method = req.get_method()
        url = req.full_url
        if responses:
            exp_method, exp_suffix, resp_bytes = responses.pop(0)
            assert method == exp_method, f"ожидался {exp_method}, пришёл {method}"
            assert url.endswith(exp_suffix), f"ожидался суффикс {exp_suffix}, пришёл {url}"
        else:
            resp_bytes = b""
        calls.append({"method": method, "url": url})
        return FakeResponse(resp_bytes)

    return fake_urlopen, calls


def test_sha256_hex_matches_hashlib():
    data = b"hello"
    assert sha256_hex(data) == hashlib.sha256(data).hexdigest()


# --- push_artifact ---


def test_push_artifact_uploads_new_blob_and_registers_version(monkeypatch, tmp_path):
    content = b"model weights"
    h = _hex(content)
    artifact_id = 5

    responses = [
        # list_artifacts
        ("GET", "/projects/3/artifacts", json.dumps([]).encode()),
        # create_artifact
        ("POST", "/projects/3/artifacts", json.dumps({"id": artifact_id, "name": "model", "project_id": 3}).encode()),
        # has_blob → 404 → raises HTTPError in fake
        # We patch has_blob directly to avoid HEAD complexity
        # put_blob
        ("POST", "/blobs", json.dumps({"hash": h}).encode()),
        # register_version
        ("POST", f"/artifacts/{artifact_id}/versions", json.dumps({"number": 1, "entries": [], "metadata": {}}).encode()),
    ]

    captured_blobs: list[bytes] = []
    captured_version_body: list[dict] = []

    def fake_urlopen(req):
        method = req.get_method()
        url = req.full_url

        if method == "GET" and url.endswith(f"/projects/3/artifacts"):
            return FakeResponse(json.dumps([]).encode())
        if method == "POST" and url.endswith("/projects/3/artifacts"):
            return FakeResponse(json.dumps({"id": artifact_id, "name": "model", "project_id": 3}).encode())
        if method == "HEAD" and f"/blobs/{h}" in url:
            raise urllib.error.HTTPError(url, 404, "Not Found", {}, None)
        if method == "POST" and url.endswith("/blobs"):
            captured_blobs.append(req.data)
            return FakeResponse(json.dumps({"hash": h}).encode())
        if method == "POST" and url.endswith(f"/artifacts/{artifact_id}/versions"):
            captured_version_body.append(json.loads(req.data))
            return FakeResponse(json.dumps({"number": 1, "entries": [], "metadata": {}}).encode())
        raise AssertionError(f"неожиданный запрос: {method} {url}")

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)

    version = push_artifact("http://localhost:8080", "tok", 3, "model", [("weights.bin", content)])

    assert version["number"] == 1
    assert captured_blobs == [content]
    assert captured_version_body[0]["entries"][0]["hash"] == h
    assert captured_version_body[0]["entries"][0]["path"] == "weights.bin"
    assert captured_version_body[0]["entries"][0]["size"] == len(content)


def test_push_artifact_skips_existing_blob(monkeypatch):
    content = b"already uploaded"
    h = _hex(content)
    artifact_id = 9

    def fake_urlopen(req):
        method = req.get_method()
        url = req.full_url
        if method == "GET" and url.endswith("/projects/1/artifacts"):
            return FakeResponse(json.dumps([{"id": artifact_id, "name": "data", "project_id": 1}]).encode())
        if method == "HEAD" and f"/blobs/{h}" in url:
            return FakeResponse(b"")  # blob exists
        if method == "POST" and url.endswith("/blobs"):
            raise AssertionError("не должны загружать существующий blob")
        if method == "POST" and url.endswith(f"/artifacts/{artifact_id}/versions"):
            return FakeResponse(json.dumps({"number": 2, "entries": [], "metadata": {}}).encode())
        raise AssertionError(f"неожиданный запрос: {method} {url}")

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)

    version = push_artifact("http://localhost:8080", "tok", 1, "data", [("file.txt", content)])
    assert version["number"] == 2


# --- download_artifact ---


def test_download_artifact_by_version_number(monkeypatch, tmp_path):
    content = b"artifact content"
    artifact_id = 7

    def fake_urlopen(req):
        method = req.get_method()
        url = req.full_url
        if method == "GET" and url.endswith("/projects"):
            return FakeResponse(json.dumps([{"id": 2, "name": "proj"}]).encode())
        if method == "GET" and url.endswith("/projects/2/artifacts"):
            return FakeResponse(json.dumps([{"id": artifact_id, "name": "signals", "project_id": 2}]).encode())
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/1"):
            entries = [{"path": "signals.ndjson", "hash": "abc", "size": len(content)}]
            return FakeResponse(json.dumps({"number": 1, "entries": entries, "metadata": {}}).encode())
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/1/files/signals.ndjson"):
            return FakeResponse(content)
        raise AssertionError(f"неожиданный запрос: {method} {url}")

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)

    download_artifact("http://localhost:8080", "tok", "proj", "signals", 1, tmp_path)

    assert (tmp_path / "signals.ndjson").read_bytes() == content


def test_download_artifact_by_alias(monkeypatch, tmp_path):
    content = b"latest content"
    artifact_id = 3

    def fake_urlopen(req):
        method = req.get_method()
        url = req.full_url
        if method == "GET" and url.endswith("/projects"):
            return FakeResponse(json.dumps([{"id": 1, "name": "myproject"}]).encode())
        if method == "GET" and url.endswith("/projects/1/artifacts"):
            return FakeResponse(json.dumps([{"id": artifact_id, "name": "model", "project_id": 1}]).encode())
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/aliases/latest"):
            return FakeResponse(json.dumps({"name": "latest", "number": 5, "is_system": True}).encode())
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/5"):
            entries = [{"path": "model.bin", "hash": "xyz", "size": len(content)}]
            return FakeResponse(json.dumps({"number": 5, "entries": entries, "metadata": {}}).encode())
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/5/files/model.bin"):
            return FakeResponse(content)
        raise AssertionError(f"неожиданный запрос: {method} {url}")

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)

    download_artifact("http://localhost:8080", "tok", "myproject", "model", "latest", tmp_path)

    assert (tmp_path / "model.bin").read_bytes() == content


def test_download_artifact_creates_nested_dirs(monkeypatch, tmp_path):
    content = b"nested"
    artifact_id = 2

    def fake_urlopen(req):
        url = req.full_url
        method = req.get_method()
        if method == "GET" and url.endswith("/projects"):
            return FakeResponse(json.dumps([{"id": 1, "name": "p"}]).encode())
        if method == "GET" and url.endswith("/projects/1/artifacts"):
            return FakeResponse(json.dumps([{"id": artifact_id, "name": "a", "project_id": 1}]).encode())
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/2"):
            entries = [{"path": "a/b/c.txt", "hash": "h", "size": len(content)}]
            return FakeResponse(json.dumps({"number": 2, "entries": entries, "metadata": {}}).encode())
        if method == "GET" and "/files/a/b/c.txt" in url:
            return FakeResponse(content)
        raise AssertionError(f"неожиданный запрос: {method} {url}")

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)
    download_artifact("http://localhost:8080", "tok", "p", "a", 2, tmp_path)
    assert (tmp_path / "a" / "b" / "c.txt").read_bytes() == content
