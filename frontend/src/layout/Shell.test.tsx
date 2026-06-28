// @vitest-environment jsdom
import { describe, it, expect, vi, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { Shell } from "./Shell";
import { createTabsStore } from "../store/tabs";
import { apiBase } from "../api/config";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

describe("<Shell>", () => {
  it("renders the top bar, sidebar, tabbar and panel", () => {
    const useStore = createTabsStore();
    const onLogout = vi.fn();
    render(<Shell useStore={useStore} onLogout={onLogout} />);

    expect(screen.getByText(/qflow/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Проекты" })).toBeInTheDocument();
    expect(screen.getByRole("tablist")).toBeInTheDocument();
    expect(screen.getByText(/нет открытых вкладок/i)).toBeInTheDocument();
  });

  it("calls onLogout when clicking Выйти", async () => {
    const useStore = createTabsStore();
    const onLogout = vi.fn();
    render(<Shell useStore={useStore} onLogout={onLogout} />);

    await userEvent.click(screen.getByRole("button", { name: /выйти/i }));
    expect(onLogout).toHaveBeenCalledOnce();
  });

  it("toggles the theme via the header button", async () => {
    const useStore = createTabsStore();
    render(<Shell useStore={useStore} onLogout={vi.fn()} />);

    // По умолчанию тёмная тема — кнопка предлагает переключиться на светлую.
    await userEvent.click(screen.getByRole("button", { name: /светлая тема/i }));
    expect(useStore.getState().theme).toBe("light");

    await userEvent.click(screen.getByRole("button", { name: /тёмная тема/i }));
    expect(useStore.getState().theme).toBe("dark");
  });

  it("shows the selected project name in the header", async () => {
    server.use(
      http.get(`${apiBase}/projects/7`, () => HttpResponse.json({ id: 7, name: "trading-bot" })),
    );
    const useStore = createTabsStore();
    useStore.getState().setSelectedProject(7);
    render(<Shell useStore={useStore} onLogout={vi.fn()} />);

    expect(await screen.findByText(/trading-bot/)).toBeInTheDocument();
  });

  it("clears the project name once no project is selected", () => {
    const useStore = createTabsStore();
    render(<Shell useStore={useStore} onLogout={vi.fn()} />);

    expect(screen.queryByText(/trading-bot/)).not.toBeInTheDocument();
  });
});
