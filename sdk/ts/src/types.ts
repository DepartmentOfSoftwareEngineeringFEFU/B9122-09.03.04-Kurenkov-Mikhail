/** Типы qflow SDK — браузерные окна и задачи. */

export type ParamValue = string | number | boolean;

export interface RunView {
  id: number;
  task_id: number;
  image_id: number | null;
  profile: string;
  status: string;
  parameters: Record<string, ParamValue>;
  [key: string]: unknown;
}

export interface RunLogsResponse {
  lines: string[];
}

export interface VersionResponse {
  number: number;
  entries: { path: string; hash: string; size: number }[];
  metadata: Record<string, string>;
}

/** Контекст, который host передаёт окну через свойство custom-элемента. */
export interface WindowContext {
  apiBase: string;
  token: string | null;
  taskId: number;
  projectId: number;
  runId: number;
}

export type BusHandler = (payload: unknown) => void;
export type EventHandler = (data: unknown) => void;

export interface QflowSdk {
  readonly context: WindowContext;
  listRuns(taskId?: number): Promise<RunView[]>;
  getRun(id: number): Promise<RunView>;
  getRunLogs(id: number): Promise<RunLogsResponse>;
  createRun(taskId: number, profile: string, params?: Record<string, ParamValue>): Promise<RunView>;
  stopRun(id: number): Promise<void>;
  pauseRun(id: number): Promise<void>;
  resumeRun(id: number): Promise<void>;
  listVersions(artifactId: number): Promise<VersionResponse[]>;
  getVersion(artifactId: number, n: number): Promise<VersionResponse>;
  readonly bus: {
    subscribe(topic: string, handler: BusHandler): () => void;
    publish(topic: string, payload: unknown): void;
  };
  readonly events: {
    subscribe(topic: string, handler: EventHandler): () => void;
  };
}

/** Контекст задачи (для кода задачи на TS/Node). */
export interface TaskContext {
  api: string;
  token: string;
  runId: number;
  taskId: number;
  projectId: number;
  profile: string;
  parameters: Record<string, ParamValue>;
}
