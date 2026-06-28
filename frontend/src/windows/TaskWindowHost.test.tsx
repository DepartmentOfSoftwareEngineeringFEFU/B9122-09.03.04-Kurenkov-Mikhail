import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { TaskWindowHost } from "./TaskWindowHost";
import { apiBase } from "../api/config";
import { setToken } from "../auth/token";

describe("<TaskWindowHost>", () => {
  it("resolves an artifact-files path against apiBase and appends the session token", async () => {
    setToken("tok-123");
    let calledWith = "";
    const importer = async (u: string) => {
      calledWith = u;
      if (!customElements.get("art-window")) {
        customElements.define("art-window", class extends HTMLElement {});
      }
    };
    render(
      <TaskWindowHost
        url="/artifacts/5/versions/1/files/index.js"
        element="art-window"
        taskId={1}
        projectId={1}
        runId={1}
        importer={importer}
      />,
    );

    await screen.findByText("активно");
    expect(calledWith).toBe(
      `${apiBase}/artifacts/5/versions/1/files/index.js?token=tok-123`,
    );
  });

  it("imports the module, mounts the element and passes context", async () => {
    const seen: { context?: unknown } = {};
    const importer = async () => {
      if (!customElements.get("ok-window")) {
        customElements.define(
          "ok-window",
          class extends HTMLElement {
            set context(v: unknown) {
              seen.context = v;
            }
          },
        );
      }
    };
    render(
      <TaskWindowHost
        url="./window/dist/index.js"
        element="ok-window"
        taskId={42}
        projectId={7}
        runId={99}
        importer={importer}
      />,
    );

    expect(await screen.findByText("активно")).toBeInTheDocument();
    expect(document.querySelector("ok-window")).not.toBeNull();
    expect(seen.context).toMatchObject({ taskId: 42, projectId: 7, runId: 99 });
  });

  it("isolates an import failure without throwing", async () => {
    const importer = async () => {
      throw new Error("boom");
    };
    render(
      <TaskWindowHost url="./window/dist/index.js" element="bad-window" taskId={1} projectId={1} runId={1} importer={importer} />,
    );

    expect(await screen.findByText(/окно не загружено/i)).toBeInTheDocument();
    expect(screen.getByText(/boom/)).toBeInTheDocument();
  });

  it("reports when the module does not register the element", async () => {
    const importer = async () => {
      /* модуль ничего не регистрирует */
    };
    render(
      <TaskWindowHost url="./window/dist/index.js" element="ghost-window" taskId={1} projectId={1} runId={1} importer={importer} />,
    );

    expect(await screen.findByText(/не зарегистрирован/i)).toBeInTheDocument();
  });

  it("isolates a throw during the window's connectedCallback", async () => {
    const importer = async () => {
      if (!customElements.get("crash-window")) {
        customElements.define(
          "crash-window",
          class extends HTMLElement {
            connectedCallback() {
              throw new Error("mount-crash");
            }
          },
        );
      }
    };
    render(
      <TaskWindowHost url="./window/dist/index.js" element="crash-window" taskId={1} projectId={1} runId={1} importer={importer} />,
    );

    expect(await screen.findByText(/окно не загружено/i)).toBeInTheDocument();
  });
});
