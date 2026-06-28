// @vitest-environment jsdom
import { describe, it, expect, vi, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { BuildImageButton } from "./BuildImageButton";
import { apiBase } from "../../api/config";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

describe("<BuildImageButton>", () => {
  it("ensures an image for the task profile and shows its status", async () => {
    server.use(
      http.post(`${apiBase}/tasks/10/images`, async ({ request }) => {
        expect(await request.json()).toEqual({ profile: "release" });
        return HttpResponse.json({
          id: 3,
          uuid: "img-u3",
          task_id: 10,
          task_image_number: 3,
          profile: "release",
          context_hash: "h",
          image_ref: null,
          commit: "abc",
          status: "building",
          aliases: [],
          started_at: 1,
          finished_at: null,
        });
      }),
    );
    const onBuilt = vi.fn();
    render(<BuildImageButton taskId={10} profile="release" onBuilt={onBuilt} />);

    await userEvent.click(screen.getByRole("button", { name: /собрать образ/i }));

    expect(await screen.findByText("building")).toBeInTheDocument();
    expect(screen.getByText("#3")).toBeInTheDocument();
    expect(onBuilt).toHaveBeenCalledWith(expect.objectContaining({ id: 3, status: "building" }));
  });

  it("shows an error message when the build fails", async () => {
    server.use(
      http.post(`${apiBase}/tasks/10/images`, () =>
        HttpResponse.json({ code: "bad", message: "boom" }, { status: 400 }),
      ),
    );
    render(<BuildImageButton taskId={10} profile="release" />);

    await userEvent.click(screen.getByRole("button", { name: /собрать образ/i }));

    expect(await screen.findByText("boom")).toBeInTheDocument();
  });

  it("disables the button when no profile is selected", () => {
    render(<BuildImageButton taskId={10} profile="" />);
    expect(screen.getByRole("button", { name: /собрать образ/i })).toBeDisabled();
  });
});
