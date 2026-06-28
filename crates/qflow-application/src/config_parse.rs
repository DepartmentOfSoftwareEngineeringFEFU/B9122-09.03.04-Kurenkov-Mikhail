//! Парсер `qflow.yaml` → доменный [`TaskConfig`].
//!
//! Доменный слой не знает про сериализацию, поэтому YAML разбирается здесь:
//! serde-DTO зеркалят формат файла (skill `qflow-config`), затем отображаются в
//! доменные типы. Ошибки структуры/неизвестного типа параметра →
//! [`AppError::InvalidConfig`]. Инварианты (дубли, границы) проверяет уже
//! [`TaskConfig::validate`] в use-case'е.

use crate::error::AppError;
use qflow_domain::parameter::{ParamType, ParamValue, ParameterSchema, ParameterSpec};
use qflow_domain::profile::Mount;
use qflow_domain::task::{BuildSpec, ProfileSpec, RunSpec, TaskConfig, WindowConfig};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigDto {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    build: BuildDto,
    #[serde(default)]
    run: RunDto,
    #[serde(default)]
    parameters: Vec<ParameterDto>,
    #[serde(default)]
    profiles: Vec<ProfileDto>,
    #[serde(default)]
    window: Option<WindowDto>,
    // apiVersion присутствует в файле, но для прототипа не используется.
    #[serde(rename = "apiVersion", default)]
    _api_version: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildDto {
    #[serde(default)]
    containerfile: Option<String>,
    #[serde(default)]
    context: Option<String>,
    #[serde(default)]
    args: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunDto {
    #[serde(default)]
    command: Option<Vec<String>>,
    #[serde(default)]
    workdir: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    labels: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ParameterDto {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(rename = "type")]
    ty: String,
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
    #[serde(default)]
    default: Option<serde_norway::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileDto {
    name: String,
    #[serde(default)]
    build: BuildDto,
    #[serde(default)]
    run: RunDto,
    #[serde(default)]
    mounts: Vec<MountDto>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MountDto {
    source: String,
    target: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowDto {
    url: String,
    element: String,
}

/// Разбирает текст `qflow.yaml` в доменную конфигурацию задачи.
pub fn parse_task_config(yaml: &str) -> Result<TaskConfig, AppError> {
    let dto: ConfigDto = serde_norway::from_str(yaml)
        .map_err(|e| AppError::InvalidConfig(format!("разбор qflow.yaml: {e}")))?;

    let params = dto
        .parameters
        .into_iter()
        .map(parameter_from_dto)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(TaskConfig {
        name: dto.name,
        description: dto.description,
        build: build_from_dto(dto.build),
        run: run_from_dto(dto.run),
        parameters: ParameterSchema { params },
        profiles: dto.profiles.into_iter().map(profile_from_dto).collect(),
        window: dto.window.map(|w| WindowConfig {
            url: w.url,
            element: w.element,
        }),
    })
}

fn build_from_dto(b: BuildDto) -> BuildSpec {
    BuildSpec {
        containerfile: b.containerfile,
        context: b.context,
        args: b.args,
    }
}

fn run_from_dto(r: RunDto) -> RunSpec {
    RunSpec {
        command: r.command,
        workdir: r.workdir,
        env: r.env,
        labels: r.labels,
    }
}

fn profile_from_dto(p: ProfileDto) -> ProfileSpec {
    ProfileSpec {
        name: p.name,
        build: build_from_dto(p.build),
        run: run_from_dto(p.run),
        mounts: p
            .mounts
            .into_iter()
            .map(|m| Mount {
                source: m.source,
                target: m.target,
            })
            .collect(),
    }
}

fn parameter_from_dto(p: ParameterDto) -> Result<ParameterSpec, AppError> {
    let ty = parse_param_type(&p.ty, &p.name)?;
    let default = p
        .default
        .map(|v| convert_default(ty, &v, &p.name))
        .transpose()?;
    Ok(ParameterSpec {
        name: p.name,
        description: p.description,
        ty,
        min: p.min,
        max: p.max,
        default,
    })
}

fn parse_param_type(raw: &str, param: &str) -> Result<ParamType, AppError> {
    match raw {
        "int" => Ok(ParamType::Int),
        "float" => Ok(ParamType::Float),
        "bool" => Ok(ParamType::Bool),
        "string" => Ok(ParamType::String),
        other => Err(AppError::InvalidConfig(format!(
            "параметр '{param}': неизвестный тип '{other}'"
        ))),
    }
}

/// Преобразует YAML-значение default к объявленному типу параметра.
fn convert_default(
    ty: ParamType,
    value: &serde_norway::Value,
    param: &str,
) -> Result<ParamValue, AppError> {
    let mismatch = || {
        AppError::InvalidConfig(format!(
            "параметр '{param}': значение по умолчанию не соответствует типу {}",
            ty.as_str()
        ))
    };
    match ty {
        ParamType::Int => value.as_i64().map(ParamValue::Int).ok_or_else(mismatch),
        ParamType::Float => value.as_f64().map(ParamValue::Float).ok_or_else(mismatch),
        ParamType::Bool => value.as_bool().map(ParamValue::Bool).ok_or_else(mismatch),
        ParamType::String => value
            .as_str()
            .map(|s| ParamValue::String(s.to_string()))
            .ok_or_else(mismatch),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
apiVersion: qflow/v1
name: strategies/trend/train
description: Обучение
build:
  containerfile: ./Containerfile
  context: .
  args:
    BASE_IMAGE: python:3.11-slim
run:
  command: ["python", "-u", "train.py"]
  workdir: /app
  env:
    PYTHONUNBUFFERED: "1"
  labels: ["cpu"]
parameters:
  - name: learning_rate
    type: float
    min: 0.0001
    max: 1.0
    default: 0.001
  - name: epochs
    type: int
    min: 1
    max: 1000
    default: 50
  - name: use_gpu
    type: bool
    default: false
profiles:
  - name: dev
    mounts:
      - source: .
        target: /app
    run:
      env:
        LOG_LEVEL: debug
  - name: release
    build:
      args:
        BASE_IMAGE: python:3.11
window:
  url: ./window/dist/index.js
  element: trend-train-window
"#;

    #[test]
    fn parses_full_config() {
        let cfg = parse_task_config(SAMPLE).unwrap();
        assert_eq!(cfg.name, "strategies/trend/train");
        assert_eq!(cfg.parameters.params.len(), 3);
        assert_eq!(cfg.profiles.len(), 2);
        assert_eq!(cfg.window.as_ref().unwrap().element, "trend-train-window");
        // default'ы приведены к типам.
        assert_eq!(cfg.parameters.params[1].default, Some(ParamValue::Int(50)));
        assert_eq!(
            cfg.parameters.params[2].default,
            Some(ParamValue::Bool(false))
        );
    }

    #[test]
    fn parses_rl_ats_manifests() {
        // Гард от дрейфа схемы: примеры задач должны разбираться и резолвить профили.
        let gen_yaml = include_str!("../../../examples/rl-ats/generator/qflow.yaml");
        let gen = parse_task_config(gen_yaml).unwrap();
        assert_eq!(gen.name, "tools/generator");
        assert_eq!(gen.window.as_ref().unwrap().element, "rf-generator-window");
        gen.resolve("release").unwrap();

        let train_yaml = include_str!("../../../examples/rl-ats/train/qflow.yaml");
        let train = parse_task_config(train_yaml).unwrap();
        assert_eq!(train.name, "train");
        assert_eq!(train.window.as_ref().unwrap().element, "rf-train-window");
        train.resolve("release").unwrap();

        // retrain: параметр promote — bool с default true (синхронизирован с run.py).
        let retrain_yaml = include_str!("../../../examples/rl-ats/retrain_pipeline/qflow.yaml");
        let retrain = parse_task_config(retrain_yaml).unwrap();
        let promote = retrain
            .parameters
            .params
            .iter()
            .find(|p| p.name == "promote")
            .expect("параметр promote");
        assert_eq!(promote.ty, ParamType::Bool);
        assert_eq!(promote.default, Some(ParamValue::Bool(true)));
        retrain.resolve("release").unwrap();

        // depgraph: имя выходного артефакта вынесено в параметр (не захардкожено в run.py).
        let depgraph_yaml = include_str!("../../../examples/rl-ats/depgraph/qflow.yaml");
        let depgraph = parse_task_config(depgraph_yaml).unwrap();
        let depgraph_artifact = depgraph
            .parameters
            .params
            .iter()
            .find(|p| p.name == "depgraph_artifact")
            .expect("параметр depgraph_artifact");
        assert_eq!(
            depgraph_artifact.default,
            Some(ParamValue::String("ml/depgraph".into()))
        );
        depgraph.resolve("release").unwrap();
    }

    #[test]
    fn unknown_parameter_type_rejected() {
        let yaml = "name: t\nparameters:\n  - name: x\n    type: complex\n";
        assert!(matches!(
            parse_task_config(yaml),
            Err(AppError::InvalidConfig(_))
        ));
    }

    #[test]
    fn default_type_mismatch_rejected() {
        let yaml = "name: t\nparameters:\n  - name: x\n    type: int\n    default: hello\n";
        assert!(matches!(
            parse_task_config(yaml),
            Err(AppError::InvalidConfig(_))
        ));
    }

    #[test]
    fn malformed_yaml_rejected() {
        assert!(matches!(
            parse_task_config("name: [unterminated"),
            Err(AppError::InvalidConfig(_))
        ));
    }

    #[test]
    fn unknown_field_rejected() {
        let yaml = "name: t\nbogus: 1\n";
        assert!(matches!(
            parse_task_config(yaml),
            Err(AppError::InvalidConfig(_))
        ));
    }

    #[test]
    fn minimal_config_parses() {
        let cfg = parse_task_config("name: t\n").unwrap();
        assert_eq!(cfg.name, "t");
        assert!(cfg.profiles.is_empty());
        assert!(cfg.window.is_none());
    }
}
