// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { Sidebar } from "./Sidebar";
import { apiBase } from "../../api/config";
import { createTabsStore } from "../../store/tabs";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

describe("<Sidebar>", () => {
  it("toggles a section open and closed", async () => {
    server.use(http.get(`${apiBase}/projects`, () => HttpResponse.json([])));
    const useStore = createTabsStore();
    render(<Sidebar useStore={useStore} />);

    const projectsBtn = screen.getByRole("button", { name: "Проекты" });
    expect(screen.getByRole("button", { name: "Задачи" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Артефакты" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Репозитории" })).toBeInTheDocument();

    await userEvent.click(projectsBtn);
    expect(useStore.getState().sidebarSection).toBe("projects");
    expect(await screen.findByText(/нет проектов/i)).toBeInTheDocument();

    await userEvent.click(projectsBtn);
    expect(useStore.getState().sidebarSection).toBeNull();
    expect(screen.queryByText(/нет проектов/i)).not.toBeInTheDocument();
  });

  it("shows the section title at the top of the open section", async () => {
    server.use(http.get(`${apiBase}/projects`, () => HttpResponse.json([])));
    const useStore = createTabsStore();
    render(<Sidebar useStore={useStore} />);

    // Закрыто — заголовка секции нет.
    expect(screen.queryByRole("heading", { name: "Проекты" })).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Проекты" }));
    expect(screen.getByRole("heading", { name: "Проекты" })).toBeInTheDocument();
  });
});
