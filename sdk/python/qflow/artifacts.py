"""SDK регистрации и загрузки артефактов: content-addressed загрузка blob'ов,
регистрация версий, скачивание по имени и псевдониму.
"""

from __future__ import annotations

import hashlib
import urllib.error
from pathlib import Path
from typing import Any, Union

from ._http import request


def sha256_hex(data: bytes) -> str:
    """SHA-256 в hex — контентный адрес (совпадает с серверным CAS)."""
    return hashlib.sha256(data).hexdigest()


def list_artifacts(api: str, token: str, project_id: int) -> list[dict[str, Any]]:
    """Список артефактов проекта (`GET /projects/{project_id}/artifacts`)."""
    return request(api, token, "GET", f"/projects/{project_id}/artifacts") or []


def ensure_artifact(api: str, token: str, project_id: int, name: str) -> dict[str, Any]:
    """Находит артефакт по имени или создаёт его."""
    for a in list_artifacts(api, token, project_id):
        if a["name"] == name:
            return a
    return request(
        api, token, "POST", f"/projects/{project_id}/artifacts",
        json_body={"name": name},
    )


def has_blob(api: str, token: str, hash_: str) -> bool:
    """Проверяет наличие blob'а в CAS (`HEAD /blobs/{hash}`)."""
    try:
        request(api, token, "HEAD", f"/blobs/{hash_}")
        return True
    except urllib.error.HTTPError as exc:
        if exc.code == 404:
            return False
        raise


def put_blob(api: str, token: str, data: bytes) -> str:
    """Загружает blob и возвращает его хеш (`POST /blobs`)."""
    result = request(api, token, "POST", "/blobs", raw_body=data)
    return result["hash"]


def push_artifact(
    api: str,
    token: str,
    project_id: int,
    artifact_name: str,
    files: list[tuple[str, bytes]],
    metadata: "dict[str, str] | None" = None,
) -> dict[str, Any]:
    """Сквозная регистрация версии артефакта: ensure → дедупликация blob'ов → версия.
    `files` — список `(путь_в_манифесте, содержимое)`.
    """
    artifact = ensure_artifact(api, token, project_id, artifact_name)
    entries = []
    for path, data in files:
        h = sha256_hex(data)
        if not has_blob(api, token, h):
            put_blob(api, token, data)
        entries.append({"path": path, "hash": h, "size": len(data)})
    return request(
        api, token, "POST", f"/artifacts/{artifact['id']}/versions",
        json_body={"entries": entries, "metadata": metadata or {}},
    )


def list_artifact_versions(api: str, token: str, artifact_id: int) -> list[dict[str, Any]]:
    """Список версий артефакта (`GET /artifacts/{artifact_id}/versions`)."""
    return request(api, token, "GET", f"/artifacts/{artifact_id}/versions") or []


def download_artifact(
    api: str,
    token: str,
    project_name: str,
    artifact_name: str,
    version: Union[int, str],
    local_dir: Path,
) -> int:
    """Скачивает все файлы версии артефакта в `local_dir`. Возвращает разрешённый номер версии.
    `version` — номер версии (int или строка цифр) или псевдоним (например `"prod"`).
    """
    projects: list[dict] = request(api, token, "GET", "/projects") or []
    project = next((p for p in projects if p["name"] == project_name), None)
    if project is None:
        raise ValueError(f"проект '{project_name}' не найден")

    artifact = ensure_artifact(api, token, project["id"], artifact_name)
    artifact_id = artifact["id"]

    if isinstance(version, int) or (isinstance(version, str) and version.isdigit()):
        version_n = int(version)
    else:
        alias = request(api, token, "GET", f"/artifacts/{artifact_id}/aliases/{version}")
        version_n = alias["number"]

    ver = request(api, token, "GET", f"/artifacts/{artifact_id}/versions/{version_n}")
    local_dir = Path(local_dir)
    for entry in ver["entries"]:
        path = entry["path"]
        data = request(
            api, token, "GET",
            f"/artifacts/{artifact_id}/versions/{version_n}/files/{path}",
            raw_response=True,
        )
        dest = local_dir / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(data)
    return version_n


def set_alias(
    api: str,
    token: str,
    artifact_id: int,
    alias_name: str,
    version_number: int,
) -> dict[str, Any]:
    """Устанавливает псевдоним для версии артефакта (`POST /artifacts/{id}/aliases`)."""
    return request(
        api, token, "POST", f"/artifacts/{artifact_id}/aliases",
        json_body={"name": alias_name, "number": version_number},
    )
