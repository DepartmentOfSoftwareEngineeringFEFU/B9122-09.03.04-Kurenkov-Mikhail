// @vitest-environment jsdom
import { describe, it, expect, beforeAll, afterAll, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { App } from "./App";
import { apiBase, UNAUTHORIZED_EVENT } from "./api/config";
import { setToken } from "./auth/token";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

describe("<App>", () => {
  it("shows the login screen when unauthenticated", () => {
    render(<App />);
    expect(screen.getByRole("button", { name: /войти/i })).toBeInTheDocument();
  });

  it("shows the shell placeholder when authenticated", () => {
    setToken("tok");
    render(<App />);
    expect(screen.queryByRole("button", { name: /войти/i })).not.toBeInTheDocument();
  });

  it("switches to the shell after a successful login", async () => {
    server.use(
      http.post(`${apiBase}/auth/login`, () => HttpResponse.json({ token: "tok-1" })),
    );
    render(<App />);

    await userEvent.type(screen.getByLabelText(/пользователь/i), "alice");
    await userEvent.type(screen.getByLabelText(/пароль/i), "secret");
    await userEvent.click(screen.getByRole("button", { name: /войти/i }));

    expect(await screen.findByText(/qflow/i)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^войти$/i })).not.toBeInTheDocument();
  });

  it("returns to the login screen on an unauthorized event", async () => {
    setToken("tok");
    render(<App />);
    expect(screen.queryByRole("button", { name: /войти/i })).not.toBeInTheDocument();

    act(() => window.dispatchEvent(new Event(UNAUTHORIZED_EVENT)));
    expect(await screen.findByRole("button", { name: /войти/i })).toBeInTheDocument();
  });
});
