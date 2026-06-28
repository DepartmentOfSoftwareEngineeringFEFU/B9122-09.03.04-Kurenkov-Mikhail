// Композиция хоста: единый API-клиент. Базовый адрес control plane берётся из
// VITE_API_BASE (по умолчанию локальный `qflow serve` на :8080), токен — из
// хранилища сессии; 401 сбрасывает токен и уведомляет приложение.
import { ApiClient } from "./client";
import { getToken, clearToken } from "../auth/token";

const env = import.meta.env as { VITE_API_BASE?: string };
export const apiBase: string = env.VITE_API_BASE ?? "http://127.0.0.1:8080";

export const UNAUTHORIZED_EVENT = "qflow:unauthorized";

export const api = new ApiClient({
  baseUrl: apiBase,
  getToken,
  onUnauthorized: () => {
    clearToken();
    window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
  },
});
