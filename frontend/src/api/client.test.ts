// @vitest-environment node
// msw перехватывает undici-fetch Node; happy-dom-fetch ломает чтение тела.
import { describe, it, expect, beforeAll, afterAll, afterEach, vi } from "vitest";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { ApiClient, ApiError } from "./client";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

const BASE = "http://api.test";

describe("ApiClient", () => {
  it("attaches bearer token to requests", async () => {
    let seen: string | null = "absent";
    server.use(
      http.get(`${BASE}/projects`, ({ request }) => {
        seen = request.headers.get("authorization");
        return HttpResponse.json([]);
      }),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "tok-123" });
    await client.listProjects();
    expect(seen).toBe("Bearer tok-123");
  });

  it("omits authorization header when no token", async () => {
    let seen: string | null = "absent";
    server.use(
      http.post(`${BASE}/auth/login`, ({ request }) => {
        seen = request.headers.get("authorization");
        return HttpResponse.json({ token: "t" });
      }),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => null });
    await client.login("a", "b");
    expect(seen).toBeNull();
  });

  it("calls onUnauthorized and throws on 401", async () => {
    server.use(
      http.get(`${BASE}/projects`, () =>
        HttpResponse.json({ code: "unauthorized", message: "no" }, { status: 401 }),
      ),
    );
    const onUnauthorized = vi.fn();
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "x", onUnauthorized });
    await expect(client.listProjects()).rejects.toBeInstanceOf(ApiError);
    expect(onUnauthorized).toHaveBeenCalledOnce();
  });

  it("parses the error body into ApiError", async () => {
    server.use(
      http.post(`${BASE}/projects`, () =>
        HttpResponse.json(
          { code: "conflict", message: "duplicate name" },
          { status: 409 },
        ),
      ),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "x" });
    const err = await client.createProject("dup").catch((e) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err.status).toBe(409);
    expect(err.code).toBe("conflict");
    expect(err.message).toBe("duplicate name");
  });

  it("returns parsed JSON on success", async () => {
    server.use(
      http.get(`${BASE}/projects`, () =>
        HttpResponse.json([{ id: 1, name: "p" }]),
      ),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "x" });
    const projects = await client.listProjects();
    expect(projects).toEqual([{ id: 1, name: "p" }]);
  });

  it("registers a task without a commit", async () => {
    let body: unknown;
    server.use(
      http.post(`${BASE}/projects/1/tasks`, async ({ request }) => {
        body = await request.json();
        return HttpResponse.json({ id: 9, project_id: 1, name: "t" });
      }),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "x" });
    const task = await client.registerTask(1, 2, "qflow.yaml");
    expect(body).toEqual({ repo_id: 2, config_path: "qflow.yaml" });
    expect(task.id).toBe(9);
  });

  it("lists images of a task", async () => {
    server.use(
      http.get(`${BASE}/tasks/3/images`, () =>
        HttpResponse.json([{ id: 1, task_id: 3 }]),
      ),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "x" });
    const images = await client.listImages(3);
    expect(images).toHaveLength(1);
  });

  it("gets image build logs", async () => {
    server.use(
      http.get(`${BASE}/images/5/logs`, () =>
        HttpResponse.json({ lines: ["a", "b"] }),
      ),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "x" });
    const logs = await client.getImageLogs(5);
    expect(logs.lines).toEqual(["a", "b"]);
  });

  it("restarts a run", async () => {
    server.use(
      http.post(`${BASE}/runs/7/restart`, () =>
        HttpResponse.json({ id: 8, task_id: 3 }, { status: 201 }),
      ),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "x" });
    const run = await client.restartRun(7);
    expect(run.id).toBe(8);
  });

  it("manages aliases", async () => {
    let setBody: unknown;
    server.use(
      http.post(`${BASE}/artifacts/4/aliases`, async ({ request }) => {
        setBody = await request.json();
        return new HttpResponse(null, { status: 204 });
      }),
      http.get(`${BASE}/artifacts/4/aliases/latest`, () =>
        HttpResponse.json({ name: "latest", number: 2 }),
      ),
      http.delete(`${BASE}/artifacts/4/aliases/latest`, () =>
        new HttpResponse(null, { status: 204 }),
      ),
    );
    const client = new ApiClient({ baseUrl: BASE, getToken: () => "x" });
    await client.createAlias(4, "latest", 2);
    expect(setBody).toEqual({ name: "latest", number: 2 });
    const alias = await client.getAlias(4, "latest");
    expect(alias.number).toBe(2);
    await client.deleteAlias(4, "latest");
  });
});
