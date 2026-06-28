/** Внутренний HTTP-помощник SDK: авторизованный fetch к API платформы. */

export async function apiRequest<T>(
  baseUrl: string,
  token: string | null,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const headers: Record<string, string> = {};
  if (token) headers["Authorization"] = `Bearer ${token}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";

  const resp = await fetch(`${baseUrl}${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });

  if (!resp.ok) {
    throw new Error(`${method} ${path} → HTTP ${resp.status}`);
  }

  const text = await resp.text();
  return text ? (JSON.parse(text) as T) : (undefined as T);
}

export function busUrl(apiBase: string, token: string | null, projectId: number): string {
  const wsBase = apiBase.startsWith("https://")
    ? "wss://" + apiBase.slice("https://".length)
    : apiBase.startsWith("http://")
      ? "ws://" + apiBase.slice("http://".length)
      : apiBase;
  const q = token ? `?token=${token}&project=${projectId}` : `?project=${projectId}`;
  return `${wsBase}/bus${q}`;
}

export function eventsUrl(apiBase: string, token: string | null): string {
  const wsBase = apiBase.startsWith("https://")
    ? "wss://" + apiBase.slice("https://".length)
    : apiBase.startsWith("http://")
      ? "ws://" + apiBase.slice("http://".length)
      : apiBase;
  const q = token ? `?token=${token}` : "";
  return `${wsBase}/events${q}`;
}
