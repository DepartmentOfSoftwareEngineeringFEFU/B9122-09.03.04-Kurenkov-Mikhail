"""Подключение к межзадачной шине (`WS /bus`): подписка на топики, публикация и
приём сообщений.
"""

from __future__ import annotations

import json
from typing import Any, Optional


class Bus:
    def __init__(self, ws: Any):
        self._ws = ws

    @classmethod
    def connect(cls, url: str) -> "Bus":
        from websocket import create_connection

        return cls(create_connection(url))

    def subscribe(self, topics: list[str]) -> None:
        """Подписывается на топики."""
        self._send({"type": "Subscribe", "topics": list(topics)})

    def unsubscribe(self, topics: list[str]) -> None:
        """Отписывается от топиков."""
        self._send({"type": "Unsubscribe", "topics": list(topics)})

    def publish(self, topic: str, payload: Any) -> None:
        """Публикует сообщение в топик."""
        self._send({"type": "Publish", "topic": topic, "payload": payload})

    def _send(self, msg: dict[str, Any]) -> None:
        self._ws.send(json.dumps(msg))

    def recv(self) -> Optional[dict[str, Any]]:
        """Следующее сообщение шины (`None`, если соединение закрыто)."""
        try:
            raw = self._ws.recv()
        except Exception:
            return None
        if not raw:
            return None
        return json.loads(raw)

    def close(self) -> None:
        self._ws.close()
