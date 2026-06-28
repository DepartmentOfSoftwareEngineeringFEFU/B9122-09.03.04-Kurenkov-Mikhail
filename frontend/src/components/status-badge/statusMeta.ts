// Семантика статусов запусков/образов/заданий → цвет и поведение бейджа.
export interface StatusMeta {
  /** tailwind-класс цвета текста/точки */
  color: string;
  /** пульсация точки для «живых» статусов */
  pulse: boolean;
}

const META: Record<string, StatusMeta> = {
  created: { color: "text-state-queued", pulse: false },
  pending: { color: "text-state-queued", pulse: false },
  queued: { color: "text-state-queued", pulse: false },
  scheduling: { color: "text-state-scheduling", pulse: true },
  assigned: { color: "text-state-scheduling", pulse: true },
  building: { color: "text-state-building", pulse: true },
  running: { color: "text-state-running", pulse: true },
  paused: { color: "text-state-paused", pulse: false },
  ready: { color: "text-state-succeeded", pulse: false },
  succeeded: { color: "text-state-succeeded", pulse: false },
  done: { color: "text-state-succeeded", pulse: false },
  failed: { color: "text-state-failed", pulse: false },
  cancelled: { color: "text-state-cancelled", pulse: false },
};

export function statusMeta(status: string): StatusMeta {
  return META[status.toLowerCase()] ?? { color: "text-ink-dim", pulse: false };
}
