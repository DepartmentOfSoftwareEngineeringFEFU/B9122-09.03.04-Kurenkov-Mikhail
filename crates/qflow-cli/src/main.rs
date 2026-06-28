//! Единый бинарь `qflow`.

use anyhow::Context;
use clap::{Parser, Subcommand};
use qflow_client::git::{repo_root, Git, SystemGit};
use qflow_client::session::run_session_reconnecting;
use qflow_client::Client;
use qflow_server::ServerConfig;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "qflow",
    about = "Платформа qflow: управление жизненным циклом адаптивных АТС"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Аутентификация и сохранение токена в конфиг.
    Login {
        #[arg(long, default_value = "http://127.0.0.1:8080")]
        server: String,
        /// Имя пользователя (иначе будет запрошено интерактивно).
        #[arg(long)]
        username: Option<String>,
    },
    /// Подключение локального git-репозитория и постоянная WS-сессия.
    Repo {
        #[command(subcommand)]
        action: RepoAction,
    },
    /// Операции с артефактами.
    Artifact {
        #[command(subcommand)]
        action: ArtifactAction,
    },
    /// Запуск управляющего сервера (control plane).
    Serve {
        #[arg(long, default_value = "127.0.0.1:8080")]
        listen: String,
        #[arg(long, default_value = "sqlite:qflow.db")]
        database_url: String,
        /// Каталог контентно-адресуемого хранилища (blob'ы).
        #[arg(long, default_value = "./blobs")]
        blob_dir: String,
        /// Корень каталогов вывода запусков: `{run_files_dir}/{run_uuid}` монтируется
        /// в контейнер (env `QFLOW_RUN_DIR`) и раздаётся `GET /runs/{id}/file/{path}`.
        #[arg(long, default_value = "./runs")]
        run_files_dir: String,
        #[arg(long, env = "QFLOW_JWT_SECRET", default_value = "dev-secret-change-me")]
        jwt_secret: String,
        #[arg(long, default_value_t = 86_400)]
        token_ttl_secs: u64,
        /// Хост OCI-реестра для ссылок образов (push/pull узла). Для прототипа —
        /// локальный реестр `registry:2` на этом адресе.
        #[arg(long, default_value = "localhost:5000")]
        registry: String,
    },
    /// Запуск агента узла исполнения (data plane).
    Node {
        #[arg(long, default_value = "http://127.0.0.1:8080")]
        server: String,
        /// Имя узла.
        #[arg(long, default_value = "node")]
        name: String,
        /// Метки узла (повторяемый флаг): какие задания он исполняет.
        #[arg(long)]
        labels: Vec<String>,
        /// Период опроса очереди (сек) при отсутствии заданий.
        #[arg(long, default_value_t = 2)]
        poll_secs: u64,
    },
}

#[derive(Subcommand)]
enum RepoAction {
    /// Зарегистрировать репозиторий и держать сессию (содержимое по запросу).
    Connect {
        /// Путь к локальному git-репозиторию.
        path: PathBuf,
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "http://127.0.0.1:8080")]
        server: String,
    },
}

#[derive(Subcommand)]
enum ArtifactAction {
    /// Зарегистрировать версию артефакта из локальных файлов (с дедупликацией).
    Push {
        /// Имя проекта.
        project: String,
        /// Имя артефакта (создаётся, если отсутствует).
        artifact: String,
        /// Файлы версии.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        #[arg(long, default_value = "http://127.0.0.1:8080")]
        server: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Login { server, username } => login(&server, username).await,
        Command::Repo {
            action: RepoAction::Connect { path, name, server },
        } => repo_connect(&path, &name, &server).await,
        Command::Artifact {
            action:
                ArtifactAction::Push {
                    project,
                    artifact,
                    paths,
                    server,
                },
        } => artifact_push(&project, &artifact, &paths, &server).await,
        Command::Serve {
            listen,
            database_url,
            blob_dir,
            run_files_dir,
            jwt_secret,
            token_ttl_secs,
            registry,
        } => qflow_server::serve(ServerConfig {
            listen,
            database_url,
            blob_dir,
            run_files_dir,
            jwt_secret,
            token_ttl_secs,
            registry,
            ..Default::default()
        })
        .await
        .context("запуск сервера"),
        Command::Node {
            server,
            name,
            labels,
            poll_secs,
        } => node(&server, name, labels, poll_secs).await,
    }
}

async fn node(
    server: &str,
    name: String,
    labels: Vec<String>,
    poll_secs: u64,
) -> anyhow::Result<()> {
    let token = read_token()?;
    qflow_node::run(qflow_node::NodeConfig {
        server: server.to_string(),
        token,
        node_name: name,
        labels,
        poll_interval: std::time::Duration::from_secs(poll_secs.max(1)),
    })
    .await
    .context("запуск агента узла")
}

async fn login(server: &str, username: Option<String>) -> anyhow::Result<()> {
    let username = match username {
        Some(u) => u,
        None => prompt("Имя пользователя: ")?,
    };
    let password = rpassword::prompt_password("Пароль: ").context("чтение пароля")?;

    let token = Client::new(server)
        .login(&username, &password)
        .await
        .context("вход")?;

    let path = token_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("создание каталога конфигурации")?;
    }
    std::fs::write(&path, &token).context("сохранение токена")?;
    println!("Токен сохранён: {}", path.display());
    Ok(())
}

async fn repo_connect(path: &Path, name: &str, server: &str) -> anyhow::Result<()> {
    let token = read_token()?;
    let root = repo_root(path).context("определение корня git-репозитория")?;
    let root_str = root.to_string_lossy().to_string();
    let commit = SystemGit::new(root.clone())
        .current_commit()
        .context("текущий коммит")?;

    let client = Client::new(server).with_token(&token);
    // `connect` идемпотентен: если репозиторий уже зарегистрирован (повторный
    // запуск), переиспользуем его и просто возобновляем сессию.
    let repo = match client.register_repo(name, &root_str, &commit).await {
        Ok(repo) => {
            println!(
                "Репозиторий '{}' зарегистрирован (id={})",
                repo.name, repo.id
            );
            repo
        }
        Err(_) => {
            let repos = client.list_repos().await.context("список репозиториев")?;
            let repo = repos
                .into_iter()
                .find(|r| r.name == name || r.root_path == root_str)
                .context("репозиторий уже существует, но не найден в списке")?;
            println!("Репозиторий '{}' уже подключён (id={})", repo.name, repo.id);
            repo
        }
    };

    let ws_url = ws_url(server, repo.id);
    println!("Сессия установлена. Ctrl-C для завершения.");
    let watch_root: Arc<std::path::Path> = Arc::from(root.clone());
    let git: Arc<dyn Git> = Arc::new(SystemGit::new(root));
    // Пустой список путей — без ограничения (прототип).
    run_session_reconnecting(&ws_url, &token, git, Vec::new(), watch_root).await;
    Ok(())
}

async fn artifact_push(
    project: &str,
    artifact: &str,
    paths: &[PathBuf],
    server: &str,
) -> anyhow::Result<()> {
    let token = read_token()?;
    let client = Client::new(server).with_token(&token);

    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let bytes = std::fs::read(path).with_context(|| format!("чтение {}", path.display()))?;
        // Имя в манифесте — имя файла (прототип: плоский набор).
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .with_context(|| format!("некорректный путь {}", path.display()))?;
        files.push((name, bytes));
    }

    let (created, artifact_id, version) = client
        .push_artifact(project, artifact, files)
        .await
        .context("регистрация версии артефакта")?;
    if created {
        println!(
            "Зарегистрирована версия {} артефакта id={artifact_id}",
            version.number
        );
    } else {
        println!(
            "Набор файлов не изменился — версия {} артефакта id={artifact_id} (новая не создана)",
            version.number
        );
    }
    // Подсказка для конфигурации окна задачи: путь раздачи ESM-модуля бандла
    // (вставляется в `window.url` файла qflow.yaml, §3.7.5). Печатается только
    // для JS-точек входа версии.
    for path in window_module_paths(&version.entries) {
        println!(
            "  window.url: /artifacts/{artifact_id}/versions/{}/files/{path}",
            version.number
        );
    }
    Ok(())
}

/// Пути JS-модулей версии (`.js`/`.mjs`) — кандидаты на `window.url` бандла окна.
fn window_module_paths(entries: &[qflow_api_types::ManifestEntryDto]) -> Vec<&str> {
    entries
        .iter()
        .map(|e| e.path.as_str())
        .filter(|p| p.ends_with(".js") || p.ends_with(".mjs"))
        .collect()
}

/// `http(s)://host/...` → `ws(s)://host/repos/{id}/session`.
fn ws_url(server: &str, repo_id: i64) -> String {
    let base = server
        .strip_prefix("https://")
        .map(|rest| format!("wss://{rest}"))
        .or_else(|| {
            server
                .strip_prefix("http://")
                .map(|rest| format!("ws://{rest}"))
        })
        .unwrap_or_else(|| server.to_string());
    format!("{}/repos/{repo_id}/session", base.trim_end_matches('/'))
}

/// Читает сохранённый токен сессии.
fn read_token() -> anyhow::Result<String> {
    let path = token_path()?;
    let token = std::fs::read_to_string(&path)
        .with_context(|| format!("чтение токена {} (выполните `qflow login`)", path.display()))?;
    Ok(token.trim().to_string())
}

/// Запрашивает строку из stdin с приглашением.
fn prompt(message: &str) -> anyhow::Result<String> {
    print!("{message}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Путь к файлу токена: `$XDG_CONFIG_HOME/qflow/token` или `$HOME/.config/qflow/token`.
fn token_path() -> anyhow::Result<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("не удалось определить каталог конфигурации (нет HOME/XDG_CONFIG_HOME)")?;
    Ok(token_path_in(&base))
}

/// Чистый помощник: путь к токену внутри заданного каталога конфигурации.
fn token_path_in(config_base: &Path) -> PathBuf {
    config_base.join("qflow").join("token")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_login_with_defaults() {
        let cli = Cli::try_parse_from(["qflow", "login"]).unwrap();
        match cli.command {
            Command::Login { server, username } => {
                assert_eq!(server, "http://127.0.0.1:8080");
                assert!(username.is_none());
            }
            _ => panic!("ожидалась подкоманда login"),
        }
    }

    #[test]
    fn parses_repo_connect() {
        let cli =
            Cli::try_parse_from(["qflow", "repo", "connect", "/code", "--name", "demo"]).unwrap();
        match cli.command {
            Command::Repo {
                action: RepoAction::Connect { path, name, server },
            } => {
                assert_eq!(path, PathBuf::from("/code"));
                assert_eq!(name, "demo");
                assert_eq!(server, "http://127.0.0.1:8080");
            }
            _ => panic!("ожидалась подкоманда repo connect"),
        }
    }

    #[test]
    fn builds_ws_url() {
        assert_eq!(
            ws_url("http://127.0.0.1:8080", 5),
            "ws://127.0.0.1:8080/repos/5/session"
        );
        assert_eq!(ws_url("https://h:9/", 7), "wss://h:9/repos/7/session");
    }

    #[test]
    fn parses_login_with_server_and_username() {
        let cli = Cli::try_parse_from([
            "qflow",
            "login",
            "--server",
            "http://h:9",
            "--username",
            "bob",
        ])
        .unwrap();
        match cli.command {
            Command::Login { server, username } => {
                assert_eq!(server, "http://h:9");
                assert_eq!(username.as_deref(), Some("bob"));
            }
            _ => panic!("ожидалась подкоманда login"),
        }
    }

    #[test]
    fn parses_artifact_push() {
        let cli = Cli::try_parse_from([
            "qflow", "artifact", "push", "proj", "model", "./a.bin", "./b.bin",
        ])
        .unwrap();
        match cli.command {
            Command::Artifact {
                action:
                    ArtifactAction::Push {
                        project,
                        artifact,
                        paths,
                        server,
                    },
            } => {
                assert_eq!(project, "proj");
                assert_eq!(artifact, "model");
                assert_eq!(
                    paths,
                    vec![PathBuf::from("./a.bin"), PathBuf::from("./b.bin")]
                );
                assert_eq!(server, "http://127.0.0.1:8080");
            }
            _ => panic!("ожидалась подкоманда artifact push"),
        }
    }

    #[test]
    fn artifact_push_requires_paths() {
        assert!(Cli::try_parse_from(["qflow", "artifact", "push", "proj", "model"]).is_err());
    }

    #[test]
    fn parses_serve_defaults() {
        let cli = Cli::try_parse_from(["qflow", "serve"]).unwrap();
        match cli.command {
            Command::Serve {
                listen,
                token_ttl_secs,
                registry,
                run_files_dir,
                ..
            } => {
                assert_eq!(listen, "127.0.0.1:8080");
                assert_eq!(token_ttl_secs, 86_400);
                assert_eq!(registry, "localhost:5000");
                assert_eq!(run_files_dir, "./runs");
            }
            _ => panic!("ожидалась подкоманда serve"),
        }
    }

    #[test]
    fn requires_a_subcommand() {
        assert!(Cli::try_parse_from(["qflow"]).is_err());
    }

    #[test]
    fn parses_node_with_labels() {
        let cli = Cli::try_parse_from([
            "qflow", "node", "--name", "gpu1", "--labels", "gpu", "--labels", "cuda",
        ])
        .unwrap();
        match cli.command {
            Command::Node {
                server,
                name,
                labels,
                poll_secs,
            } => {
                assert_eq!(server, "http://127.0.0.1:8080");
                assert_eq!(name, "gpu1");
                assert_eq!(labels, vec!["gpu".to_string(), "cuda".to_string()]);
                assert_eq!(poll_secs, 2);
            }
            _ => panic!("ожидалась подкоманда node"),
        }
    }

    #[test]
    fn window_module_paths_keeps_only_js() {
        let entries = vec![
            qflow_api_types::ManifestEntryDto {
                path: "index.js".into(),
                hash: "h1".into(),
                size: 1,
            },
            qflow_api_types::ManifestEntryDto {
                path: "style.css".into(),
                hash: "h2".into(),
                size: 1,
            },
            qflow_api_types::ManifestEntryDto {
                path: "mod.mjs".into(),
                hash: "h3".into(),
                size: 1,
            },
        ];
        assert_eq!(window_module_paths(&entries), vec!["index.js", "mod.mjs"]);
    }

    #[test]
    fn token_path_layout() {
        let path = token_path_in(Path::new("/cfg"));
        assert_eq!(path, PathBuf::from("/cfg/qflow/token"));
    }

    #[test]
    fn token_path_succeeds_in_normal_env() {
        let path = token_path().expect("HOME or XDG_CONFIG_HOME should be set");
        assert!(path.ends_with("qflow/token"));
    }

    #[test]
    fn ws_url_handles_plain_host() {
        assert_eq!(
            ws_url("127.0.0.1:8080", 3),
            "127.0.0.1:8080/repos/3/session"
        );
    }
}
