"""Задача построения графа зависимостей: задачи ↔ запуски ↔ версии артефактов."""

from __future__ import annotations

import json

from depgraph import build_graph
from qflow import Context


def main() -> None:
    ctx = Context.from_env()
    depgraph_artifact = ctx.param_str("depgraph_artifact", "ml/depgraph")
    print(f"depgraph: run={ctx.run_id} project={ctx.project_id}", flush=True)

    tasks = ctx.list_tasks()
    print(f"depgraph: {len(tasks)} tasks", flush=True)

    runs_by_task: dict[int, list[dict]] = {}
    for task in tasks:
        tid = task["id"]
        runs = ctx.list_runs(tid)
        runs_by_task[tid] = runs
        print(f"depgraph: task {task.get('name')} → {len(runs)} runs", flush=True)

    artifacts = ctx.list_artifacts()
    print(f"depgraph: {len(artifacts)} artifacts", flush=True)

    artifact_versions: list[dict] = []
    for art in artifacts:
        for ver in ctx.list_artifact_versions(art["id"]):
            artifact_versions.append(
                {
                    "artifact_id": art["id"],
                    "artifact_name": art["name"],
                    "number": ver["number"],
                    "version_id": ver.get("id"),
                    "metadata": ver.get("metadata", {}),
                }
            )

    print(f"depgraph: {len(artifact_versions)} artifact versions total", flush=True)

    graph = build_graph(tasks, runs_by_task, artifact_versions)
    print(
        f"depgraph: graph has {len(graph['nodes'])} nodes, {len(graph['edges'])} edges",
        flush=True,
    )

    payload = json.dumps(graph, ensure_ascii=False).encode("utf-8")
    ver = ctx.push_artifact(
        depgraph_artifact,
        [("graph.json", payload)],
        metadata={
            "task": "depgraph",
            "run_id": str(ctx.run_id),
            "n_nodes": str(len(graph["nodes"])),
            "n_edges": str(len(graph["edges"])),
        },
    )
    print(f"depgraph: pushed {depgraph_artifact} version {ver['number']}", flush=True)


if __name__ == "__main__":
    main()
