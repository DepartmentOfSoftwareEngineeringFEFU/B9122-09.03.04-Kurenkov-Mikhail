import { describe, it, expect } from "vitest";
import { getToken, setToken, clearToken, isAuthenticated } from "./token";

describe("token store", () => {
  it("starts empty and unauthenticated", () => {
    expect(getToken()).toBeNull();
    expect(isAuthenticated()).toBe(false);
  });

  it("persists and reads a token", () => {
    setToken("abc");
    expect(getToken()).toBe("abc");
    expect(isAuthenticated()).toBe(true);
  });

  it("clears the token", () => {
    setToken("abc");
    clearToken();
    expect(getToken()).toBeNull();
    expect(isAuthenticated()).toBe(false);
  });
});
