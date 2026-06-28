/**
 * Резолвинг версии артефакта проекта по имени и загрузка её JSON-файла.
 *
 * Раньше окна вызывали listVersions с неверной сигнатурой и фетчили
 * `/artifacts/0/...` — артефакт никогда не находился. Теперь: имя → id через
 * listArtifacts, выбор версии этого запуска (по metadata.run_id) с откатом на
 * последнюю, затем authFetch файла версии.
 */
import type { QflowSdk } from "@qflow/sdk";

export async function loadArtifactJson<T>(
  sdk: QflowSdk,
  artifactName: string,
  fileName: string,
  preferRunId?: number,
): Promise<T | null> {
  const artifacts = await sdk.listArtifacts(sdk.context.projectId);
  const artifact = artifacts.find((a) => a.name === artifactName);
  if (!artifact) return null;

  const versions = await sdk.listVersions(artifact.id);
  if (versions.length === 0) return null;

  const matches =
    preferRunId != null
      ? versions.filter((v) => v.metadata?.["run_id"] === String(preferRunId))
      : [];
  const version = matches.length > 0 ? matches[matches.length - 1] : versions[versions.length - 1];

  const res = await sdk.authFetch(
    `/artifacts/${artifact.id}/versions/${version.number}/files/${fileName}`,
  );
  if (!res.ok) return null;
  return (await res.json()) as T;
}
