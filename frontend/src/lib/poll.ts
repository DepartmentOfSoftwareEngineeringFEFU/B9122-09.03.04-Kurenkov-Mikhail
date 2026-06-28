// Контроллер опроса журнала. Сервер отдаёт журнал по GET (не WS),
// поэтому фронтенд опрашивает его, пока сущность не в терминальном статусе.
import { TERMINAL_RUN_STATUSES } from "../api/types";

export function isTerminal(status: string): boolean {
  return TERMINAL_RUN_STATUSES.has(status.toLowerCase());
}

const TERMINAL_IMAGE_STATUSES = new Set(["ready", "failed"]);

export function isImageTerminal(status: string): boolean {
  return TERMINAL_IMAGE_STATUSES.has(status.toLowerCase());
}

export interface PollTick {
  status: string;
}

/// Опрашивает `tick` с интервалом, останавливается когда `isDone(status)`
/// или по `stop()`. Таймер и предикат завершения инъектируются для тестируемости.
export class LogPoller {
  private timer: ReturnType<typeof setTimeout> | null = null;
  private stopped = false;

  constructor(
    private readonly tick: () => Promise<PollTick>,
    private readonly isDone: (status: string) => boolean,
    private readonly intervalMs = 1500,
    private readonly schedule: (cb: () => void, ms: number) => ReturnType<typeof setTimeout> = setTimeout,
    private readonly cancel: (h: ReturnType<typeof setTimeout>) => void = clearTimeout,
  ) {}

  get running(): boolean {
    return !this.stopped;
  }

  start(): void {
    this.stopped = false;
    void this.run();
  }

  stop(): void {
    this.stopped = true;
    if (this.timer) {
      this.cancel(this.timer);
      this.timer = null;
    }
  }

  private async run(): Promise<void> {
    if (this.stopped) return;
    let status = "";
    try {
      ({ status } = await this.tick());
    } catch {
      // временная ошибка — продолжаем опрос
    }
    if (this.stopped) return;
    if (this.isDone(status)) {
      this.stopped = true;
      return;
    }
    this.timer = this.schedule(() => void this.run(), this.intervalMs);
  }
}
