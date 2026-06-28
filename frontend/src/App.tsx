import { useEffect, useMemo, useState } from "react";
import { LoginScreen } from "./auth/LoginScreen";
import { Shell } from "./layout/Shell";
import { isAuthenticated, clearToken, getToken } from "./auth/token";
import { api, apiBase, UNAUTHORIZED_EVENT } from "./api/config";
import { EventsClient, buildEventsUrl } from "./realtime/eventsClient";
import { EventsProvider } from "./realtime/context";
import { useTabsStore } from "./store/tabs";

/** Гейт по токену сессии: без него — экран входа, иначе — приложение. */
export function App() {
  const [authed, setAuthed] = useState(isAuthenticated());
  const theme = useTabsStore((s) => s.theme);

  // Синхронизируем класс `light` на <html> с темой из стора (работает и на
  // экране входа). Тёмная тема — отсутствие класса (значения `:root`).
  useEffect(() => {
    document.documentElement.classList.toggle("light", theme === "light");
  }, [theme]);

  useEffect(() => {
    const onUnauthorized = (): void => setAuthed(false);
    window.addEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
  }, []);

  // eslint-disable-next-line react-hooks/exhaustive-deps -- новый клиент на каждый вход (свежий токен)
  const eventsClient = useMemo(
    () => new EventsClient({ url: buildEventsUrl(apiBase, getToken()) }),
    [authed],
  );

  if (!authed) {
    return <LoginScreen onAuthenticated={() => setAuthed(true)} />;
  }

  async function logout(): Promise<void> {
    try {
      await api.logout();
    } catch {
      /* токен мог истечь — выходим в любом случае */
    }
    clearToken();
    setAuthed(false);
  }

  return (
    <EventsProvider client={eventsClient}>
      <Shell onLogout={logout} />
    </EventsProvider>
  );
}
