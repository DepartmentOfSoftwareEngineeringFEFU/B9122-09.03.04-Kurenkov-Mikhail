import { useState, type FormEvent } from "react";
import { api } from "../api/config";
import { setToken } from "./token";
import { ApiError } from "../api/client";

interface LoginScreenProps {
  onAuthenticated: () => void;
}

/** Логин / регистрация. Спартанский, но с фирменным янтарным акцентом. */
export function LoginScreen({ onAuthenticated }: LoginScreenProps) {
  const [mode, setMode] = useState<"login" | "register">("login");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent): Promise<void> {
    e.preventDefault();
    setError("");
    setBusy(true);
    try {
      const res =
        mode === "login"
          ? await api.login(username, password)
          : await api.register(username, password);
      setToken(res.token);
      onAuthenticated();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Сбой соединения с сервером");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="mx-auto mt-16 max-w-sm animate-rise-in">
      <div className="mb-10 text-center">
        <div className="font-display text-6xl italic leading-none text-signal">qflow</div>
        <div className="mt-2 font-mono text-[10px] uppercase tracking-[0.4em] text-ink-faint">
          adaptive&nbsp;trading&nbsp;systems
        </div>
      </div>

      <form className="panel space-y-4 p-6" onSubmit={submit}>
        <div>
          <label className="label" htmlFor="login-username">
            Пользователь
          </label>
          <input
            id="login-username"
            className="field"
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            autoComplete="username"
            required
          />
        </div>
        <div>
          <label className="label" htmlFor="login-password">
            Пароль
          </label>
          <input
            id="login-password"
            className="field"
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            autoComplete="current-password"
            required
          />
        </div>

        {error && <div className="font-mono text-xs text-state-failed">{error}</div>}

        <button className="btn btn-signal w-full" disabled={busy} type="submit">
          {busy ? "…" : mode === "login" ? "Войти" : "Зарегистрироваться"}
        </button>

        <button
          type="button"
          className="w-full font-mono text-[11px] uppercase tracking-wider text-ink-faint
            hover:text-signal"
          onClick={() => {
            setMode(mode === "login" ? "register" : "login");
            setError("");
          }}
        >
          {mode === "login" ? "Нет аккаунта? Регистрация" : "Уже есть аккаунт? Вход"}
        </button>
      </form>
    </div>
  );
}
