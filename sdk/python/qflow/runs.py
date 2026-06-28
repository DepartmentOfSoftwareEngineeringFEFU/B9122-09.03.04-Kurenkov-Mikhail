"""SDK создания и управления запусками задач."""

from __future__ import annotations

from typing import Any

from ._http import request



def create_run(
    api: str,
    token: str,
    task_id: int,
    profile: str,
    params: dict[str, Any],
) -> dict[str, Any]:
    """Создаёт запуск задачи (`POST /tasks/{task_id}/runs`). Возвращает RunView."""
    return request(
        api, token, "POST", f"/tasks/{task_id}/runs",
        json_body={"profile": profile, "parameters": params},
    )


def stop_run(api: str, token: str, run_id: int) -> None:
    """Останавливает запуск (`POST /runs/{run_id}/stop`)."""
    request(api, token, "POST", f"/runs/{run_id}/stop")


def get_run(api: str, token: str, run_id: int) -> dict[str, Any]:
    """Возвращает RunView запуска (`GET /runs/{run_id}`)."""
    return request(api, token, "GET", f"/runs/{run_id}")


def list_runs(api: str, token: str, task_id: int) -> list[dict[str, Any]]:
    """Список запусков задачи (`GET /tasks/{task_id}/runs`)."""
    return request(api, token, "GET", f"/tasks/{task_id}/runs") or []
