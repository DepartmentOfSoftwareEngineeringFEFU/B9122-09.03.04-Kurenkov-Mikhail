"""Save/load Q-table to/from model.json."""

from __future__ import annotations

import json
from pathlib import Path

from qlearn import QAgent


def save(agent: QAgent, path: "str | Path") -> None:
    Path(path).write_text(
        json.dumps(agent.to_dict(), ensure_ascii=False),
        encoding="utf-8",
    )


def load(path: "str | Path") -> QAgent:
    d = json.loads(Path(path).read_text(encoding="utf-8"))
    return QAgent.from_dict(d)
