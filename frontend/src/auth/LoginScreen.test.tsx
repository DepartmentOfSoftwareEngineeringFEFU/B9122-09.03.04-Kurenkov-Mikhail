// @vitest-environment jsdom
// jsdom (в отличие от happy-dom) не подменяет глобальный fetch/Response, что
// нужно msw для перехвата запросов компонентов.
import { describe, it, expect, beforeAll, afterAll, afterEach, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { LoginScreen } from "./LoginScreen";
import { apiBase } from "../api/config";
import { getToken } from "./token";

const server = setupServer();
beforeAll(() => server.listen({ onUnhandledRequest: "error" }));
afterEach(() => server.resetHandlers());
afterAll(() => server.close());

describe("<LoginScreen>", () => {
  it("logs in and notifies on success", async () => {
    server.use(
      http.post(`${apiBase}/auth/login`, () => HttpResponse.json({ token: "tok-1" })),
    );
    const onAuthenticated = vi.fn();
    render(<LoginScreen onAuthenticated={onAuthenticated} />);

    await userEvent.type(screen.getByLabelText(/пользователь/i), "alice");
    await userEvent.type(screen.getByLabelText(/пароль/i), "secret");
    await userEvent.click(screen.getByRole("button", { name: /войти/i }));

    await waitFor(() => expect(onAuthenticated).toHaveBeenCalledOnce());
    expect(getToken()).toBe("tok-1");
  });

  it("shows the server error message on failure", async () => {
    server.use(
      http.post(`${apiBase}/auth/login`, () =>
        HttpResponse.json({ code: "unauthorized", message: "bad credentials" }, { status: 401 }),
      ),
    );
    render(<LoginScreen onAuthenticated={vi.fn()} />);

    await userEvent.type(screen.getByLabelText(/пользователь/i), "alice");
    await userEvent.type(screen.getByLabelText(/пароль/i), "wrong");
    await userEvent.click(screen.getByRole("button", { name: /войти/i }));

    expect(await screen.findByText("bad credentials")).toBeInTheDocument();
  });

  it("switches to register mode and registers", async () => {
    server.use(
      http.post(`${apiBase}/auth/register`, () => HttpResponse.json({ token: "tok-2" })),
    );
    const onAuthenticated = vi.fn();
    render(<LoginScreen onAuthenticated={onAuthenticated} />);

    await userEvent.click(screen.getByRole("button", { name: /регистрация/i }));
    await userEvent.type(screen.getByLabelText(/пользователь/i), "bob");
    await userEvent.type(screen.getByLabelText(/пароль/i), "secret");
    await userEvent.click(screen.getByRole("button", { name: /зарегистрироваться/i }));

    await waitFor(() => expect(onAuthenticated).toHaveBeenCalledOnce());
    expect(getToken()).toBe("tok-2");
  });
});
