// Зеркало реального браузерного SDK окна задачи (frontend/src/sdk/index.ts).
// Источник истины — host; здесь только то, чем пользуются окна примера.
declare module "@qflow/sdk" {
  export interface WindowContext {
    apiBase: string;
    token: string | null;
    taskId: number;
    projectId: number;
    runId: number;
  }

  export interface RunView {
    id: number;
    status?: string;
    profile?: string;
    parameters?: Record<string, unknown> | null;
    [key: string]: unknown;
  }

  export interface ArtifactResponse {
    id: number;
    project_id: number;
    name: string;
  }

  export interface VersionResponse {
    number: number;
    entries: Array<{ path: string; hash: string; size: number }>;
    metadata: Record<string, string>;
  }

  export type BusHandler = (payload: unknown) => void;

  export interface QflowSdk {
    readonly context: WindowContext;
    getRun(id: number): Promise<RunView>;
    listArtifacts(projectId?: number): Promise<ArtifactResponse[]>;
    listVersions(artifactId: number): Promise<VersionResponse[]>;
    getVersion(artifactId: number, n: number): Promise<VersionResponse>;
    listRunFiles(runId?: number): Promise<string[]>;
    runFile(path: string, runId?: number): Promise<Response>;
    authFetch(path: string): Promise<Response>;
    readonly bus: {
      subscribe(topic: string, handler: BusHandler): () => void;
      publish(topic: string, payload: unknown): void;
    };
    readonly events: {
      subscribe(topic: string, handler: BusHandler): () => void;
    };
  }

  export function createSdk(context: WindowContext): QflowSdk;
  export function getStylesheet(): CSSStyleSheet;
}
