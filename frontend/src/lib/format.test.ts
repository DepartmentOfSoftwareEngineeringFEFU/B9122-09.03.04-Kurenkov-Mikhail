import { describe, it, expect } from "vitest";
import { formatTs, shortHash } from "./format";

describe("formatTs", () => {
  it("renders em dash for empty", () => {
    expect(formatTs(null)).toBe("—");
    expect(formatTs(0)).toBe("—");
  });
  it("formats an epoch into a non-empty string", () => {
    expect(formatTs(1_700_000_000).length).toBeGreaterThan(0);
    expect(formatTs(1_700_000_000)).not.toBe("—");
  });
});

describe("shortHash", () => {
  it("truncates long hashes to 10 chars", () => {
    expect(shortHash("abcdef1234567890")).toBe("abcdef1234");
  });
  it("passes through short values and empties", () => {
    expect(shortHash("abc")).toBe("abc");
    expect(shortHash(null)).toBe("—");
  });
});
