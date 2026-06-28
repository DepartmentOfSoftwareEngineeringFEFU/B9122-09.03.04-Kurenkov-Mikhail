import { describe, it, expect } from "vitest";
import { getStylesheet } from "./index";

describe("getStylesheet", () => {
  it("returns a CSSStyleSheet", () => {
    expect(getStylesheet()).toBeInstanceOf(CSSStyleSheet);
  });

  it("is a singleton", () => {
    expect(getStylesheet()).toBe(getStylesheet());
  });
});
