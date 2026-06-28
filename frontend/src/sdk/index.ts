// Браузерный SDK окна задачи (`@qflow/sdk`, раздаётся через import map).
// Авторы окон импортируют его и работают с данными системы в объёме прав
// пользовательской сессии: чтение запусков/версий/журналов + управление.
import tailwindCss from "../styles.css?inline";
import { ApiClient } from "../api/client";
import {
  EventsClient,
  buildEventsUrl,
  type EventHandler,
  type EventsClientOptions,
} from "../realtime/eventsClient";
import {
  BusClient,
  buildBusUrl,
  type BusHandler,
  type BusClientOptions,
} from "../realtime/busClient";
import type {
  ArtifactResponse,
  CreateRunRequest,
  RunLogsResponse,
  RunView,
  VersionResponse,
} from "../api/types";

// Singleton — один объект на всю страницу, окна делят его через adoptedStyleSheets.
let _sheet: CSSStyleSheet | null = null;

/// Возвращает CSSStyleSheet с полным скомпилированным Tailwind-токенами хоста.
/// Использование в окнах: `this.shadowRoot.adoptedStyleSheets = [getStylesheet()]`
export function getStylesheet(): CSSStyleSheet {
  if (!_sheet) {
    _sheet = new CSSStyleSheet();
    _sheet.replaceSync(tailwindCss);
  }
  return _sheet;
}

/// Контекст, который host передаёт окну свойством custom-элемента.
export interface WindowContext {
  apiBase: string;
  token: string | null;
  taskId: number;
  projectId: number;
  runId: number;
}

export interface QflowSdk {
  readonly context: WindowContext;
  listRuns(taskId?: number): Promise<RunView[]>;
  getRun(id: number): Promise<RunView>;
  getRunLogs(id: number): Promise<RunLogsResponse>;
  createRun(taskId: number, body: CreateRunRequest): Promise<RunView>;
  stopRun(id: number): Promise<void>;
  pauseRun(id: number): Promise<void>;
  resumeRun(id: number): Promise<void>;
  listArtifacts(projectId?: number): Promise<ArtifactResponse[]>;
  listVersions(artifactId: number): Promise<VersionResponse[]>;
  getVersion(artifactId: number, n: number): Promise<VersionResponse>;
  /// Список относительных путей файлов в каталоге вывода запуска (QFLOW_RUN_DIR).
  listRunFiles(runId?: number): Promise<string[]>;
  /// Загружает файл из каталога вывода запуска; возвращает Response.
  runFile(path: string, runId?: number): Promise<Response>;
  /// Авторизованный `fetch` к `apiBase + path` (подставляет Bearer-токен).
  /// Для выдачи файлов версий артефактов и каталога вывода запуска.
  authFetch(path: string): Promise<Response>;
  readonly events: {
    /// Подписывает `handler` на `topic` через `/events`. Возвращает функцию отписки.
    subscribe(topic: string, handler: EventHandler): () => void;
  };
  readonly bus: {
    /// Подписывает `handler` на топик межзадачной шины `/bus`. Возвращает функцию отписки.
    subscribe(topic: string, handler: BusHandler): () => void;
    /// Публикует `payload` в топик межзадачной шины `/bus`.
    publish(topic: string, payload: unknown): void;
  };
}

/// Строит SDK поверх общего API-клиента (тот же контракт, что и host).
/// `eventsOptions`/`busOptions` — точки инъекции для тестов (свой
/// `createSocket`/планировщик).
export function createSdk(
  context: WindowContext,
  eventsOptions?: Partial<EventsClientOptions>,
  busOptions?: Partial<BusClientOptions>,
): QflowSdk {
  const client = new ApiClient({
    baseUrl: context.apiBase,
    getToken: () => context.token,
  });
  const eventsClient = new EventsClient({
    url: buildEventsUrl(context.apiBase, context.token),
    ...eventsOptions,
  });
  const busClient = new BusClient({
    url: buildBusUrl(context.apiBase, context.token, context.projectId),
    ...busOptions,
  });
  return {
    context,
    listRuns: (taskId = context.taskId) => client.listRuns(taskId),
    getRun: (id) => client.getRun(id),
    getRunLogs: (id) => client.getRunLogs(id),
    createRun: (taskId, body) => client.createRun(taskId, body),
    stopRun: (id) => client.stopRun(id),
    pauseRun: (id) => client.pauseRun(id),
    resumeRun: (id) => client.resumeRun(id),
    listArtifacts: (projectId = context.projectId) => client.listArtifacts(projectId),
    listVersions: (artifactId) => client.listVersions(artifactId),
    getVersion: (artifactId, n) => client.getVersion(artifactId, n),
    listRunFiles: (runId = context.runId) =>
      fetch(`${context.apiBase}/runs/${runId}/files`, {
        headers: context.token ? { Authorization: `Bearer ${context.token}` } : {},
      }).then((r) => r.json() as Promise<string[]>),
    runFile: (path, runId = context.runId) =>
      fetch(`${context.apiBase}/runs/${runId}/file/${path}`, {
        headers: context.token ? { Authorization: `Bearer ${context.token}` } : {},
      }),
    authFetch: (path) =>
      fetch(`${context.apiBase}${path}`, {
        headers: context.token ? { Authorization: `Bearer ${context.token}` } : {},
      }),
    events: {
      subscribe: (topic, handler) => eventsClient.subscribe(topic, handler),
    },
    bus: {
      subscribe: (topic, handler) => busClient.subscribe(topic, handler),
      publish: (topic, payload) => busClient.publish(topic, payload),
    },
  };
}
