//! E2E: реальный git-репозиторий + реальная WS-сессия. Проверяет, что
//! `CliRepoGateway` получает содержимое через подключённый CLI-сеанс.

use qflow_application::ports::RepoGateway;
use qflow_client::git::SystemGit;
use qflow_client::session::run_session;
use qflow_client::Client;
use qflow_domain::ids::RepoId;
use qflow_infrastructure::{
    db, Argon2PasswordHasher, BroadcastPublisher, BusRegistry, CliRepoGateway, FsBlobStore,
    JwtTokenService, SessionRegistry, Sha256Hasher, SqliteArtifactRepository,
    SqliteImageRepository, SqliteJobQueue, SqliteNodeRegistry, SqliteProjectRepository,
    SqliteRepoRepository, SqliteRunRepository, SqliteTaskRepository, SqliteTokenDenylist,
    SqliteUserRepository, SystemClock,
};
use qflow_server::{router, AppState};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

fn git(dir: &Path, args: &[&str]) -> std::process::Output {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git доступен");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// Создаёт временный git-репозиторий с файлом `qflow.yaml`, возвращает (dir, commit).
fn make_repo() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    git(p, &["init", "-q"]);
    git(p, &["config", "user.email", "t@e"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::write(p.join("qflow.yaml"), "name: demo\n").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "init"]);
    let commit = String::from_utf8(git(p, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_string();
    (dir, commit)
}

async fn spawn_server() -> (String, Arc<SessionRegistry>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}/test.db", dir.path().display());
    let pool = db::connect(&url).await.unwrap();

    let users = Arc::new(SqliteUserRepository::new(pool.clone()));
    let denylist = Arc::new(SqliteTokenDenylist::new(pool.clone()));
    let projects = Arc::new(SqliteProjectRepository::new(pool.clone()));
    let repos = Arc::new(SqliteRepoRepository::new(pool.clone()));
    let tasks = Arc::new(SqliteTaskRepository::new(pool.clone()));
    let artifacts = Arc::new(SqliteArtifactRepository::new(pool.clone()));
    let images = Arc::new(SqliteImageRepository::new(pool.clone()));
    let runs = Arc::new(SqliteRunRepository::new(pool.clone()));
    let jobs = Arc::new(SqliteJobQueue::new(pool.clone()));
    let nodes = Arc::new(SqliteNodeRegistry::new(pool.clone()));
    let content_hasher = Arc::new(Sha256Hasher);
    let clock = Arc::new(SystemClock);
    let blobs = Arc::new(FsBlobStore::new(
        dir.path().join("blobs"),
        Arc::new(Sha256Hasher),
    ));
    let registry = Arc::new(SessionRegistry::default());
    let gateway = Arc::new(CliRepoGateway::new(registry.clone()));
    let hasher = Arc::new(Argon2PasswordHasher);
    let tokens = Arc::new(JwtTokenService::new(
        b"repo-e2e-secret",
        Duration::from_secs(3600),
        Arc::new(SystemClock),
    ));
    let state = AppState::new(
        users,
        hasher,
        tokens,
        denylist,
        projects,
        repos,
        tasks,
        gateway,
        artifacts,
        blobs,
        images,
        runs,
        jobs,
        nodes,
        content_hasher,
        clock,
        registry.clone(),
        Arc::new(BroadcastPublisher::new()),
        Arc::new(BusRegistry::default()),
        String::new(),
        String::new(),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    (format!("http://{addr}"), registry, dir)
}

#[tokio::test]
async fn gateway_reads_file_through_live_session() {
    let (repo_dir, commit) = make_repo();
    let repo_path = repo_dir.path().to_path_buf();
    let (base_url, registry, _db) = spawn_server().await;

    // Сервер-сторона гейтвея поверх того же реестра, что и WS-обработчик.
    let gateway = CliRepoGateway::new(registry.clone());

    // Регистрируем пользователя и репозиторий.
    let client = Client::new(base_url.clone());
    client.register("alice", "secret").await.unwrap();
    let token = client.login("alice", "secret").await.unwrap();
    let client = client.with_token(token.clone());
    let repo = client
        .register_repo("demo", repo_path.to_str().unwrap(), &commit)
        .await
        .unwrap();
    let repo_id = RepoId::new(repo.id);

    // Поднимаем CLI-сессию в фоне.
    let ws_url = format!(
        "ws://{}/repos/{}/session",
        base_url.strip_prefix("http://").unwrap(),
        repo.id
    );
    let session = tokio::spawn(async move {
        let watch_root = repo_path.clone();
        let git = SystemGit::new(repo_path);
        run_session(&ws_url, &token, &git, Vec::new(), &watch_root).await
    });

    // Ждём регистрации сессии в реестре.
    for _ in 0..50 {
        if registry.get(repo.id).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        registry.get(repo.id).is_some(),
        "сессия не зарегистрировалась"
    );

    // Запросы сервера к CLI через гейтвей.
    let content = gateway
        .file_in_workdir(repo_id, "qflow.yaml")
        .await
        .unwrap();
    assert_eq!(content.as_deref(), Some("name: demo\n"));

    assert!(!gateway.has_uncommitted_changes(repo_id).await.unwrap());

    let commits = gateway.list_commits(repo_id).await.unwrap();
    assert_eq!(commits, vec![commit.clone()]);

    // Отсутствующий файл → None.
    assert_eq!(
        gateway.file_in_workdir(repo_id, "nope.txt").await.unwrap(),
        None
    );

    // Правка без коммита видна сразу: workdir — источник истины.
    std::fs::write(repo_dir.path().join("qflow.yaml"), "name: demo-edited\n").unwrap();
    let content = gateway
        .file_in_workdir(repo_id, "qflow.yaml")
        .await
        .unwrap();
    assert_eq!(content.as_deref(), Some("name: demo-edited\n"));
    assert!(gateway.has_uncommitted_changes(repo_id).await.unwrap());

    // Дерево рабочего каталога содержит и новый незакоммиченный файл.
    std::fs::write(repo_dir.path().join("train.py"), "print(1)\n").unwrap();
    let tree = gateway.tree_in_workdir(repo_id).await.unwrap();
    let mut paths: Vec<&str> = tree.iter().map(|(p, _)| p.as_str()).collect();
    paths.sort();
    assert_eq!(paths, vec!["qflow.yaml", "train.py"]);

    session.abort();
}
