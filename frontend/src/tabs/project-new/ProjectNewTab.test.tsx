// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { ProjectNewTab } from "./ProjectNewTab";
import { apiBase } from "../../api/config";
import { createTabsStore } from "../../store/tabs";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

describe("<ProjectNewTab>", () => {
  it("creates a project, selects it and closes the new tab", async () => {
    server.use(
      http.post(`${apiBase}/projects`, async ({ request }) => {
        expect(await request.json()).toEqual({ name: "alpha" });
        return HttpResponse.json({ id: 7, name: "alpha" });
      }),
    );
    const useStore = createTabsStore();
    useStore.getState().openTab({ id: "project-new:1", kind: "project-new", title: "Новый проект" });
    const tab = useStore.getState().tabs[0];
    render(<ProjectNewTab tab={tab} useStore={useStore} />);

    await userEvent.type(screen.getByLabelText(/название/i), "alpha");
    await userEvent.click(screen.getByRole("button", { name: /создать/i }));

    // Проект становится выбранным, а вкладка создания закрывается (вкладки проекта нет).
    await waitFor(() => {
      expect(useStore.getState().selectedProjectId).toBe(7);
    });
    expect(useStore.getState().tabs).toEqual([]);
  });

  it("shows an error message when the request fails", async () => {
    server.use(
      http.post(`${apiBase}/projects`, () =>
        HttpResponse.json({ code: "bad", message: "boom" }, { status: 400 }),
      ),
    );
    const useStore = createTabsStore();
    useStore.getState().openTab({ id: "project-new:1", kind: "project-new", title: "Новый проект" });
    const tab = useStore.getState().tabs[0];
    render(<ProjectNewTab tab={tab} useStore={useStore} />);

    await userEvent.type(screen.getByLabelText(/название/i), "alpha");
    await userEvent.click(screen.getByRole("button", { name: /создать/i }));

    expect(await screen.findByText("boom")).toBeInTheDocument();
    expect(useStore.getState().tabs[0].kind).toBe("project-new");
  });
});
