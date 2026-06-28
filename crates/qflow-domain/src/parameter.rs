//! Схема параметров запуска и их валидация.
//!
//! [`ParameterSchema::validate`] проверяет типы и границы переданных значений,
//! подставляет значения по умолчанию и отклоняет неизвестные/отсутствующие
//! обязательные параметры. Контракт зафиксирован тестами в конце модуля.

use crate::DomainError;
use std::collections::BTreeMap;

/// Тип параметра.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    Int,
    Float,
    Bool,
    String,
}

impl ParamType {
    pub fn as_str(self) -> &'static str {
        match self {
            ParamType::Int => "int",
            ParamType::Float => "float",
            ParamType::Bool => "bool",
            ParamType::String => "string",
        }
    }
}

/// Значение параметра.
#[derive(Debug, Clone, PartialEq)]
pub enum ParamValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
}

/// Спецификация одного параметра из схемы задачи.
#[derive(Debug, Clone, PartialEq)]
pub struct ParameterSpec {
    pub name: String,
    pub description: Option<String>,
    pub ty: ParamType,
    /// Границы значений — только для числовых типов.
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub default: Option<ParamValue>,
}

/// Схема параметров задачи.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParameterSchema {
    pub params: Vec<ParameterSpec>,
}

impl ParameterSchema {
    /// Валидирует и нормализует переданные значения параметров запуска:
    /// - проверяет соответствие типов;
    /// - проверяет границы для числовых типов;
    /// - подставляет значения по умолчанию для отсутствующих параметров;
    /// - отклоняет неизвестные параметры;
    /// - отклоняет отсутствие обязательного параметра без значения по умолчанию.
    ///
    pub fn validate(
        &self,
        mut provided: BTreeMap<String, ParamValue>,
    ) -> Result<BTreeMap<String, ParamValue>, DomainError> {
        let mut out = BTreeMap::new();

        for spec in &self.params {
            let value = match provided.remove(&spec.name) {
                Some(value) => {
                    check_type(spec, &value)?;
                    check_range(spec, &value)?;
                    value
                }
                None => spec
                    .default
                    .clone()
                    .ok_or_else(|| DomainError::ParameterMissing {
                        name: spec.name.clone(),
                    })?,
            };
            out.insert(spec.name.clone(), value);
        }

        if let Some(name) = provided.into_keys().next() {
            return Err(DomainError::ParameterUnknown { name });
        }

        Ok(out)
    }

    /// Проверяет инварианты самой схемы (без значений запуска):
    /// - нет дублей имён параметров;
    /// - `min <= max` для числовых границ;
    /// - значение по умолчанию соответствует типу и лежит в границах.
    pub fn validate_schema(&self) -> Result<(), DomainError> {
        let mut seen = std::collections::BTreeSet::new();
        for spec in &self.params {
            if !seen.insert(spec.name.as_str()) {
                return Err(DomainError::DuplicateParameter {
                    name: spec.name.clone(),
                });
            }
            if let (Some(min), Some(max)) = (spec.min, spec.max) {
                if min > max {
                    return Err(DomainError::InvalidParameterBounds {
                        name: spec.name.clone(),
                    });
                }
            }
            if let Some(default) = &spec.default {
                check_type(spec, default)?;
                if out_of_range(spec, default) {
                    return Err(DomainError::DefaultOutOfRange {
                        name: spec.name.clone(),
                    });
                }
            }
        }
        Ok(())
    }
}

/// Проверяет соответствие значения объявленному типу параметра.
fn check_type(spec: &ParameterSpec, value: &ParamValue) -> Result<(), DomainError> {
    let ok = matches!(
        (spec.ty, value),
        (ParamType::Int, ParamValue::Int(_))
            | (ParamType::Float, ParamValue::Float(_))
            | (ParamType::Bool, ParamValue::Bool(_))
            | (ParamType::String, ParamValue::String(_))
    );
    if ok {
        Ok(())
    } else {
        Err(DomainError::ParameterType {
            name: spec.name.clone(),
            expected: spec.ty.as_str(),
        })
    }
}

/// Лежит ли числовое значение вне границ `[min, max]` (для нечисел — всегда `false`).
fn out_of_range(spec: &ParameterSpec, value: &ParamValue) -> bool {
    let number = match value {
        ParamValue::Int(i) => *i as f64,
        ParamValue::Float(f) => *f,
        _ => return false,
    };
    spec.min.is_some_and(|min| number < min) || spec.max.is_some_and(|max| number > max)
}

/// Проверяет границы `[min, max]` для числовых значений.
fn check_range(spec: &ParameterSpec, value: &ParamValue) -> Result<(), DomainError> {
    if out_of_range(spec, value) {
        return Err(DomainError::ParameterOutOfRange {
            name: spec.name.clone(),
            min: spec.min.map_or_else(|| "-∞".to_string(), |m| m.to_string()),
            max: spec.max.map_or_else(|| "+∞".to_string(), |m| m.to_string()),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DomainError;

    /// Схема с обязательным параметром без значения по умолчанию (`seed`)
    /// и двумя параметрами со значениями по умолчанию.
    fn schema() -> ParameterSchema {
        ParameterSchema {
            params: vec![
                ParameterSpec {
                    name: "seed".into(),
                    description: None,
                    ty: ParamType::Int,
                    min: None,
                    max: None,
                    default: None,
                },
                ParameterSpec {
                    name: "epochs".into(),
                    description: Some("число эпох".into()),
                    ty: ParamType::Int,
                    min: Some(1.0),
                    max: Some(1000.0),
                    default: Some(ParamValue::Int(50)),
                },
                ParameterSpec {
                    name: "use_gpu".into(),
                    description: None,
                    ty: ParamType::Bool,
                    min: None,
                    max: None,
                    default: Some(ParamValue::Bool(false)),
                },
            ],
        }
    }

    #[test]
    fn applies_defaults_for_missing_parameters() {
        let s = schema();
        let mut provided = BTreeMap::new();
        provided.insert("seed".to_string(), ParamValue::Int(7));

        let out = s.validate(provided).expect("дефолты должны примениться");
        assert_eq!(out.get("seed"), Some(&ParamValue::Int(7)));
        assert_eq!(out.get("epochs"), Some(&ParamValue::Int(50)));
        assert_eq!(out.get("use_gpu"), Some(&ParamValue::Bool(false)));
    }

    #[test]
    fn rejects_missing_required_without_default() {
        let s = schema();
        let result = s.validate(BTreeMap::new());
        assert!(matches!(
            result,
            Err(DomainError::ParameterMissing { name }) if name == "seed"
        ));
    }

    #[test]
    fn rejects_type_mismatch() {
        let s = schema();
        let mut provided = BTreeMap::new();
        provided.insert("seed".to_string(), ParamValue::Bool(true));
        assert!(matches!(
            s.validate(provided),
            Err(DomainError::ParameterType {
                expected: "int",
                ..
            })
        ));
    }

    #[test]
    fn rejects_out_of_range() {
        let s = schema();
        let mut provided = BTreeMap::new();
        provided.insert("seed".to_string(), ParamValue::Int(1));
        provided.insert("epochs".to_string(), ParamValue::Int(5000));
        assert!(matches!(
            s.validate(provided),
            Err(DomainError::ParameterOutOfRange { .. })
        ));
    }

    #[test]
    fn rejects_unknown_parameter() {
        let s = schema();
        let mut provided = BTreeMap::new();
        provided.insert("seed".to_string(), ParamValue::Int(1));
        provided.insert("nonexistent".to_string(), ParamValue::Int(1));
        assert!(matches!(
            s.validate(provided),
            Err(DomainError::ParameterUnknown { .. })
        ));
    }
}
