import { describe, it, expect } from "vitest";
import { apiBase, api } from "./config";

describe("api config", () => {
  it("defaults apiBase to local qflow serve", () => {
    expect(apiBase).toBe("http://127.0.0.1:8080");
  });

  it("builds an ApiClient against apiBase", () => {
    expect(api.baseUrl).toBe(apiBase);
  });
});
