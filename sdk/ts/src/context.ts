/** Контекст задачи (Node.js): читает env-переменные + `GET /sdk/context`. */

import { apiRequest } from "./http.js";
import type { ParamValue, TaskContext } from "./types.js";

export async function fromEnv(): Promise<TaskContext> {
  const api = process.env["QFLOW_API"];
  const token = process.env["QFLOW_RUN_TOKEN"];
  if (!api || !token) {
    throw new Error("QFLOW_API и QFLOW_RUN_TOKEN должны быть заданы");
  }

  const ctx = await apiRequest<{
    run_id: number;
    task_id: number;
    project_id: number;
    profile: string;
    parameters: Record<string, ParamValue>;
  }>(api, token, "GET", "/sdk/context");

  return {
    api,
    token,
    runId: ctx.run_id,
    taskId: ctx.task_id,
    projectId: ctx.project_id,
    profile: ctx.profile,
    parameters: ctx.parameters,
  };
}

export function param<T extends ParamValue>(
  ctx: TaskContext,
  key: string,
  defaultValue: T,
): T {
  const v = ctx.parameters[key];
  if (v === undefined) return defaultValue;
  if (typeof defaultValue === "number") return Number(v) as T;
  if (typeof defaultValue === "boolean") return (v === true || v === "true") as unknown as T;
  return String(v) as T;
}
