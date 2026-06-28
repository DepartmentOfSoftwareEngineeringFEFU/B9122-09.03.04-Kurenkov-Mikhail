import { useState } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { ImageResponse } from "../../api/types";
import { StatusBadge } from "../../components/status-badge/StatusBadge";
import { Badge } from "../../components/ui/badge";
import { ErrorLine } from "../../components/widgets/ErrorLine";

interface BuildImageButtonProps {
  taskId: number;
  profile: string;
  onBuilt?: (image: ImageResponse) => void;
}

/** Кнопка «обеспечить образ» для выбранного профиля + результат сборки. */
export function BuildImageButton({ taskId, profile, onBuilt }: BuildImageButtonProps) {
  const [image, setImage] = useState<ImageResponse | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function build(): Promise<void> {
    setError("");
    setBusy(true);
    try {
      const img = await api.ensureImage(taskId, profile);
      setImage(img);
      onBuilt?.(img);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Ошибка образа");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex items-center gap-2">
      <button type="button" className="btn" disabled={busy || !profile} onClick={() => void build()}>
        {busy ? "…" : "Собрать образ"}
      </button>
      {image && (
        <span className="flex items-center gap-2 font-mono text-xs text-ink-dim">
          образ <Badge variant="outline">#{image.task_image_number}</Badge>
          <StatusBadge status={image.status} />
        </span>
      )}
      <ErrorLine message={error} />
    </div>
  );
}
