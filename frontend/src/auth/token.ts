// Хранение пользовательского токена сессии в localStorage.
// Источник истины для гарда роутов и заголовка Authorization API-клиента.
const KEY = "qflow.token";

export function getToken(): string | null {
  return localStorage.getItem(KEY);
}

export function setToken(token: string): void {
  localStorage.setItem(KEY, token);
}

export function clearToken(): void {
  localStorage.removeItem(KEY);
}

export function isAuthenticated(): boolean {
  return getToken() !== null;
}
