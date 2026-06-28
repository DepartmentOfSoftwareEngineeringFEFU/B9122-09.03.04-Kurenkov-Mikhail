"""Reference SDK код задач (Python): контекст запуска из окружения,
типизированный доступ к параметрам, каталог вывода запуска, межзадачная шина.
"""

from __future__ import annotations

import json
import os
import tempfile
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any


def param_str(params: dict[str, Any], key: str, default: str) -> str:
    """Строковое представление параметра (или `default`, если параметр отсутствует)."""
    if key not in params:
        return default
    v = params[key]
    if isinstance(v, bool):
        return "true" if v else "false"
    return str(v)


def param_int(params: dict[str, Any], key: str, default: int) -> int:
    """Целочисленное представление параметра (или `default`)."""
    if key not in params:
        return default
    v = params[key]
    if isinstance(v, bool):
        return default
    if isinstance(v, int):
        return v
    if isinstance(v, float):
        return int(v)
    if isinstance(v, str):
        try:
            return int(v)
        except ValueError:
            return default
    return default


def param_float(params: dict[str, Any], key: str, default: float) -> float:
    """Вещественное представление параметра (или `default`)."""
    if key not in params:
        return default
    v = params[key]
    if isinstance(v, bool):
        return default
    if isinstance(v, (int, float)):
        return float(v)
    if isinstance(v, str):
        try:
            return float(v)
        except ValueError:
            return default
    return default


def param_bool(params: dict[str, Any], key: str, default: bool) -> bool:
    """Логическое представление параметра (или `default`)."""
    if key not in params:
        return default
    v = params[key]
    if isinstance(v, bool):
        return v
    if isinstance(v, str):
        if v.lower() == "true":
            return True
        if v.lower() == "false":
            return False
        return default
    return default


def bus_url(api_base: str, token: str, project_id: int) -> str:
    """Адрес WS межзадачной шины из базового адреса HTTP API (схема http→ws, https→wss)."""
    if api_base.startswith("https://"):
        ws_base = "wss://" + api_base[len("https://") :]
    elif api_base.startswith("http://"):
        ws_base = "ws://" + api_base[len("http://") :]
    else:
        ws_base = api_base
    return f"{ws_base}/bus?token={token}&project={project_id}"


@dataclass
class Context:
    """Контекст запуска: адрес API + токен + данные `GET /sdk/context` + каталог вывода."""

    api: str
    token: str
    run_id: int
    task_id: int
    project_id: int
    profile: str
    parameters: dict[str, Any]
    run_dir: Path

    @classmethod
    def from_env(cls) -> "Context":
        """Собирает контекст из переменных окружения, выставляемых узлом при запуске
        (`QFLOW_API`, `QFLOW_RUN_TOKEN`, `QFLOW_RUN_DIR`), и `GET /sdk/context`.
        """
        api = os.environ["QFLOW_API"]
        token = os.environ["QFLOW_RUN_TOKEN"]
        run_dir = Path(os.environ.get("QFLOW_RUN_DIR", "."))

        req = urllib.request.Request(f"{api}/sdk/context", method="GET")
        req.add_header("Authorization", f"Bearer {token}")
        with urllib.request.urlopen(req) as resp:
            data = json.loads(resp.read())

        return cls(
            api=api,
            token=token,
            run_id=data["run_id"],
            task_id=data["task_id"],
            project_id=data["project_id"],
            profile=data["profile"],
            parameters=data["parameters"],
            run_dir=run_dir,
        )

    def param_str(self, key: str, default: str) -> str:
        return param_str(self.parameters, key, default)

    def param_int(self, key: str, default: int) -> int:
        return param_int(self.parameters, key, default)

    def param_float(self, key: str, default: float) -> float:
        return param_float(self.parameters, key, default)

    def param_bool(self, key: str, default: bool) -> bool:
        return param_bool(self.parameters, key, default)

    def bus_url(self) -> str:
        """Адрес WS межзадачной шины текущего проекта."""
        return bus_url(self.api, self.token, self.project_id)

    def bus(self) -> "Bus":
        """Подключается к межзадачной шине текущего проекта."""
        from .bus import Bus

        return Bus.connect(self.bus_url())

    def append_output(self, name: str, line: str) -> None:
        """Дописывает строку (с переводом строки) в файл каталога вывода запуска,
        создавая недостающие родительские каталоги.
        """
        path = self.run_dir / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "a", encoding="utf-8") as f:
            f.write(line + "\n")

    def write_output_bytes(self, name: str, data: bytes) -> None:
        """Записывает байты в файл каталога вывода запуска,
        создавая недостающие родительские каталоги.
        Бинарный аналог `append_output` (перезаписывает файл целиком).
        """
        path = self.run_dir / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)

    # --- управление запусками ---

    def create_run(
        self,
        task_id: int,
        profile: str,
        params: "dict[str, Any] | None" = None,
    ) -> "dict[str, Any]":
        """Создаёт запуск задачи от имени текущего токена."""
        from .runs import create_run as _create_run

        return _create_run(self.api, self.token, task_id, profile, params or {})

    def stop_run(self, run_id: int) -> None:
        """Останавливает запуск."""
        from .runs import stop_run as _stop_run

        _stop_run(self.api, self.token, run_id)

    # --- артефакты ---

    def push_artifact(
        self,
        artifact_name: str,
        files: "list[tuple[str, bytes]]",
        metadata: "dict[str, str] | None" = None,
    ) -> "dict[str, Any]":
        """Регистрирует версию артефакта текущего проекта (content-addressed)."""
        from .artifacts import push_artifact as _push_artifact

        return _push_artifact(self.api, self.token, self.project_id, artifact_name, files, metadata)

    def download_json(
        self,
        project_name: str,
        artifact_name: str,
        version: "int | str",
        filename: str,
    ) -> "tuple[int, Any]":
        """Скачивает версию артефакта во временный каталог, читает и парсит из неё
        один JSON-файл `filename`. Возвращает `(номер версии, разобранный JSON)`.
        Как и `download_artifact`, регистрирует артефакт как вход запуска.
        """
        tmp = Path(tempfile.mkdtemp(prefix="qflow-dl-"))
        version_n = self.download_artifact(project_name, artifact_name, version, tmp)
        data = json.loads((tmp / filename).read_text(encoding="utf-8"))
        return version_n, data

    def download_artifact(
        self,
        project_name: str,
        artifact_name: str,
        version: "int | str",
        local_dir: Path,
    ) -> int:
        """Скачивает все файлы версии артефакта в `local_dir`. Возвращает разрешённый номер версии.
        Автоматически регистрирует артефакт как входные данные запуска (`POST /runs/{run_id}/inputs`).
        """
        from .artifacts import download_artifact as _download_artifact, ensure_artifact
        from ._http import request as _request

        version_n = _download_artifact(self.api, self.token, project_name, artifact_name, version, local_dir)

        try:
            projects = _request(self.api, self.token, "GET", "/projects") or []
            project = next((p for p in projects if p["name"] == project_name), None)
            if project is not None:
                artifact = ensure_artifact(self.api, self.token, project["id"], artifact_name)
                _request(
                    self.api, self.token, "POST", f"/runs/{self.run_id}/inputs",
                    json_body={"artifact_id": artifact["id"], "number": version_n},
                )
        except Exception:
            pass

        return version_n

    def set_artifact_alias(
        self,
        artifact_name: str,
        alias: str,
        version_number: int,
    ) -> None:
        """Устанавливает псевдоним для версии артефакта текущего проекта."""
        from .artifacts import ensure_artifact, set_alias

        artifact = ensure_artifact(self.api, self.token, self.project_id, artifact_name)
        set_alias(self.api, self.token, artifact["id"], alias, version_number)

    def get_run(self, run_id: int) -> "dict[str, Any]":
        """Возвращает RunView запуска."""
        from .runs import get_run as _get_run

        return _get_run(self.api, self.token, run_id)

    def find_task_by_name(self, name: str) -> "dict[str, Any]":
        """Находит задачу по имени в текущем проекте."""
        from ._http import request

        tasks = request(self.api, self.token, "GET", f"/projects/{self.project_id}/tasks") or []
        for t in tasks:
            if t.get("name") == name:
                return t
        raise ValueError(f"задача '{name}' не найдена в проекте {self.project_id}")

    def list_tasks(self) -> "list[dict[str, Any]]":
        """Список всех задач текущего проекта."""
        from ._http import request

        return request(self.api, self.token, "GET", f"/projects/{self.project_id}/tasks") or []

    def list_runs(self, task_id: int) -> "list[dict[str, Any]]":
        """Список запусков задачи."""
        from .runs import list_runs as _list_runs

        return _list_runs(self.api, self.token, task_id)

    def list_artifacts(self) -> "list[dict[str, Any]]":
        """Список всех артефактов текущего проекта."""
        from .artifacts import list_artifacts as _list_artifacts

        return _list_artifacts(self.api, self.token, self.project_id)

    def list_artifact_versions(self, artifact_id: int) -> "list[dict[str, Any]]":
        """Список версий артефакта."""
        from .artifacts import list_artifact_versions as _list_artifact_versions

        return _list_artifact_versions(self.api, self.token, artifact_id)
