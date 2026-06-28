"""Задача сравнения backtest-отчётов.

Принимает параметр run_ids (CSV). Для каждого run_id находит артефакт
ml/backtest_report по метаданным run_id и строит таблицу сравнения.
"""

from __future__ import annotations

import json

from compare import compare
from qflow import Context


def _find_report_for_run(
    ctx: Context, project: str, report_artifact: str, bt_run_id: int
) -> dict | None:
    """Find backtest_report artifact version whose metadata.run_id == bt_run_id."""
    artifacts = ctx.list_artifacts()
    art = next((a for a in artifacts if a["name"] == report_artifact), None)
    if art is None:
        return None
    for ver in ctx.list_artifact_versions(art["id"]):
        if ver.get("metadata", {}).get("run_id") == str(bt_run_id):
            _, report = ctx.download_json(
                project, report_artifact, ver["number"], "report.json"
            )
            return report
    return None


def main() -> None:
    ctx = Context.from_env()
    run_ids_str = ctx.param_str("run_ids", "")
    project = ctx.param_str("project", "rl-ats")
    report_artifact = ctx.param_str("report_artifact", "ml/backtest_report")
    comparison_artifact = ctx.param_str("comparison_artifact", "ml/backtest_comparison")

    if not run_ids_str.strip():
        raise ValueError("параметр run_ids обязателен (CSV run_id бэктестов)")

    run_ids = [int(x.strip()) for x in run_ids_str.split(",") if x.strip()]
    print(f"compare: run_ids={run_ids}", flush=True)

    reports = []
    for rid in run_ids:
        print(f"compare: fetching {report_artifact} for run {rid}", flush=True)
        report = _find_report_for_run(ctx, project, report_artifact, rid)
        if report is None:
            print(f"compare: WARNING no report found for run {rid}", flush=True)
            continue
        reports.append(report)

    result = compare(reports)
    print(f"compare: {len(result['rows'])} reports compared", flush=True)

    payload = json.dumps(result, ensure_ascii=False).encode("utf-8")
    ver = ctx.push_artifact(
        comparison_artifact,
        [("comparison.json", payload)],
        metadata={
            "task": "compare_backtests",
            "run_id": str(ctx.run_id),
            "compared_runs": run_ids_str,
            "n_reports": str(len(result["rows"])),
        },
    )
    print(f"compare: pushed {comparison_artifact} version {ver['number']}", flush=True)


if __name__ == "__main__":
    main()
