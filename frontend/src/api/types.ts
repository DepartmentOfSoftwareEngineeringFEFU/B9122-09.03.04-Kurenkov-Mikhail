// Зеркало DTO `qflow-api-types` (единый контракт HTTP API). Только типы.

export interface LoginResponse {
  token: string;
}
export interface ErrorBody {
  code: string;
  message: string;
}

export interface ProjectResponse {
  id: number;
  name: string;
}

export interface RepoResponse {
  id: number;
  name: string;
  root_path: string;
  current_commit: string;
  status: string;
}

export type ParamType = "int" | "float" | "bool" | "string";

export interface ParameterView {
  name: string;
  description?: string | null;
  type: ParamType;
  min: number | null;
  max: number | null;
  required: boolean;
  // Значение по умолчанию (если объявлено) — форма запуска предзаполняет им поля.
  default?: ParamValue | null;
}

export interface WindowView {
  url: string;
  element: string;
}

export interface TaskResponse {
  id: number;
  project_id: number;
  name: string;
  description: string | null;
  profiles: string[];
  parameters: ParameterView[];
  window: WindowView | null;
}

export interface ArtifactResponse {
  id: number;
  project_id: number;
  name: string;
}

export interface ManifestEntryDto {
  path: string;
  hash: string;
  size: number;
}

export interface VersionResponse {
  number: number;
  entries: ManifestEntryDto[];
  metadata: Record<string, string>;
}

export interface AliasResponse {
  name: string;
  number: number;
  is_system: boolean;
}

export interface RunArtifactRef {
  version_id: number;
  artifact_name: string;
  number: number;
}

export interface ImageResponse {
  id: number;
  /** Глобальный идентификатор образа (UUID v4). */
  uuid: string;
  task_id: number;
  /** Порядковый номер образа в пределах задачи (отображаемый). */
  task_image_number: number;
  profile: string;
  context_hash: string;
  image_ref: string | null;
  commit: string;
  status: string;
  aliases: string[];
  started_at: number | null;
  finished_at: number | null;
}

export interface ImageLogsResponse {
  lines: string[];
}

// Значение параметра запуска (untagged на стороне сервера).
export type ParamValue = boolean | number | string;

export interface CreateRunRequest {
  profile: string;
  parameters: Record<string, ParamValue>;
}

/** Инициатор запуска: пользователь (`kind: "user"`) или запуск (`kind: "run"`). */
export interface InitiatorView {
  kind: string;
  id: number;
}

export interface RunView {
  id: number;
  /** Глобальный идентификатор запуска (UUID v4). */
  uuid: string;
  task_id: number;
  /** Порядковый номер запуска в пределах задачи (отображаемый). */
  task_run_number: number;
  image_id: number | null;
  profile: string;
  commit: string;
  status: string;
  is_dirty: boolean;
  is_reproducible: boolean;
  parameters: Record<string, ParamValue>;
  started_at: number | null;
  finished_at: number | null;
  initiator: InitiatorView | null;
  outputs: RunArtifactRef[];
  inputs: RunArtifactRef[];
}

export interface RunLogsResponse {
  lines: string[];
}

// Терминальные статусы запуска — на них фронтенд прекращает опрос журнала.
export const TERMINAL_RUN_STATUSES = new Set([
  "succeeded",
  "failed",
  "cancelled",
]);

// --- Протокол WS `/events` ---

export type EventDto =
  | { kind: "RunCreated"; run: RunView }
  | { kind: "RunChanged"; run: RunView }
  | { kind: "RunLogs"; run_id: number; lines: string[] }
  | { kind: "ImageChanged"; image: ImageResponse }
  | { kind: "ImageLogs"; image_id: number; lines: string[] }
  | { kind: "TaskRegistered"; task: TaskResponse }
  | { kind: "TaskChanged"; task: TaskResponse }
  | { kind: "ArtifactCreated"; artifact: ArtifactResponse }
  | { kind: "VersionRegistered"; artifact_id: number; version: VersionResponse }
  | { kind: "AliasChanged"; artifact_id: number; alias: AliasResponse }
  | { kind: "RepoConnected"; repo: RepoResponse }
  | { kind: "RepoDisconnected"; id: number };

export type EventClientMsg =
  | { type: "Subscribe"; topics: string[] }
  | { type: "Unsubscribe"; topics: string[] };

export type EventServerMsg = { type: "Event"; topic: string; event: EventDto };

// --- Протокол WS `/bus` ---

export type BusClientMsg =
  | { type: "Subscribe"; topics: string[] }
  | { type: "Unsubscribe"; topics: string[] }
  | { type: "Publish"; topic: string; payload: unknown };

export type BusServerMsg =
  | { type: "Message"; topic: string; payload: unknown; run_id: number | null; ts: number }
  | { type: "Error"; message: string };
