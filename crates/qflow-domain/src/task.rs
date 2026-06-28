//! Конфигурация задачи (`qflow.yaml`) как доменная модель: глобальные настройки
//! сборки/запуска, профили с переопределениями, схема параметров, окно.
//!
//! Здесь — чистая логика слияния «глобальное → профиль» (см. skill `qflow-config`)
//! и валидация инвариантов конфигурации. Парсинг YAML живёт в прикладном слое
//! (домену сериализация запрещена).

use crate::ids::{ProjectId, RepoId, TaskId};
use crate::parameter::ParameterSchema;
use crate::profile::Mount;
use crate::DomainError;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// Глобальные или профильные настройки сборки.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildSpec {
    pub containerfile: Option<String>,
    pub context: Option<String>,
    pub args: BTreeMap<String, String>,
}

/// Глобальные или профильные настройки запуска.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunSpec {
    pub command: Option<Vec<String>>,
    pub workdir: Option<String>,
    pub env: BTreeMap<String, String>,
    pub labels: Option<Vec<String>>,
}

/// Окно задачи (web-компонент). Необязательно, задаётся только глобально.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowConfig {
    pub url: String,
    pub element: String,
}

/// Профиль сборки/запуска: имя, переопределения build/run и монтирования.
///
/// Тип профиля выводится из `mounts`: непустой ⇒ профиль с монтированием
/// (разработка); пустой ⇒ воспроизводимый профиль.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSpec {
    pub name: String,
    pub build: BuildSpec,
    pub run: RunSpec,
    pub mounts: Vec<Mount>,
}

impl ProfileSpec {
    pub fn is_reproducible(&self) -> bool {
        self.mounts.is_empty()
    }
}

/// Полная конфигурация задачи (распарсенная из `qflow.yaml`, до слияния).
#[derive(Debug, Clone, PartialEq)]
pub struct TaskConfig {
    pub name: String,
    pub description: Option<String>,
    pub build: BuildSpec,
    pub run: RunSpec,
    pub parameters: ParameterSchema,
    pub profiles: Vec<ProfileSpec>,
    pub window: Option<WindowConfig>,
}

/// Эффективные настройки конкретного профиля после слияния «глобальное → профиль».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProfile {
    pub name: String,
    pub containerfile: Option<String>,
    pub context: Option<String>,
    pub args: BTreeMap<String, String>,
    pub command: Option<Vec<String>>,
    pub workdir: Option<String>,
    pub env: BTreeMap<String, String>,
    pub labels: Option<Vec<String>>,
    pub mounts: Vec<Mount>,
}

impl ResolvedProfile {
    pub fn is_reproducible(&self) -> bool {
        self.mounts.is_empty()
    }
}

impl TaskConfig {
    /// Проверяет инварианты конфигурации: дубли имён профилей, инварианты схемы
    /// параметров (дубли, границы, значения по умолчанию).
    pub fn validate(&self) -> Result<(), DomainError> {
        self.parameters.validate_schema()?;
        let mut seen = BTreeSet::new();
        for profile in &self.profiles {
            if !seen.insert(profile.name.as_str()) {
                return Err(DomainError::DuplicateProfile {
                    name: profile.name.clone(),
                });
            }
        }
        Ok(())
    }

    /// Сливает глобальные настройки с профилем по правилам skill `qflow-config`:
    /// скаляры (`containerfile`/`context`/`workdir`) и списки (`command`/`labels`)
    /// заменяются профилем целиком; map (`args`/`env`) — глубокое слияние, профиль
    /// выигрывает; `mounts` берутся из профиля.
    pub fn resolve(&self, profile_name: &str) -> Result<ResolvedProfile, DomainError> {
        let profile = self
            .profiles
            .iter()
            .find(|p| p.name == profile_name)
            .ok_or_else(|| DomainError::UnknownProfile {
                name: profile_name.to_string(),
            })?;

        let mut args = self.build.args.clone();
        args.extend(profile.build.args.clone());

        let mut env = self.run.env.clone();
        env.extend(profile.run.env.clone());

        Ok(ResolvedProfile {
            name: profile.name.clone(),
            containerfile: profile
                .build
                .containerfile
                .clone()
                .or_else(|| self.build.containerfile.clone()),
            context: profile
                .build
                .context
                .clone()
                .or_else(|| self.build.context.clone()),
            args,
            command: profile
                .run
                .command
                .clone()
                .or_else(|| self.run.command.clone()),
            workdir: profile
                .run
                .workdir
                .clone()
                .or_else(|| self.run.workdir.clone()),
            env,
            labels: profile
                .run
                .labels
                .clone()
                .or_else(|| self.run.labels.clone()),
            mounts: profile.mounts.clone(),
        })
    }
}

/// Зарегистрированная задача: конфигурация, привязанная к проекту и коммиту.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: TaskId,
    pub project_id: ProjectId,
    pub repo_id: RepoId,
    pub commit: String,
    /// Путь файла `qflow.yaml` (отн. корня репозитория), как передан при
    /// регистрации — используется для повторного чтения актуального конфига.
    pub config_path: String,
    pub config: TaskConfig,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::{ParamType, ParamValue, ParameterSpec};

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// Конфиг с глобальными build/run и двумя профилями (dev с mount, release без).
    fn config() -> TaskConfig {
        TaskConfig {
            name: "strategies/train".into(),
            description: None,
            build: BuildSpec {
                containerfile: Some("./Containerfile".into()),
                context: Some(".".into()),
                args: map(&[("BASE", "py:3.11-slim"), ("FOO", "1")]),
            },
            run: RunSpec {
                command: Some(vec!["python".into(), "train.py".into()]),
                workdir: Some("/app".into()),
                env: map(&[("PYTHONUNBUFFERED", "1")]),
                labels: Some(vec!["cpu".into()]),
            },
            parameters: ParameterSchema::default(),
            profiles: vec![
                ProfileSpec {
                    name: "dev".into(),
                    build: BuildSpec::default(),
                    run: RunSpec {
                        env: map(&[("LOG_LEVEL", "debug")]),
                        ..RunSpec::default()
                    },
                    mounts: vec![Mount {
                        source: ".".into(),
                        target: "/app".into(),
                    }],
                },
                ProfileSpec {
                    name: "release".into(),
                    build: BuildSpec {
                        args: map(&[("BASE", "py:3.11")]),
                        ..BuildSpec::default()
                    },
                    run: RunSpec::default(),
                    mounts: vec![],
                },
            ],
            window: None,
        }
    }

    #[test]
    fn args_deep_merge_profile_wins() {
        let resolved = config().resolve("release").unwrap();
        // BASE переопределён профилем, FOO унаследован из глобального.
        assert_eq!(resolved.args.get("BASE"), Some(&"py:3.11".to_string()));
        assert_eq!(resolved.args.get("FOO"), Some(&"1".to_string()));
    }

    #[test]
    fn env_deep_merge_profile_wins() {
        let resolved = config().resolve("dev").unwrap();
        assert_eq!(resolved.env.get("PYTHONUNBUFFERED"), Some(&"1".to_string()));
        assert_eq!(resolved.env.get("LOG_LEVEL"), Some(&"debug".to_string()));
    }

    #[test]
    fn command_and_labels_inherited_when_profile_silent() {
        let resolved = config().resolve("dev").unwrap();
        assert_eq!(
            resolved.command,
            Some(vec!["python".to_string(), "train.py".to_string()])
        );
        assert_eq!(resolved.labels, Some(vec!["cpu".to_string()]));
    }

    #[test]
    fn command_replaced_wholesale_by_profile() {
        let mut cfg = config();
        cfg.profiles[0].run.command = Some(vec!["bash".into()]);
        let resolved = cfg.resolve("dev").unwrap();
        assert_eq!(resolved.command, Some(vec!["bash".to_string()]));
    }

    #[test]
    fn scalars_replaced_by_profile() {
        let mut cfg = config();
        cfg.profiles[1].build.containerfile = Some("./Containerfile.rel".into());
        cfg.profiles[1].run.workdir = Some("/srv".into());
        let resolved = cfg.resolve("release").unwrap();
        assert_eq!(resolved.containerfile, Some("./Containerfile.rel".into()));
        assert_eq!(resolved.context, Some(".".into())); // унаследован
        assert_eq!(resolved.workdir, Some("/srv".into()));
    }

    #[test]
    fn profile_type_inferred_from_mounts() {
        let cfg = config();
        assert!(!cfg.resolve("dev").unwrap().is_reproducible());
        assert!(cfg.resolve("release").unwrap().is_reproducible());
    }

    #[test]
    fn unknown_profile_rejected() {
        assert!(matches!(
            config().resolve("missing"),
            Err(DomainError::UnknownProfile { .. })
        ));
    }

    #[test]
    fn validate_accepts_clean_config() {
        assert!(config().validate().is_ok());
    }

    #[test]
    fn validate_rejects_duplicate_profile() {
        let mut cfg = config();
        cfg.profiles[1].name = "dev".into();
        assert!(matches!(
            cfg.validate(),
            Err(DomainError::DuplicateProfile { name }) if name == "dev"
        ));
    }

    #[test]
    fn validate_rejects_duplicate_parameter() {
        let mut cfg = config();
        cfg.parameters = ParameterSchema {
            params: vec![
                ParameterSpec {
                    name: "lr".into(),
                    description: None,
                    ty: ParamType::Float,
                    min: None,
                    max: None,
                    default: None,
                },
                ParameterSpec {
                    name: "lr".into(),
                    description: None,
                    ty: ParamType::Float,
                    min: None,
                    max: None,
                    default: None,
                },
            ],
        };
        assert!(matches!(
            cfg.validate(),
            Err(DomainError::DuplicateParameter { .. })
        ));
    }

    #[test]
    fn validate_rejects_default_out_of_range() {
        let mut cfg = config();
        cfg.parameters = ParameterSchema {
            params: vec![ParameterSpec {
                name: "epochs".into(),
                description: None,
                ty: ParamType::Int,
                min: Some(1.0),
                max: Some(10.0),
                default: Some(ParamValue::Int(99)),
            }],
        };
        assert!(matches!(
            cfg.validate(),
            Err(DomainError::DefaultOutOfRange { .. })
        ));
    }
}
