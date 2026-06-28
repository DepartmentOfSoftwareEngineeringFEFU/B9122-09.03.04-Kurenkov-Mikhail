// @vitest-environment jsdom
import { describe, it, expect } from "vitest";
import { render } from "@testing-library/react";
import { useAutoScroll } from "./useAutoScroll";

function TestBox({ dep }: { dep: number }) {
  const ref = useAutoScroll<HTMLPreElement, number>(dep);
  return <pre ref={ref} data-testid="box" />;
}

function mockMetrics(el: HTMLElement, scrollHeight: number, clientHeight: number) {
  Object.defineProperty(el, "scrollHeight", { value: scrollHeight, configurable: true });
  Object.defineProperty(el, "clientHeight", { value: clientHeight, configurable: true });
}

describe("useAutoScroll", () => {
  it("scrolls the container to the bottom when already near it", () => {
    const { getByTestId, rerender } = render(<TestBox dep={1} />);
    const el = getByTestId("box");
    mockMetrics(el, 100, 20);
    el.scrollTop = 80; // near bottom (100 - 80 - 20 = 0)

    mockMetrics(el, 200, 20);
    rerender(<TestBox dep={2} />);

    expect(el.scrollTop).toBe(200);
  });

  it("leaves the scroll position alone when the user scrolled up", () => {
    const { getByTestId, rerender } = render(<TestBox dep={1} />);
    const el = getByTestId("box");
    mockMetrics(el, 100, 20);
    el.scrollTop = 0; // far from bottom (100 - 0 - 20 = 80)
    el.dispatchEvent(new Event("scroll"));

    mockMetrics(el, 200, 20);
    rerender(<TestBox dep={2} />);

    expect(el.scrollTop).toBe(0);
  });
});
