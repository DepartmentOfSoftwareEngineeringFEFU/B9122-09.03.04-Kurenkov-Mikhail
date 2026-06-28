"""Строит граф зависимостей запусков ↔ версий артефактов из метаданных."""

from __future__ import annotations

from typing import Any


def build_graph(
    tasks: list[dict[str, Any]],
    runs_by_task: dict[int, list[dict[str, Any]]],
    artifact_versions: list[dict[str, Any]],
) -> dict[str, Any]:
    """Build dependency graph.

    Args:
        tasks: list of task dicts (id, name)
        runs_by_task: {task_id: [RunView, ...]}
        artifact_versions: list of (artifact, version) dicts each with
            keys: artifact_id, artifact_name, number, version_id (PK), metadata

    Returns:
        {"nodes": [...], "edges": [...]}
        Node types: "run", "artifact_version", "user"
        Edge types: "produced", "consumed_by", "started_by"
    """
    nodes: list[dict] = []
    edges: list[dict] = []

    run_node_id: dict[int, str] = {}        # run_id → node_id str
    ver_node_id: dict[int, str] = {}        # version PK → node_id str
    artver_node_id: dict[tuple, str] = {}   # (artifact_id, number) → node_id str
    user_node_id: dict[int, str] = {}       # user_id → node_id str (deduped)

    def ensure_user_node(uid: int) -> str:
        nid = user_node_id.get(uid)
        if nid is None:
            nid = f"user_{uid}"
            user_node_id[uid] = nid
            nodes.append(
                {
                    "id": nid,
                    "type": "user",
                    "label": f"пользователь #{uid}",
                    "user_id": uid,
                }
            )
        return nid

    for task in tasks:
        task_id = task["id"]
        task_name = task.get("name", str(task_id))
        for run in runs_by_task.get(task_id, []):
            rid = run["id"]
            nid = f"run_{rid}"
            run_node_id[rid] = nid
            nodes.append(
                {
                    "id": nid,
                    "type": "run",
                    "label": f"{task_name} #{rid}",
                    "run_id": rid,
                    "task_id": task_id,
                    "task_name": task_name,
                    "status": run.get("status"),
                    "profile": run.get("profile"),
                }
            )

    for av in artifact_versions:
        art_id = av["artifact_id"]
        num = av["number"]
        vid = av.get("version_id")
        nid = f"artifact_{art_id}_v{num}"
        if vid is not None:
            ver_node_id[vid] = nid
        artver_node_id[(art_id, num)] = nid
        nodes.append(
            {
                "id": nid,
                "type": "artifact_version",
                "label": f"{av.get('artifact_name', art_id)} v{num}",
                "artifact_id": art_id,
                "artifact_name": av.get("artifact_name"),
                "number": num,
                "version_id": vid,
                "metadata": av.get("metadata", {}),
            }
        )

    # Edges from run inputs/outputs (primary mechanism)
    for task in tasks:
        for run in runs_by_task.get(task["id"], []):
            rid = run["id"]
            run_nid = run_node_id.get(rid)
            if not run_nid:
                continue
            for ref in run.get("outputs", []):
                vid = ref["version_id"] if isinstance(ref, dict) else ref
                ver_nid = ver_node_id.get(vid)
                if ver_nid:
                    edges.append({"source": run_nid, "target": ver_nid, "relation": "produced"})
            for ref in run.get("inputs", []):
                vid = ref["version_id"] if isinstance(ref, dict) else ref
                ver_nid = ver_node_id.get(vid)
                if ver_nid:
                    edges.append({"source": ver_nid, "target": run_nid, "relation": "consumed_by"})
            # started_by: инициатор — родительский запуск или пользователь
            # (API: initiator = {"kind": "run"|"user", "id": N}).
            init = run.get("initiator")
            if isinstance(init, dict):
                kind = init.get("kind")
                iid = init.get("id")
                if iid is not None and kind == "run":
                    init_nid = run_node_id.get(int(iid))
                    if init_nid:
                        edges.append({"source": init_nid, "target": run_nid, "relation": "started_by"})
                elif iid is not None and kind == "user":
                    init_nid = ensure_user_node(int(iid))
                    edges.append({"source": init_nid, "target": run_nid, "relation": "started_by"})

    # Fallback: metadata-based produced edges for runs/versions where version_id is unavailable
    # (e.g. old data before Task 3). Only add if no produced edge already set for this version.
    produced_targets = {e["target"] for e in edges if e["relation"] == "produced"}
    for av in artifact_versions:
        meta = av.get("metadata", {})
        art_id = av["artifact_id"]
        num = av["number"]
        nid = artver_node_id.get((art_id, num))
        if not nid or nid in produced_targets:
            continue
        producer_run_id_str = meta.get("run_id")
        if producer_run_id_str:
            try:
                prod_nid = run_node_id.get(int(producer_run_id_str))
                if prod_nid:
                    edges.append({"source": prod_nid, "target": nid, "relation": "produced"})
            except (ValueError, TypeError):
                pass

    return {"nodes": nodes, "edges": edges}
