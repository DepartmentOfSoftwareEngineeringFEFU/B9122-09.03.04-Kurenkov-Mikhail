// Клиентская валидация значений запуска по схеме параметров задачи
// (тип, границы, обязательность). Зеркалит доменную валидацию сервера,
// чтобы ошибки ловились в форме до отправки.
import type { ParameterView, ParamValue } from "../api/types";

export type RawValue = string | boolean;

/**
 * Предзаполняет «сырые» значения формы запуска объявленными default'ами.
 * bool остаётся булевым (чекбокс), прочие типы — строкой (текстовое поле).
 * Параметры без default не попадают в результат.
 */
export function seedDefaults(
  params: ParameterView[],
): Record<string, RawValue> {
  const raw: Record<string, RawValue> = {};
  for (const p of params) {
    if (p.default == null) continue;
    raw[p.name] =
      p.type === "bool" ? Boolean(p.default) : String(p.default);
  }
  return raw;
}

export interface ValidationResult {
  ok: boolean;
  values: Record<string, ParamValue>;
  errors: Record<string, string>;
}

export function validateRunParams(
  params: ParameterView[],
  raw: Record<string, RawValue>,
): ValidationResult {
  const values: Record<string, ParamValue> = {};
  const errors: Record<string, string> = {};

  for (const p of params) {
    const input = raw[p.name];

    if (p.type === "bool") {
      // Чекбокс всегда даёт булево; отсутствие трактуем как false.
      values[p.name] = input === true;
      continue;
    }

    const str = input == null ? "" : String(input).trim();
    if (str === "") {
      if (p.required) errors[p.name] = "Параметр обязателен";
      continue; // опциональный пустой — пропускаем (сервер подставит default)
    }

    if (p.type === "string") {
      values[p.name] = str;
      continue;
    }

    // int | float
    const num = Number(str);
    if (!Number.isFinite(num)) {
      errors[p.name] = "Ожидается число";
      continue;
    }
    if (p.type === "int" && !Number.isInteger(num)) {
      errors[p.name] = "Ожидается целое число";
      continue;
    }
    if (p.min != null && num < p.min) {
      errors[p.name] = `Минимум ${p.min} (значение ≥ ${p.min})`;
      continue;
    }
    if (p.max != null && num > p.max) {
      errors[p.name] = `Максимум ${p.max} (значение ≤ ${p.max})`;
      continue;
    }
    values[p.name] = num;
  }

  return { ok: Object.keys(errors).length === 0, values, errors };
}
