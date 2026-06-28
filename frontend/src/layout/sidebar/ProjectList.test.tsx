// @vitest-environment jsdom
import { describe, it, expect, vi, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { ProjectList } from "./ProjectList";
import { apiBase } from "../../api/config";
import { createTabsStore } from "../../store/tabs";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

describe("<ProjectList>", () => {
  it("selects a project on click without opening a tab, and highlights it", async () => {
    server.use(
      http.get(`${apiBase}/projects`, () =>
        HttpResponse.json([
          { id: 1, name: "alpha" },
          { id: 2, name: "beta" },
        ]),
      ),
    );
    const useStore = createTabsStore();
    render(<ProjectList useStore={useStore} />);

    const alpha = await screen.findByRole("button", { name: "alpha" });
    expect(screen.getByRole("button", { name: "beta" })).toBeInTheDocument();

    await userEvent.click(alpha);

    // Выбор — это фильтр контекста: вкладка не открывается.
    expect(useStore.getState().selectedProjectId).toBe(1);
    expect(useStore.getState().tabs).toEqual([]);
    // Выбранный проект подсвечен (aria-current).
    expect(alpha).toHaveAttribute("aria-current", "true");
  });

  it("deletes a project after confirmation, closes its tab and clears selection", async () => {
    let remaining = [{ id: 1, name: "alpha" }];
    let deleted = "";
    server.use(
      http.get(`${apiBase}/projects`, () => HttpResponse.json(remaining)),
      http.delete(`${apiBase}/projects/:id`, ({ params }) => {
        deleted = params.id as string;
        remaining = remaining.filter((p) => String(p.id) !== deleted);
        return new HttpResponse(null, { status: 204 });
      }),
    );
    vi.stubGlobal("confirm", () => true);
    const useStore = createTabsStore();
    render(<ProjectList useStore={useStore} />);

    const alpha = await screen.findByRole("button", { name: "alpha" });
    await userEvent.click(alpha);
    expect(useStore.getState().selectedProjectId).toBe(1);

    await userEvent.click(screen.getByRole("button", { name: /удалить проект alpha/i }));

    expect(deleted).toBe("1");
    await waitFor(() => {
      expect(screen.queryByRole("button", { name: "alpha" })).not.toBeInTheDocument();
    });
    expect(useStore.getState().selectedProjectId).toBeNull();
    vi.unstubAllGlobals();
  });

  it("opens a project-new tab via the + button", async () => {
    server.use(http.get(`${apiBase}/projects`, () => HttpResponse.json([])));
    const useStore = createTabsStore();
    render(<ProjectList useStore={useStore} />);

    await waitFor(() => expect(screen.getByText(/нет проектов/i)).toBeInTheDocument());

    await userEvent.click(screen.getByRole("button", { name: /проект/i }));

    expect(useStore.getState().tabs.some((t) => t.kind === "project-new")).toBe(true);
  });
});
