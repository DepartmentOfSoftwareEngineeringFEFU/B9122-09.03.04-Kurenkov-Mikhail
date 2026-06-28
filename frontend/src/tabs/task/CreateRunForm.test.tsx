// @vitest-environment jsdom
import { describe, it, expect, vi, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { CreateRunForm } from "./CreateRunForm";
import { apiBase } from "../../api/config";
import type { TaskResponse } from "../../api/types";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

function task(): TaskResponse {
  return {
    id: 10,
    project_id: 1,
    name: "train",
    description: null,
    profiles: ["release", "debug"],
    parameters: [
      { name: "epochs", type: "int", min: 1, max: 100, required: true },
      { name: "dry_run", type: "bool", min: null, max: null, required: false },
    ],
    window: null,
  };
}

describe("<CreateRunForm>", () => {
  it("renders parameter fields", () => {
    render(<CreateRunForm task={task()} profile="release" onCreated={vi.fn()} />);

    expect(screen.getByLabelText(/epochs/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/dry_run/i)).toBeInTheDocument();
  });

  it("pre-fills inputs with declared parameter defaults", () => {
    const t = task();
    t.parameters = [
      { name: "epochs", type: "int", min: 1, max: 100, required: false, default: 50 },
      { name: "dry_run", type: "bool", min: null, max: null, required: false, default: true },
    ];
    render(<CreateRunForm task={t} profile="release" onCreated={vi.fn()} />);

    expect(screen.getByLabelText(/epochs/i)).toHaveValue(50);
    expect(screen.getByLabelText(/dry_run/i)).toBeChecked();
  });

  it("re-seeds defaults when the task parameter schema changes (live update)", () => {
    const t1 = task();
    t1.parameters = [
      { name: "epochs", type: "int", min: 1, max: 100, required: false, default: 50 },
    ];
    const { rerender } = render(
      <CreateRunForm task={t1} profile="release" onCreated={vi.fn()} />,
    );
    expect(screen.getByLabelText(/epochs/i)).toHaveValue(50);

    const t2 = task();
    t2.parameters = [
      { name: "epochs", type: "int", min: 1, max: 100, required: false, default: 50 },
      { name: "focus", type: "string", min: null, max: null, required: false, default: "ml/model" },
    ];
    rerender(<CreateRunForm task={t2} profile="release" onCreated={vi.fn()} />);

    expect(screen.getByLabelText(/focus/i)).toHaveValue("ml/model");
  });

  it("shows a field error and does not submit when a required field is empty", async () => {
    render(<CreateRunForm task={task()} profile="release" onCreated={vi.fn()} />);

    await userEvent.click(screen.getByRole("button", { name: /запустить/i }));

    expect(await screen.findByText(/параметр обязателен/i)).toBeInTheDocument();
  });

  it("submits valid parameters and calls onCreated", async () => {
    server.use(
      http.post(`${apiBase}/tasks/10/runs`, async ({ request }) => {
        expect(await request.json()).toEqual({
          profile: "release",
          parameters: { epochs: 5, dry_run: false },
        });
        return HttpResponse.json({
          id: 42,
          task_id: 10,
          image_id: null,
          profile: "release",
          commit: "abc",
          status: "queued",
          is_dirty: false,
          is_reproducible: true,
          parameters: { epochs: 5, dry_run: false },
          started_at: null,
          finished_at: null,
          initiator: null,
          outputs: [],
        });
      }),
    );
    const onCreated = vi.fn();
    render(<CreateRunForm task={task()} profile="release" onCreated={onCreated} />);

    await userEvent.type(screen.getByLabelText(/epochs/i), "5");
    await userEvent.click(screen.getByRole("button", { name: /запустить/i }));

    await vi.waitFor(() => {
      expect(onCreated).toHaveBeenCalledWith(expect.objectContaining({ id: 42, status: "queued" }));
    });
  });
});
