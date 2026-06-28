import { describe, it, expect } from "vitest";
import { validateRunParams, seedDefaults } from "./params";
import type { ParameterView } from "../api/types";

const params: ParameterView[] = [
  { name: "epochs", type: "int", min: 1, max: 100, required: true },
  { name: "lr", type: "float", min: 0, max: 1, required: false },
  { name: "use_gpu", type: "bool", min: null, max: null, required: false },
  { name: "tag", type: "string", min: null, max: null, required: false },
];

describe("validateRunParams", () => {
  it("coerces valid raw inputs to typed values", () => {
    const r = validateRunParams(params, {
      epochs: "50",
      lr: "0.01",
      use_gpu: true,
      tag: "exp-a",
    });
    expect(r.ok).toBe(true);
    expect(r.values).toEqual({
      epochs: 50,
      lr: 0.01,
      use_gpu: true,
      tag: "exp-a",
    });
  });

  it("flags a missing required parameter", () => {
    const r = validateRunParams(params, { epochs: "" });
    expect(r.ok).toBe(false);
    expect(r.errors.epochs).toMatch(/обязател/i);
  });

  it("omits optional empty parameters from values", () => {
    const r = validateRunParams(params, { epochs: "10", lr: "" });
    expect(r.ok).toBe(true);
    expect("lr" in r.values).toBe(false);
  });

  it("rejects a non-integer for int", () => {
    const r = validateRunParams(params, { epochs: "1.5" });
    expect(r.ok).toBe(false);
    expect(r.errors.epochs).toBeTruthy();
  });

  it("rejects a value below min", () => {
    const r = validateRunParams(params, { epochs: "0" });
    expect(r.ok).toBe(false);
    expect(r.errors.epochs).toMatch(/мин|>=|≥/i);
  });

  it("rejects a value above max", () => {
    const r = validateRunParams(params, { epochs: "101" });
    expect(r.ok).toBe(false);
    expect(r.errors.epochs).toMatch(/макс|<=|≤/i);
  });

  it("rejects a non-number for float", () => {
    const r = validateRunParams(params, { epochs: "5", lr: "abc" });
    expect(r.ok).toBe(false);
    expect(r.errors.lr).toBeTruthy();
  });
});

describe("seedDefaults", () => {
  const withDefaults: ParameterView[] = [
    { name: "epochs", type: "int", min: 1, max: 100, required: false, default: 50 },
    { name: "lr", type: "float", min: 0, max: 1, required: false, default: 0.1 },
    { name: "use_gpu", type: "bool", min: null, max: null, required: false, default: true },
    { name: "tag", type: "string", min: null, max: null, required: false, default: "prod" },
    { name: "seed", type: "int", min: null, max: null, required: true },
  ];

  it("maps declared defaults to raw form values by type", () => {
    const raw = seedDefaults(withDefaults);
    // bool остаётся булевым (чекбокс), остальные — строкой для текстового поля.
    expect(raw).toEqual({
      epochs: "50",
      lr: "0.1",
      use_gpu: true,
      tag: "prod",
    });
  });

  it("omits parameters without a default", () => {
    const raw = seedDefaults(withDefaults);
    expect("seed" in raw).toBe(false);
  });

  it("treats a false bool default as a present value", () => {
    const raw = seedDefaults([
      { name: "flag", type: "bool", min: null, max: null, required: false, default: false },
    ]);
    expect(raw).toEqual({ flag: false });
  });
});
