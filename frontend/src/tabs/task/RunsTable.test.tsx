import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { RunsTable } from "./RunsTable";
import type { RunView } from "../../api/types";

function run(overrides: Partial<RunView> = {}): RunView {
  return {
    id: 1,
    uuid: "u1",
    task_id: 10,
    task_run_number: 1,
    image_id: 5,
    profile: "release",
    commit: "0123456789abcdef",
    status: "succeeded",
    is_dirty: false,
    is_reproducible: true,
    parameters: {},
    started_at: 1700000000,
    finished_at: 1700000100,
    initiator: null,
    outputs: [],
    ...overrides,
  };
}

describe("<RunsTable>", () => {
  it("shows an empty state when there are no runs", () => {
    render(<RunsTable runs={[]} onSelect={vi.fn()} />);
    expect(screen.getByText(/запусков нет/i)).toBeInTheDocument();
  });

  it("renders rows with status, profile and start time", () => {
    render(<RunsTable runs={[run()]} onSelect={vi.fn()} />);
    expect(screen.getByText("succeeded")).toBeInTheDocument();
    expect(screen.getByText("release")).toBeInTheDocument();
    expect(screen.getByText(new Date(1700000000 * 1000).toLocaleString())).toBeInTheDocument();
  });

  it("calls onSelect with the run id when a row is clicked", async () => {
    const onSelect = vi.fn();
    render(<RunsTable runs={[run({ id: 9 })]} onSelect={onSelect} />);
    await userEvent.click(screen.getByText("release"));
    expect(onSelect).toHaveBeenCalledWith(9);
  });
});
