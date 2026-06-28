// Тонкий типизированный HTTP-клиент control plane. Прикрепляет bearer-токен,
// разбирает единое тело ошибки (`ErrorBody`), вызывает `onUnauthorized` на 401.
import type {
  AliasResponse,
  ArtifactResponse,
  CreateRunRequest,
  ImageLogsResponse,
  ImageResponse,
  LoginResponse,
  ProjectResponse,
  RepoResponse,
  RunLogsResponse,
  RunView,
  TaskResponse,
  VersionResponse,
} from "./types";

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

export interface ApiClientOptions {
  baseUrl: string;
  getToken: () => string | null;
  onUnauthorized?: () => void;
}

export class ApiClient {
  constructor(private readonly opts: ApiClientOptions) {}

  get baseUrl(): string {
    return this.opts.baseUrl;
  }

  private async request<T>(
    method: string,
    path: string,
    body?: unknown,
  ): Promise<T> {
    const headers: Record<string, string> = {};
    const token = this.opts.getToken();
    if (token) headers["authorization"] = `Bearer ${token}`;
    if (body !== undefined) headers["content-type"] = "application/json";

    const res = await fetch(`${this.opts.baseUrl}${path}`, {
      method,
      headers,
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });

    if (res.status === 401) this.opts.onUnauthorized?.();

    if (!res.ok) {
      let code = "error";
      let message = res.statusText || `HTTP ${res.status}`;
      try {
        const parsed = (await res.json()) as {
          code?: string;
          message?: string;
        };
        if (parsed.code) code = parsed.code;
        if (parsed.message) message = parsed.message;
      } catch {
        /* тело не JSON — оставляем статус-строку */
      }
      throw new ApiError(res.status, code, message);
    }

    if (res.status === 204) return undefined as T;
    const text = await res.text();
    return (text ? JSON.parse(text) : undefined) as T;
  }

  // --- Аутентификация ---
  login(username: string, password: string): Promise<LoginResponse> {
    return this.request("POST", "/auth/login", { username, password });
  }
  register(username: string, password: string): Promise<LoginResponse> {
    return this.request("POST", "/auth/register", { username, password });
  }
  logout(): Promise<void> {
    return this.request("POST", "/auth/logout");
  }

  // --- Проекты ---
  listProjects(): Promise<ProjectResponse[]> {
    return this.request("GET", "/projects");
  }
  createProject(name: string): Promise<ProjectResponse> {
    return this.request("POST", "/projects", { name });
  }
  getProject(id: number): Promise<ProjectResponse> {
    return this.request("GET", `/projects/${id}`);
  }
  deleteProject(id: number): Promise<void> {
    return this.request("DELETE", `/projects/${id}`);
  }

  // --- Репозитории ---
  listRepos(): Promise<RepoResponse[]> {
    return this.request("GET", "/repos");
  }
  getRepoTree(id: number): Promise<string[]> {
    return this.request("GET", `/repos/${id}/tree`);
  }

  // --- Задачи ---
  listTasks(projectId: number): Promise<TaskResponse[]> {
    return this.request("GET", `/projects/${projectId}/tasks`);
  }
  getTask(id: number): Promise<TaskResponse> {
    return this.request("GET", `/tasks/${id}`);
  }
  registerTask(
    projectId: number,
    repoId: number,
    configPath: string,
  ): Promise<TaskResponse> {
    return this.request("POST", `/projects/${projectId}/tasks`, {
      repo_id: repoId,
      config_path: configPath,
    });
  }
  deleteTask(id: number): Promise<void> {
    return this.request("DELETE", `/tasks/${id}`);
  }

  // --- Образы ---
  listImages(taskId: number): Promise<ImageResponse[]> {
    return this.request("GET", `/tasks/${taskId}/images`);
  }
  ensureImage(taskId: number, profile: string): Promise<ImageResponse> {
    return this.request("POST", `/tasks/${taskId}/images`, { profile });
  }
  getImage(id: number): Promise<ImageResponse> {
    return this.request("GET", `/images/${id}`);
  }
  getImageLogs(id: number): Promise<ImageLogsResponse> {
    return this.request("GET", `/images/${id}/logs`);
  }
  deleteImage(id: number): Promise<void> {
    return this.request("DELETE", `/images/${id}`);
  }
  cancelImageBuild(id: number): Promise<void> {
    return this.request("POST", `/images/${id}/cancel`);
  }
  listImageAliases(id: number): Promise<string[]> {
    return this.request("GET", `/images/${id}/aliases`);
  }
  createImageAlias(id: number, name: string): Promise<void> {
    return this.request("POST", `/images/${id}/aliases`, { name });
  }
  deleteImageAlias(id: number, name: string): Promise<void> {
    return this.request("DELETE", `/images/${id}/aliases/${name}`);
  }

  // --- Запуски ---
  listRuns(taskId: number): Promise<RunView[]> {
    return this.request("GET", `/tasks/${taskId}/runs`);
  }
  getRun(id: number): Promise<RunView> {
    return this.request("GET", `/runs/${id}`);
  }
  createRun(taskId: number, body: CreateRunRequest): Promise<RunView> {
    return this.request("POST", `/tasks/${taskId}/runs`, body);
  }
  getRunLogs(id: number): Promise<RunLogsResponse> {
    return this.request("GET", `/runs/${id}/logs`);
  }
  stopRun(id: number): Promise<void> {
    return this.request("POST", `/runs/${id}/stop`);
  }
  pauseRun(id: number): Promise<void> {
    return this.request("POST", `/runs/${id}/pause`);
  }
  resumeRun(id: number): Promise<void> {
    return this.request("POST", `/runs/${id}/resume`);
  }
  restartRun(id: number): Promise<RunView> {
    return this.request("POST", `/runs/${id}/restart`);
  }
  deleteRun(id: number): Promise<void> {
    return this.request("DELETE", `/runs/${id}`);
  }

  // --- Артефакты ---
  listArtifacts(projectId: number): Promise<ArtifactResponse[]> {
    return this.request("GET", `/projects/${projectId}/artifacts`);
  }
  getArtifact(id: number): Promise<ArtifactResponse> {
    return this.request("GET", `/artifacts/${id}`);
  }
  createArtifact(projectId: number, name: string): Promise<ArtifactResponse> {
    return this.request("POST", `/projects/${projectId}/artifacts`, { name });
  }
  deleteArtifact(artifactId: number): Promise<void> {
    return this.request("DELETE", `/artifacts/${artifactId}`);
  }
  deleteVersion(artifactId: number, n: number): Promise<void> {
    return this.request("DELETE", `/artifacts/${artifactId}/versions/${n}`);
  }
  listVersions(artifactId: number): Promise<VersionResponse[]> {
    return this.request("GET", `/artifacts/${artifactId}/versions`);
  }
  getVersion(artifactId: number, n: number): Promise<VersionResponse> {
    return this.request("GET", `/artifacts/${artifactId}/versions/${n}`);
  }
  listAliases(artifactId: number): Promise<AliasResponse[]> {
    return this.request("GET", `/artifacts/${artifactId}/aliases`);
  }
  createAlias(
    artifactId: number,
    name: string,
    number_: number,
  ): Promise<void> {
    return this.request("POST", `/artifacts/${artifactId}/aliases`, {
      name,
      number: number_,
    });
  }
  getAlias(
    artifactId: number,
    name: string,
  ): Promise<{ name: string; number: number }> {
    return this.request("GET", `/artifacts/${artifactId}/aliases/${name}`);
  }
  deleteAlias(artifactId: number, name: string): Promise<void> {
    return this.request("DELETE", `/artifacts/${artifactId}/aliases/${name}`);
  }
  versionFileUrl(artifactId: number, n: number, path: string): string {
    return `${this.opts.baseUrl}/artifacts/${artifactId}/versions/${n}/files/${path}`;
  }
}
