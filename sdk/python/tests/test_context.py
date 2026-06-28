"""Тесты SDK-контекста (Python): типизированные параметры, каталог вывода, bus_url."""

import json
import urllib.request
from pathlib import Path

import pytest

from qflow.context import Context, bus_url, param_bool, param_float, param_int, param_str


def params():
    return {
        "symbol": "BTC",
        "fast": 5,
        "volatility": 0.02,
        "dry_run": True,
    }


def test_reads_typed_params_with_fallback_to_default():
    p = params()
    assert param_str(p, "symbol", "demo") == "BTC"
    assert param_str(p, "missing", "demo") == "demo"

    assert param_int(p, "fast", 1) == 5
    assert param_int(p, "missing", 1) == 1

    assert param_float(p, "volatility", 0.0) == 0.02
    assert param_float(p, "missing", 0.0) == 0.0

    assert param_bool(p, "dry_run", False) is True
    assert param_bool(p, "missing", False) is False


def test_coerces_across_types_via_string_parse():
    p = params()
    assert param_int(p, "volatility", 0) == 0  # float -> int truncation
    assert param_float(p, "fast", 0.0) == 5.0  # int -> float
    assert param_int({"n": "7"}, "n", 0) == 7  # строка -> int
    assert param_float({"x": "1.5"}, "x", 0.0) == 1.5  # строка -> float
    assert param_bool({"b": "true"}, "b", False) is True


def test_context_param_accessors_delegate_to_free_functions():
    ctx = Context(
        api="http://localhost:8080",
        token="tok",
        run_id=1,
        task_id=1,
        project_id=7,
        profile="release",
        parameters=params(),
        run_dir=Path("."),
    )
    assert ctx.param_str("symbol", "demo") == "BTC"
    assert ctx.param_int("fast", 1) == 5
    assert ctx.param_float("volatility", 0.0) == 0.02
    assert ctx.param_bool("dry_run", False) is True


def test_append_output_creates_run_dir_and_appends_lines(tmp_path):
    ctx = Context(
        api="http://localhost:8080",
        token="tok",
        run_id=1,
        task_id=1,
        project_id=7,
        profile="release",
        parameters={},
        run_dir=tmp_path / "nested",
    )

    ctx.append_output("signals.ndjson", json.dumps({"a": 1}))
    ctx.append_output("signals.ndjson", json.dumps({"a": 2}))

    content = (ctx.run_dir / "signals.ndjson").read_text(encoding="utf-8")
    assert content == '{"a": 1}\n{"a": 2}\n'


def test_bus_url_rewrites_scheme_and_adds_query():
    assert bus_url("http://localhost:8080", "tok", 1) == "ws://localhost:8080/bus?token=tok&project=1"
    assert bus_url("https://api.example", "tok", 2) == "wss://api.example/bus?token=tok&project=2"


def test_context_bus_url_uses_api_token_and_project():
    ctx = Context(
        api="http://localhost:8080",
        token="tok",
        run_id=1,
        task_id=1,
        project_id=7,
        profile="release",
        parameters={},
        run_dir=Path("."),
    )
    assert ctx.bus_url() == "ws://localhost:8080/bus?token=tok&project=7"


class _FakeResponse:
    def __init__(self, payload: bytes):
        self._payload = payload

    def read(self):
        return self._payload

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def test_from_env_reads_run_context(monkeypatch, tmp_path):
    payload = json.dumps(
        {
            "run_id": 5,
            "task_id": 2,
            "project_id": 7,
            "profile": "release",
            "parameters": {"epochs": 7},
        }
    ).encode("utf-8")

    captured = {}

    def fake_urlopen(req):
        captured["url"] = req.full_url
        captured["authorization"] = req.get_header("Authorization")
        return _FakeResponse(payload)

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)
    monkeypatch.setenv("QFLOW_API", "http://localhost:8080")
    monkeypatch.setenv("QFLOW_RUN_TOKEN", "run-tok")
    monkeypatch.setenv("QFLOW_RUN_DIR", str(tmp_path))

    ctx = Context.from_env()

    assert captured["url"] == "http://localhost:8080/sdk/context"
    assert captured["authorization"] == "Bearer run-tok"
    assert ctx.run_id == 5
    assert ctx.task_id == 2
    assert ctx.project_id == 7
    assert ctx.profile == "release"
    assert ctx.param_int("epochs", 0) == 7
    assert ctx.param_int("missing", 42) == 42
    assert ctx.run_dir == tmp_path


def test_from_env_requires_api_and_token(monkeypatch):
    monkeypatch.delenv("QFLOW_API", raising=False)
    monkeypatch.delenv("QFLOW_RUN_TOKEN", raising=False)
    with pytest.raises(KeyError):
        Context.from_env()


def test_write_output_bytes_creates_file_with_binary_content(tmp_path):
    ctx = Context(
        api="http://localhost:8080",
        token="tok",
        run_id=1,
        task_id=1,
        project_id=7,
        profile="release",
        parameters={},
        run_dir=tmp_path / "run",
    )

    data = b"\x00\x01\x02\x03binary data"
    ctx.write_output_bytes("subdir/output.bin", data)

    assert (ctx.run_dir / "subdir" / "output.bin").read_bytes() == data


def test_download_artifact_registers_run_input(monkeypatch, tmp_path):
    """download_artifact в Context должен регистрировать артефакт как входные данные запуска."""
    content = b"artifact bytes"
    artifact_id = 7
    run_id = 42
    project_id = 2

    registered_inputs: list[dict] = []

    def fake_urlopen(req):
        method = req.get_method()
        url = req.full_url

        # download_artifact внутри _download_artifact
        if method == "GET" and url.endswith("/projects"):
            return _FakeResponse(json.dumps([{"id": project_id, "name": "proj"}]).encode())
        if method == "GET" and url.endswith(f"/projects/{project_id}/artifacts"):
            return _FakeResponse(
                json.dumps([{"id": artifact_id, "name": "signals", "project_id": project_id}]).encode()
            )
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/1"):
            entries = [{"path": "data.bin", "hash": "abc", "size": len(content)}]
            return _FakeResponse(json.dumps({"number": 1, "entries": entries, "metadata": {}}).encode())
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/1/files/data.bin"):
            return _FakeResponse(content)

        # регистрация входа: GET /projects (повторный для ensure_artifact)
        # ensure_artifact использует list_artifacts → /projects/{id}/artifacts (уже обработан выше)

        # POST /runs/{run_id}/inputs
        if method == "POST" and url.endswith(f"/runs/{run_id}/inputs"):
            registered_inputs.append(json.loads(req.data))
            return _FakeResponse(json.dumps({"id": 1}).encode())

        raise AssertionError(f"неожиданный запрос: {method} {url}")

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)

    ctx = Context(
        api="http://localhost:8080",
        token="tok",
        run_id=run_id,
        task_id=1,
        project_id=project_id,
        profile="release",
        parameters={},
        run_dir=tmp_path,
    )

    version_n = ctx.download_artifact("proj", "signals", 1, tmp_path / "dl")

    assert version_n == 1
    assert (tmp_path / "dl" / "data.bin").read_bytes() == content
    assert len(registered_inputs) == 1
    assert registered_inputs[0]["artifact_id"] == artifact_id
    assert registered_inputs[0]["number"] == 1


def test_download_json_downloads_into_temp_and_parses(tmp_path):
    """download_json скачивает версию во временный каталог, читает и парсит один
    JSON-файл, возвращая (номер версии, данные)."""
    ctx = Context(
        api="http://localhost:8080",
        token="tok",
        run_id=1,
        task_id=1,
        project_id=7,
        profile="release",
        parameters={},
        run_dir=tmp_path,
    )

    seen: dict = {}

    def fake_download(project_name, artifact_name, version, local_dir):
        seen["args"] = (project_name, artifact_name, version)
        Path(local_dir).mkdir(parents=True, exist_ok=True)
        (Path(local_dir) / "dataset.json").write_text(
            json.dumps({"bars": [1, 2, 3]}), encoding="utf-8"
        )
        return 9

    ctx.download_artifact = fake_download  # подменяем метод экземпляра

    ver_n, data = ctx.download_json("rl-ats", "datasets/test_dataset", "prod", "dataset.json")

    assert ver_n == 9
    assert data == {"bars": [1, 2, 3]}
    assert seen["args"] == ("rl-ats", "datasets/test_dataset", "prod")


def test_download_artifact_continues_on_registration_failure(monkeypatch, tmp_path):
    """Если регистрация входа падает, скачивание не должно упасть."""
    content = b"data"
    artifact_id = 3

    call_count = {"projects": 0}

    def fake_urlopen(req):
        method = req.get_method()
        url = req.full_url

        if method == "GET" and url.endswith("/projects"):
            call_count["projects"] += 1
            if call_count["projects"] == 1:
                # первый вызов для _download_artifact
                return _FakeResponse(json.dumps([{"id": 1, "name": "myproj"}]).encode())
            # второй вызов для регистрации — симулируем ошибку сети
            raise OSError("network error")
        if method == "GET" and url.endswith("/projects/1/artifacts"):
            return _FakeResponse(
                json.dumps([{"id": artifact_id, "name": "mdl", "project_id": 1}]).encode()
            )
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/2"):
            entries = [{"path": "f.bin", "hash": "h", "size": len(content)}]
            return _FakeResponse(json.dumps({"number": 2, "entries": entries, "metadata": {}}).encode())
        if method == "GET" and url.endswith(f"/artifacts/{artifact_id}/versions/2/files/f.bin"):
            return _FakeResponse(content)

        raise AssertionError(f"неожиданный запрос: {method} {url}")

    monkeypatch.setattr(urllib.request, "urlopen", fake_urlopen)

    ctx = Context(
        api="http://localhost:8080",
        token="tok",
        run_id=99,
        task_id=1,
        project_id=1,
        profile="release",
        parameters={},
        run_dir=tmp_path,
    )

    # не должен бросать исключение несмотря на ошибку регистрации
    version_n = ctx.download_artifact("myproj", "mdl", 2, tmp_path / "out")

    assert version_n == 2
    assert (tmp_path / "out" / "f.bin").read_bytes() == content
