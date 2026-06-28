// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, fireEvent, act } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { VersionPanel } from "./VersionPanel";
import { apiBase } from "../../api/config";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

describe("<VersionPanel>", () => {
  it("renders manifest entries with download links", async () => {
    server.use(
      http.get(`${apiBase}/artifacts/7/aliases`, () => HttpResponse.json([])),
      http.get(`${apiBase}/artifacts/7/versions/2`, () =>
        HttpResponse.json({
          number: 2,
          entries: [{ path: "model.pt", hash: "abcdef0123456789", size: 4096 }],
          metadata: {},
        }),
      ),
    );
    render(<VersionPanel artifactId={7} versionNumber={2} />);

    expect(await screen.findByText("model.pt")).toBeInTheDocument();
    expect(screen.getByText("abcdef0123")).toBeInTheDocument();
    expect(screen.getByText(/4096/)).toBeInTheDocument();
    const link = screen.getByRole("link", { name: /model.pt/ });
    expect(link).toHaveAttribute(
      "href",
      `${apiBase}/artifacts/7/versions/2/files/model.pt`,
    );
  });

  it("renders version metadata when present", async () => {
    server.use(
      http.get(`${apiBase}/artifacts/7/aliases`, () => HttpResponse.json([])),
      http.get(`${apiBase}/artifacts/7/versions/2`, () =>
        HttpResponse.json({
          number: 2,
          entries: [],
          metadata: { task: "depgraph", n_nodes: "12" },
        }),
      ),
    );
    render(<VersionPanel artifactId={7} versionNumber={2} />);

    expect(await screen.findByText("task")).toBeInTheDocument();
    expect(screen.getByText("depgraph")).toBeInTheDocument();
    expect(screen.getByText("n_nodes")).toBeInTheDocument();
    expect(screen.getByText("12")).toBeInTheDocument();
  });

  it("shows an empty state for an empty manifest", async () => {
    server.use(
      http.get(`${apiBase}/artifacts/7/aliases`, () => HttpResponse.json([])),
      http.get(`${apiBase}/artifacts/7/versions/1`, () =>
        HttpResponse.json({ number: 1, entries: [], metadata: {} }),
      ),
    );
    render(<VersionPanel artifactId={7} versionNumber={1} />);

    expect(await screen.findByText(/манифест пуст/)).toBeInTheDocument();
  });

  it("adds and removes a version alias", async () => {
    let aliases: { name: string; number: number; is_system: boolean }[] = [
      { name: "prod", number: 2, is_system: false },
    ];
    let posted: { name: string; number: number } | null = null;
    let deleted = "";
    server.use(
      http.get(`${apiBase}/artifacts/7/aliases`, () =>
        HttpResponse.json(aliases),
      ),
      http.get(`${apiBase}/artifacts/7/versions/2`, () =>
        HttpResponse.json({ number: 2, entries: [], metadata: {} }),
      ),
      http.post(`${apiBase}/artifacts/7/aliases`, async ({ request }) => {
        posted = (await request.json()) as { name: string; number: number };
        aliases = [
          ...aliases,
          { name: posted.name, number: posted.number, is_system: false },
        ];
        return new HttpResponse(null, { status: 204 });
      }),
      http.delete(`${apiBase}/artifacts/7/aliases/:name`, ({ params }) => {
        deleted = params.name as string;
        aliases = aliases.filter((a) => a.name !== deleted);
        return new HttpResponse(null, { status: 204 });
      }),
    );
    render(<VersionPanel artifactId={7} versionNumber={2} />);

    await screen.findByText("prod");
    fireEvent.change(screen.getByLabelText("новый алиас"), {
      target: { value: "stable" },
    });
    fireEvent.click(screen.getByText("+ алиас"));
    expect(await screen.findByText("stable")).toBeInTheDocument();
    expect(posted).toEqual({ name: "stable", number: 2 });

    fireEvent.click(screen.getByLabelText("удалить алиас prod"));
    await act(async () => {});
    expect(deleted).toBe("prod");
  });
});
