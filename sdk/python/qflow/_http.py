"""Внутренний HTTP-помощник SDK: авторизованный запрос к API платформы."""

from __future__ import annotations

import json
import urllib.request
from typing import Any, Optional


def request(
    api: str,
    token: str,
    method: str,
    path: str,
    json_body: Optional[Any] = None,
    raw_body: Optional[bytes] = None,
    raw_response: bool = False,
) -> Any:
    """Авторизованный HTTP-запрос к `{api}{path}`. Возвращает разобранный JSON
    (или `None` для пустого тела), а при `raw_response=True` — сырые байты.
    """
    if json_body is not None:
        data: Optional[bytes] = json.dumps(json_body).encode()
        content_type: Optional[str] = "application/json"
    elif raw_body is not None:
        data = raw_body
        content_type = "application/octet-stream"
    else:
        data = None
        content_type = None

    req = urllib.request.Request(f"{api}{path}", data=data, method=method)
    req.add_header("Authorization", f"Bearer {token}")
    if content_type:
        req.add_header("Content-Type", content_type)

    with urllib.request.urlopen(req) as resp:
        raw = resp.read()

    if raw_response:
        return raw
    return json.loads(raw) if raw else None
