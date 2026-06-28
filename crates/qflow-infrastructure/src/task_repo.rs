//! SQLite-адаптер хранилища задач (порт [`TaskRepository`]).
//!
//! Конфигурация раскладывается по нормализованным таблицам (`tasks`,
//! `parameter_specs`, `profiles`, `mounts`, `window_configs`); map/list-поля
//! (`build.args`, `run.env/command/labels`) сохраняются JSON-столбцами, т.к.
//! доменные типы не сериализуемы (serde в домене запрещён). Сериализуемые
//! зеркала живут здесь, в инфраструктуре.

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::TaskRepository;
use qflow_domain::ids::{ProjectId, RepoId, TaskId};
use qflow_domain::parameter::{ParamType, ParamValue, ParameterSchema, ParameterSpec};
use qflow_domain::profile::Mount;
use qflow_domain::task::{BuildSpec, ProfileSpec, RunSpec, Task, TaskConfig, WindowConfig};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqlitePool;
use sqlx::Row;
use std::collections::BTreeMap;

/// Хранилище задач поверх таблиц `tasks`/`parameter_specs`/`profiles`/`mounts`.
pub struct SqliteTaskRepository {
    pool: SqlitePool,
}

impl SqliteTaskRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

// --- Сериализуемые зеркала доменных типов (для JSON-столбцов) ---

#[derive(Serialize, Deserialize)]
struct BuildJson {
    containerfile: Option<String>,
    context: Option<String>,
    args: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct RunJson {
    command: Option<Vec<String>>,
    workdir: Option<String>,
    env: BTreeMap<String, String>,
    labels: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize)]
enum ParamValueJson {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
}

fn build_to_json(b: &BuildSpec) -> String {
    serde_json::to_string(&BuildJson {
        containerfile: b.containerfile.clone(),
        context: b.context.clone(),
        args: b.args.clone(),
    })
    .expect("BuildSpec сериализуется")
}

fn build_from_json(s: &str) -> Result<BuildSpec, AppError> {
    let j: BuildJson = serde_json::from_str(s).map_err(|e| AppError::Port(e.to_string()))?;
    Ok(BuildSpec {
        containerfile: j.containerfile,
        context: j.context,
        args: j.args,
    })
}

fn run_to_json(r: &RunSpec) -> String {
    serde_json::to_string(&RunJson {
        command: r.command.clone(),
        workdir: r.workdir.clone(),
        env: r.env.clone(),
        labels: r.labels.clone(),
    })
    .expect("RunSpec сериализуется")
}

fn run_from_json(s: &str) -> Result<RunSpec, AppError> {
    let j: RunJson = serde_json::from_str(s).map_err(|e| AppError::Port(e.to_string()))?;
    Ok(RunSpec {
        command: j.command,
        workdir: j.workdir,
        env: j.env,
        labels: j.labels,
    })
}

fn param_value_to_json(v: &ParamValue) -> String {
    let j = match v {
        ParamValue::Int(i) => ParamValueJson::Int(*i),
        ParamValue::Float(f) => ParamValueJson::Float(*f),
        ParamValue::Bool(b) => ParamValueJson::Bool(*b),
        ParamValue::String(s) => ParamValueJson::String(s.clone()),
    };
    serde_json::to_string(&j).expect("ParamValue сериализуется")
}

fn param_value_from_json(s: &str) -> Result<ParamValue, AppError> {
    let j: ParamValueJson = serde_json::from_str(s).map_err(|e| AppError::Port(e.to_string()))?;
    Ok(match j {
        ParamValueJson::Int(i) => ParamValue::Int(i),
        ParamValueJson::Float(f) => ParamValue::Float(f),
        ParamValueJson::Bool(b) => ParamValue::Bool(b),
        ParamValueJson::String(s) => ParamValue::String(s),
    })
}

fn param_type_from_str(s: &str) -> Result<ParamType, AppError> {
    match s {
        "int" => Ok(ParamType::Int),
        "float" => Ok(ParamType::Float),
        "bool" => Ok(ParamType::Bool),
        "string" => Ok(ParamType::String),
        other => Err(AppError::Port(format!(
            "неизвестный тип параметра '{other}'"
        ))),
    }
}

#[async_trait]
impl TaskRepository for SqliteTaskRepository {
    async fn create(
        &self,
        project: ProjectId,
        repo: RepoId,
        commit: &str,
        config_path: &str,
        config: &TaskConfig,
    ) -> Result<Task, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        let task_id = match sqlx::query(
            "INSERT INTO tasks (project_id, name, description, repo_id, commit_hash, config_path, build_json, run_json)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(project.value())
        .bind(&config.name)
        .bind(&config.description)
        .bind(repo.value())
        .bind(commit)
        .bind(config_path)
        .bind(build_to_json(&config.build))
        .bind(run_to_json(&config.run))
        .fetch_one(&mut *tx)
        .await
        {
            Ok(row) => row.get::<i64, _>("id"),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                return Err(AppError::Conflict(format!(
                    "задача '{}' уже существует в проекте",
                    config.name
                )));
            }
            Err(e) => return Err(AppError::Port(e.to_string())),
        };

        for spec in &config.parameters.params {
            sqlx::query(
                "INSERT INTO parameter_specs (task_id, name, description, ptype, min_value, max_value, default_json)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(task_id)
            .bind(&spec.name)
            .bind(&spec.description)
            .bind(spec.ty.as_str())
            .bind(spec.min)
            .bind(spec.max)
            .bind(spec.default.as_ref().map(param_value_to_json))
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        }

        for profile in &config.profiles {
            let profile_id = sqlx::query(
                "INSERT INTO profiles (task_id, name, build_json, run_json) VALUES (?, ?, ?, ?) RETURNING id",
            )
            .bind(task_id)
            .bind(&profile.name)
            .bind(build_to_json(&profile.build))
            .bind(run_to_json(&profile.run))
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?
            .get::<i64, _>("id");

            for mount in &profile.mounts {
                sqlx::query("INSERT INTO mounts (profile_id, source, target) VALUES (?, ?, ?)")
                    .bind(profile_id)
                    .bind(&mount.source)
                    .bind(&mount.target)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| AppError::Port(e.to_string()))?;
            }
        }

        if let Some(window) = &config.window {
            sqlx::query("INSERT INTO window_configs (task_id, url, element) VALUES (?, ?, ?)")
                .bind(task_id)
                .bind(&window.url)
                .bind(&window.element)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        Ok(Task {
            id: TaskId::new(task_id),
            project_id: project,
            repo_id: repo,
            commit: commit.to_string(),
            config_path: config_path.to_string(),
            config: config.clone(),
        })
    }

    async fn update(
        &self,
        id: TaskId,
        commit: &str,
        config: &TaskConfig,
    ) -> Result<Task, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        let updated = sqlx::query(
            "UPDATE tasks SET name = ?, description = ?, commit_hash = ?, build_json = ?, run_json = ?
             WHERE id = ?",
        )
        .bind(&config.name)
        .bind(&config.description)
        .bind(commit)
        .bind(build_to_json(&config.build))
        .bind(run_to_json(&config.run))
        .bind(id.value())
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        if updated.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("задача {}", id.value())));
        }

        for table in ["parameter_specs", "profiles", "window_configs"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE task_id = ?"))
                .bind(id.value())
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        }

        for spec in &config.parameters.params {
            sqlx::query(
                "INSERT INTO parameter_specs (task_id, name, description, ptype, min_value, max_value, default_json)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(id.value())
            .bind(&spec.name)
            .bind(&spec.description)
            .bind(spec.ty.as_str())
            .bind(spec.min)
            .bind(spec.max)
            .bind(spec.default.as_ref().map(param_value_to_json))
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        }

        for profile in &config.profiles {
            let profile_id = sqlx::query(
                "INSERT INTO profiles (task_id, name, build_json, run_json) VALUES (?, ?, ?, ?) RETURNING id",
            )
            .bind(id.value())
            .bind(&profile.name)
            .bind(build_to_json(&profile.build))
            .bind(run_to_json(&profile.run))
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?
            .get::<i64, _>("id");

            for mount in &profile.mounts {
                sqlx::query("INSERT INTO mounts (profile_id, source, target) VALUES (?, ?, ?)")
                    .bind(profile_id)
                    .bind(&mount.source)
                    .bind(&mount.target)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| AppError::Port(e.to_string()))?;
            }
        }

        if let Some(window) = &config.window {
            sqlx::query("INSERT INTO window_configs (task_id, url, element) VALUES (?, ?, ?)")
                .bind(id.value())
                .bind(&window.url)
                .bind(&window.element)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;

        self.find(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("задача {}", id.value())))
    }

    async fn find(&self, id: TaskId) -> Result<Option<Task>, AppError> {
        let row = sqlx::query(
            "SELECT id, project_id, name, description, repo_id, commit_hash, config_path, build_json, run_json
             FROM tasks WHERE id = ?",
        )
        .bind(id.value())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        match row {
            Some(row) => Ok(Some(self.load_task(row).await?)),
            None => Ok(None),
        }
    }

    async fn list_by_project(&self, project: ProjectId) -> Result<Vec<Task>, AppError> {
        let rows = sqlx::query(
            "SELECT id, project_id, name, description, repo_id, commit_hash, config_path, build_json, run_json
             FROM tasks WHERE project_id = ? ORDER BY id",
        )
        .bind(project.value())
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        let mut tasks = Vec::with_capacity(rows.len());
        for row in rows {
            tasks.push(self.load_task(row).await?);
        }
        Ok(tasks)
    }

    async fn list_by_repo(&self, repo: RepoId) -> Result<Vec<Task>, AppError> {
        let rows = sqlx::query(
            "SELECT id, project_id, name, description, repo_id, commit_hash, config_path, build_json, run_json
             FROM tasks WHERE repo_id = ? ORDER BY id",
        )
        .bind(repo.value())
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        let mut tasks = Vec::with_capacity(rows.len());
        for row in rows {
            tasks.push(self.load_task(row).await?);
        }
        Ok(tasks)
    }

    async fn delete(&self, id: TaskId) -> Result<bool, AppError> {
        // Параметры/профили/окно каскадно удаляются по FK ON DELETE CASCADE.
        let res = sqlx::query("DELETE FROM tasks WHERE id = ?")
            .bind(id.value())
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }
}

impl SqliteTaskRepository {
    /// Восстанавливает доменную [`Task`] из строки `tasks` (догружая дочерние строки).
    async fn load_task(&self, row: sqlx::sqlite::SqliteRow) -> Result<Task, AppError> {
        let task_id = row.get::<i64, _>("id");

        let param_rows = sqlx::query(
            "SELECT name, description, ptype, min_value, max_value, default_json
             FROM parameter_specs WHERE task_id = ? ORDER BY id",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        let mut params = Vec::with_capacity(param_rows.len());
        for p in param_rows {
            let default = match p.get::<Option<String>, _>("default_json") {
                Some(s) => Some(param_value_from_json(&s)?),
                None => None,
            };
            params.push(ParameterSpec {
                name: p.get::<String, _>("name"),
                description: p.get::<Option<String>, _>("description"),
                ty: param_type_from_str(&p.get::<String, _>("ptype"))?,
                min: p.get::<Option<f64>, _>("min_value"),
                max: p.get::<Option<f64>, _>("max_value"),
                default,
            });
        }

        let profile_rows = sqlx::query(
            "SELECT id, name, build_json, run_json FROM profiles WHERE task_id = ? ORDER BY id",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AppError::Port(e.to_string()))?;
        let mut profiles = Vec::with_capacity(profile_rows.len());
        for pr in profile_rows {
            let profile_id = pr.get::<i64, _>("id");
            let mount_rows =
                sqlx::query("SELECT source, target FROM mounts WHERE profile_id = ? ORDER BY id")
                    .bind(profile_id)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(|e| AppError::Port(e.to_string()))?;
            let mounts = mount_rows
                .into_iter()
                .map(|m| Mount {
                    source: m.get::<String, _>("source"),
                    target: m.get::<String, _>("target"),
                })
                .collect();
            profiles.push(ProfileSpec {
                name: pr.get::<String, _>("name"),
                build: build_from_json(&pr.get::<String, _>("build_json"))?,
                run: run_from_json(&pr.get::<String, _>("run_json"))?,
                mounts,
            });
        }

        let window = sqlx::query("SELECT url, element FROM window_configs WHERE task_id = ?")
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AppError::Port(e.to_string()))?
            .map(|w| WindowConfig {
                url: w.get::<String, _>("url"),
                element: w.get::<String, _>("element"),
            });

        let config = TaskConfig {
            name: row.get::<String, _>("name"),
            description: row.get::<Option<String>, _>("description"),
            build: build_from_json(&row.get::<String, _>("build_json"))?,
            run: run_from_json(&row.get::<String, _>("run_json"))?,
            parameters: ParameterSchema { params },
            profiles,
            window,
        };

        Ok(Task {
            id: TaskId::new(task_id),
            project_id: ProjectId::new(row.get::<i64, _>("project_id")),
            repo_id: RepoId::new(row.get::<i64, _>("repo_id")),
            commit: row.get::<String, _>("commit_hash"),
            config_path: row.get::<String, _>("config_path"),
            config,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    async fn repo() -> (SqliteTaskRepository, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}/test.db", dir.path().display());
        let pool = db::connect(&url).await.unwrap();
        // Нужен проект (FK). Заводим один.
        sqlx::query("INSERT INTO projects (name) VALUES ('p')")
            .execute(&pool)
            .await
            .unwrap();
        (SqliteTaskRepository::new(pool), dir)
    }

    fn sample_config() -> TaskConfig {
        let mut args = BTreeMap::new();
        args.insert("BASE".to_string(), "py".to_string());
        let mut env = BTreeMap::new();
        env.insert("LOG".to_string(), "debug".to_string());
        TaskConfig {
            name: "strategies/train".into(),
            description: Some("d".into()),
            build: BuildSpec {
                containerfile: Some("./Containerfile".into()),
                context: Some(".".into()),
                args,
            },
            run: RunSpec {
                command: Some(vec!["python".into()]),
                workdir: Some("/app".into()),
                env,
                labels: Some(vec!["cpu".into()]),
            },
            parameters: ParameterSchema {
                params: vec![ParameterSpec {
                    name: "epochs".into(),
                    description: None,
                    ty: ParamType::Int,
                    min: Some(1.0),
                    max: Some(100.0),
                    default: Some(ParamValue::Int(50)),
                }],
            },
            profiles: vec![ProfileSpec {
                name: "dev".into(),
                build: BuildSpec::default(),
                run: RunSpec::default(),
                mounts: vec![Mount {
                    source: ".".into(),
                    target: "/app".into(),
                }],
            }],
            window: Some(WindowConfig {
                url: "./w.js".into(),
                element: "x-win".into(),
            }),
        }
    }

    #[tokio::test]
    async fn create_then_find_round_trip() {
        let (repo, _dir) = repo().await;
        let cfg = sample_config();
        let created = repo
            .create(ProjectId::new(1), RepoId::new(2), "c0", "qflow.yaml", &cfg)
            .await
            .unwrap();
        let found = repo.find(created.id).await.unwrap().unwrap();
        assert_eq!(found, created);
        // Полная конфигурация восстановилась.
        assert_eq!(found.config, cfg);
    }

    #[tokio::test]
    async fn duplicate_name_in_project_conflicts() {
        let (repo, _dir) = repo().await;
        let cfg = sample_config();
        repo.create(ProjectId::new(1), RepoId::new(2), "c0", "qflow.yaml", &cfg)
            .await
            .unwrap();
        let err = repo
            .create(ProjectId::new(1), RepoId::new(2), "c1", "qflow.yaml", &cfg)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[tokio::test]
    async fn lists_tasks_of_project() {
        let (repo, _dir) = repo().await;
        let mut cfg = sample_config();
        repo.create(ProjectId::new(1), RepoId::new(2), "c0", "qflow.yaml", &cfg)
            .await
            .unwrap();
        cfg.name = "strategies/eval".into();
        repo.create(ProjectId::new(1), RepoId::new(2), "c0", "qflow.yaml", &cfg)
            .await
            .unwrap();
        let all = repo.list_by_project(ProjectId::new(1)).await.unwrap();
        assert_eq!(all.len(), 2);
    }

    #[tokio::test]
    async fn find_missing_returns_none() {
        let (repo, _dir) = repo().await;
        assert!(repo.find(TaskId::new(99)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn delete_removes_task_and_cascades_config() {
        let (repo, _dir) = repo().await;
        let created = repo
            .create(
                ProjectId::new(1),
                RepoId::new(2),
                "c0",
                "qflow.yaml",
                &sample_config(),
            )
            .await
            .unwrap();
        assert!(repo.delete(created.id).await.unwrap());
        assert!(repo.find(created.id).await.unwrap().is_none());
        assert!(!repo.delete(created.id).await.unwrap());
    }

    #[tokio::test]
    async fn update_replaces_config_and_commit() {
        let (repo, _dir) = repo().await;
        let cfg = sample_config();
        let created = repo
            .create(ProjectId::new(1), RepoId::new(2), "c0", "qflow.yaml", &cfg)
            .await
            .unwrap();

        let mut new_cfg = cfg.clone();
        new_cfg.name = "strategies/train2".into();
        new_cfg.description = Some("updated".into());
        new_cfg.parameters.params[0].default = Some(ParamValue::Int(75));
        new_cfg.profiles.push(ProfileSpec {
            name: "release".into(),
            build: BuildSpec::default(),
            run: RunSpec::default(),
            mounts: vec![],
        });
        new_cfg.window = Some(WindowConfig {
            url: "./w2.js".into(),
            element: "x-win-2".into(),
        });

        let updated = repo.update(created.id, "c1", &new_cfg).await.unwrap();
        assert_eq!(updated.commit, "c1");
        assert_eq!(updated.config, new_cfg);
        // config_path не меняется через update.
        assert_eq!(updated.config_path, "qflow.yaml");

        let found = repo.find(created.id).await.unwrap().unwrap();
        assert_eq!(found, updated);
    }
}
