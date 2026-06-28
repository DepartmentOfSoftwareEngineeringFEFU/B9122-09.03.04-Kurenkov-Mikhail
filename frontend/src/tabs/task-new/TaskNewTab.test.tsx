// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { TaskNewTab } from "./TaskNewTab";
import { apiBase } from "../../api/config";
import { createTabsStore } from "../../store/tabs";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

function repo(id: number, name: string, status: string) {
  return { id, name, root_path: `/repos/${name}`, current_commit: "abc123", status };
}

describe("<TaskNewTab>", () => {
  it("registers a task for the selected repo and promotes the tab", async () => {
    server.use(
      http.get(`${apiBase}/repos`, () =>
        HttpResponse.json([repo(1, "demo", "connected"), repo(2, "other", "disconnected")]),
      ),
      http.post(`${apiBase}/projects/3/tasks`, async ({ request }) => {
        expect(await request.json()).toEqual({ repo_id: 1, config_path: "qflow.yaml" });
        return HttpResponse.json({
          id: 42,
          project_id: 3,
          name: "train",
          description: null,
          profiles: [],
          parameters: [],
          window: null,
        });
      }),
    );
    const useStore = createTabsStore();
    useStore.getState().openTab({ id: "task-new:3:1", kind: "task-new", title: "Новая задача", entityId: 3 });
    const tab = useStore.getState().tabs[0];
    render(<TaskNewTab tab={tab} useStore={useStore} />);

    const select = await screen.findByLabelText(/репозиторий/i);
    expect(screen.queryByText("other")).not.toBeInTheDocument();
    expect((select as HTMLSelectElement).value).toBe("1");

    expect(screen.getByLabelText(/путь к конфигу/i)).toHaveValue("qflow.yaml");

    await userEvent.click(screen.getByRole("button", { name: /создать/i }));

    await waitFor(() => {
      expect(useStore.getState().tabs[0]).toMatchObject({
        id: "task:42",
        kind: "task",
        title: "train",
        entityId: 42,
      });
    });
    expect(useStore.getState().activeTabId).toBe("task:42");
  });

  it("shows an empty state and disables submit when no repo is connected", async () => {
    server.use(http.get(`${apiBase}/repos`, () => HttpResponse.json([repo(2, "other", "disconnected")])));
    const useStore = createTabsStore();
    useStore.getState().openTab({ id: "task-new:3:1", kind: "task-new", title: "Новая задача", entityId: 3 });
    const tab = useStore.getState().tabs[0];
    render(<TaskNewTab tab={tab} useStore={useStore} />);

    expect(await screen.findByText(/нет подключённых репозиториев/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /создать/i })).toBeDisabled();
  });

  it("shows an error message when registration fails", async () => {
    server.use(
      http.get(`${apiBase}/repos`, () => HttpResponse.json([repo(1, "demo", "connected")])),
      http.post(`${apiBase}/projects/3/tasks`, () =>
        HttpResponse.json({ code: "bad", message: "boom" }, { status: 400 }),
      ),
    );
    const useStore = createTabsStore();
    useStore.getState().openTab({ id: "task-new:3:1", kind: "task-new", title: "Новая задача", entityId: 3 });
    const tab = useStore.getState().tabs[0];
    render(<TaskNewTab tab={tab} useStore={useStore} />);

    await screen.findByLabelText(/репозиторий/i);
    await userEvent.click(screen.getByRole("button", { name: /создать/i }));

    expect(await screen.findByText("boom")).toBeInTheDocument();
    expect(useStore.getState().tabs[0].kind).toBe("task-new");
  });
});
