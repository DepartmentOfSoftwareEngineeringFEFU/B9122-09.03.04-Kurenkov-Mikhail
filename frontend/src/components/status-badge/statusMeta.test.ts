import { describe, it, expect } from "vitest";
import { statusMeta } from "./statusMeta";

describe("statusMeta", () => {
  it("marks running as live with the running color", () => {
    expect(statusMeta("running")).toEqual({ color: "text-state-running", pulse: true });
  });

  it("marks succeeded as terminal", () => {
    expect(statusMeta("succeeded")).toEqual({ color: "text-state-succeeded", pulse: false });
  });

  it("falls back gracefully for an unknown status", () => {
    expect(statusMeta("weird")).toEqual({ color: "text-ink-dim", pulse: false });
  });

  it("is case-insensitive", () => {
    expect(statusMeta("RUNNING")).toEqual({ color: "text-state-running", pulse: true });
  });
});
