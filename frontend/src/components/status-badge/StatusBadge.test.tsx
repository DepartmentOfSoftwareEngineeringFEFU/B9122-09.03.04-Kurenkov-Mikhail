import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { StatusBadge } from "./StatusBadge";

describe("<StatusBadge>", () => {
  it("renders the status label", () => {
    render(<StatusBadge status="running" />);
    expect(screen.getByText("running")).toBeInTheDocument();
  });

  it("uses the semantic color for a known status", () => {
    render(<StatusBadge status="failed" />);
    expect(screen.getByText("failed").className).toContain("text-state-failed");
  });

  it("pulses the dot on a live status", () => {
    render(<StatusBadge status="running" />);
    const dot = screen.getByTestId("status-dot");
    expect(dot.className).toContain("animate-pulse-dot");
  });

  it("does not pulse on a terminal status", () => {
    render(<StatusBadge status="succeeded" />);
    const dot = screen.getByTestId("status-dot");
    expect(dot.className).not.toContain("animate-pulse-dot");
  });

  it("falls back gracefully for an unknown status", () => {
    render(<StatusBadge status="weird" />);
    expect(screen.getByText("weird").className).toContain("text-ink-dim");
  });

  it("renders a placeholder for an empty status", () => {
    render(<StatusBadge status="" />);
    expect(screen.getByText("—")).toBeInTheDocument();
  });
});
