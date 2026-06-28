import { useEffect, useState, type FormEvent } from "react";
import { api } from "../../api/config";
import { ApiError } from "../../api/client";
import type { ParameterView, RunView, TaskResponse } from "../../api/types";
import { validateRunParams, seedDefaults, type RawValue } from "../../lib/params";
import { ErrorLine } from "../../components/widgets/ErrorLine";

interface CreateRunFormProps {
  task: TaskResponse;
  profile: string;
  onCreated: (run: RunView) => void;
}

/** Форма создания запуска: параметры задачи с клиентской валидацией. */
export function CreateRunForm({
  task,
  profile,
  onCreated,
}: CreateRunFormProps) {
  // Предзаполняем форму default'ами параметров.
  const [raw, setRaw] = useState<Record<string, RawValue>>(() =>
    seedDefaults(task.parameters),
  );
  const [fieldErrors, setFieldErrors] = useState<Record<string, string>>({});
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  // Сигнатура схемы параметров; меняется лишь при живом обновлении конфигурации
  // задачи (TaskChanged после правки qflow.yaml). На изменение переинициализируем
  // форму default'ами — иначе новые параметры остались бы без своих значений.
  const schemaKey = task.parameters
    .map((p) => `${p.name}:${p.type}:${p.default ?? ""}`)
    .join("|");
  useEffect(() => {
    setRaw(seedDefaults(task.parameters));
    setFieldErrors({});
    // eslint-disable-next-line react-hooks/exhaustive-deps -- пересев только при смене схемы
  }, [schemaKey]);

  function setValue(name: string, v: RawValue): void {
    setRaw((prev) => ({ ...prev, [name]: v }));
  }

  async function submit(e: FormEvent): Promise<void> {
    e.preventDefault();
    setError("");
    const { ok, values, errors } = validateRunParams(task.parameters, raw);
    setFieldErrors(errors);
    if (!ok) return;
    setBusy(true);
    try {
      const run = await api.createRun(task.id, { profile, parameters: values });
      onCreated(run);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Ошибка запуска");
    } finally {
      setBusy(false);
    }
  }

  function renderField(p: ParameterView) {
    const id = `run-param-${p.name}`;
    const err = fieldErrors[p.name];

    if (p.type === "bool") {
      return (
        <div key={p.name}>
          <label className="label" htmlFor={id}>
            {p.name} <span className="text-ink-faint">{p.type}</span>
          </label>
          {p.description && (
            <div className="mb-1 font-mono text-[11px] text-ink-faint">
              {p.description}
            </div>
          )}
          <input
            id={id}
            type="checkbox"
            className="h-4 w-4 accent-signal"
            checked={raw[p.name] === true}
            onChange={(e) => setValue(p.name, e.target.checked)}
          />
        </div>
      );
    }

    return (
      <div key={p.name}>
        <label className="label" htmlFor={id}>
          {p.name}{" "}
          <span className="text-ink-faint">
            {p.type}
            {p.required ? " *" : ""}
          </span>
          {(p.min != null || p.max != null) && (
            <span className="text-ink-faint">
              {" "}
              [{p.min ?? "−∞"}…{p.max ?? "+∞"}]
            </span>
          )}
        </label>
        {p.description && (
          <div className="mb-1 font-mono text-[11px] text-ink-faint">
            {p.description}
          </div>
        )}
        <input
          id={id}
          className={`field ${err ? "border-state-failed" : ""}`}
          type={p.type === "string" ? "text" : "number"}
          step={p.type === "float" ? "any" : "1"}
          value={(raw[p.name] as string) ?? ""}
          onChange={(e) => setValue(p.name, e.target.value)}
        />
        {err && (
          <div className="mt-1 font-mono text-[11px] text-state-failed">
            {err}
          </div>
        )}
      </div>
    );
  }

  return (
    <form className="panel space-y-4 p-4" onSubmit={(e) => void submit(e)}>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        {task.parameters.map(renderField)}
      </div>
      <ErrorLine message={error} />
      <button className="btn btn-signal" type="submit" disabled={busy}>
        {busy ? "…" : "Запустить"}
      </button>
    </form>
  );
}
