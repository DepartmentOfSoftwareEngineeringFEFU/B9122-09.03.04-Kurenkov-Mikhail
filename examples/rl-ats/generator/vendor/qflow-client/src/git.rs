//! Доступ к локальному git-репозиторию (shell-out) и формирование ответов на
//! сервер-инициируемые запросы сессии.

use anyhow::{bail, Context};
use qflow_api_types::{GatewayOp, GatewayResult};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Абстракция чтения git и рабочего дерева (для тестируемости логики ответов).
pub trait Git: Send + Sync {
    fn current_commit(&self) -> anyhow::Result<String>;
    /// Содержимое файла рабочего дерева; `None`, если файла нет.
    fn file_in_workdir(&self, path: &str) -> anyhow::Result<Option<String>>;
    fn has_uncommitted_changes(&self) -> anyhow::Result<bool>;
    /// Список коммитов (от свежего к старому).
    fn list_commits(&self) -> anyhow::Result<Vec<String>>;
    /// Всё рабочее дерево (tracked + untracked, без игнорируемых):
    /// пары (относительный путь, содержимое в байтах).
    fn tree_in_workdir(&self) -> anyhow::Result<Vec<(String, Vec<u8>)>>;
}

/// Реализация через системный `git` (shell-out).
pub struct SystemGit {
    root: PathBuf,
}

impl SystemGit {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn run(&self, args: &[&str]) -> anyhow::Result<std::process::Output> {
        Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .with_context(|| format!("запуск git {args:?}"))
    }
}

fn stdout_string(output: std::process::Output) -> anyhow::Result<String> {
    if !output.status.success() {
        bail!(
            "git завершился с ошибкой: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8(output.stdout)?)
}

impl Git for SystemGit {
    fn current_commit(&self) -> anyhow::Result<String> {
        Ok(stdout_string(self.run(&["rev-parse", "HEAD"])?)?
            .trim()
            .to_string())
    }

    fn file_in_workdir(&self, path: &str) -> anyhow::Result<Option<String>> {
        let full = self.root.join(path);
        match std::fs::read_to_string(&full) {
            Ok(content) => Ok(Some(content)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("чтение {}", full.display())),
        }
    }

    fn has_uncommitted_changes(&self) -> anyhow::Result<bool> {
        let out = stdout_string(self.run(&["status", "--porcelain"])?)?;
        Ok(!out.trim().is_empty())
    }

    fn list_commits(&self) -> anyhow::Result<Vec<String>> {
        let out = stdout_string(self.run(&["rev-list", "HEAD"])?)?;
        Ok(out.lines().map(|l| l.trim().to_string()).collect())
    }

    fn tree_in_workdir(&self) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
        // Файлы рабочего дерева: tracked + untracked, .gitignore уважается
        // (NUL-разделитель — безопасно для пробелов).
        let listing = self.run(&[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])?;
        let listing = if listing.status.success() {
            listing.stdout
        } else {
            bail!(
                "git ls-files: {}",
                String::from_utf8_lossy(&listing.stderr).trim()
            );
        };
        let paths = listing
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned());

        let mut files = Vec::new();
        for path in paths {
            match std::fs::read(self.root.join(&path)) {
                Ok(bytes) => files.push((path, bytes)),
                // Удалён с диска, но ещё tracked — не входит в дерево.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("чтение {path}")),
            }
        }
        Ok(files)
    }
}

/// Возвращает корень репозитория для заданного пути (через `git rev-parse`).
pub fn repo_root(path: &Path) -> anyhow::Result<PathBuf> {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .context("git rev-parse --show-toplevel")?;
    Ok(PathBuf::from(stdout_string(output)?.trim()))
}

/// Формирует ответ на операцию, запрошенную сервером.
pub fn answer(op: &GatewayOp, git: &dyn Git) -> GatewayResult {
    let result = match op {
        GatewayOp::FileInWorkdir { path } => git
            .file_in_workdir(path)
            .map(|content| GatewayResult::File { content }),
        GatewayOp::HasUncommittedChanges => git
            .has_uncommitted_changes()
            .map(|dirty| GatewayResult::Dirty { dirty }),
        GatewayOp::ListCommits => git
            .list_commits()
            .map(|commits| GatewayResult::Commits { commits }),
        GatewayOp::TreeInWorkdir => git
            .tree_in_workdir()
            .map(|files| GatewayResult::Tree { files }),
    };
    result.unwrap_or_else(|e| GatewayResult::Error {
        message: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeGit;
    impl Git for FakeGit {
        fn current_commit(&self) -> anyhow::Result<String> {
            Ok("c1".into())
        }
        fn file_in_workdir(&self, path: &str) -> anyhow::Result<Option<String>> {
            if path == "missing" {
                Ok(None)
            } else {
                Ok(Some(format!("body:{path}")))
            }
        }
        fn has_uncommitted_changes(&self) -> anyhow::Result<bool> {
            Ok(true)
        }
        fn list_commits(&self) -> anyhow::Result<Vec<String>> {
            Ok(vec!["c1".into(), "c0".into()])
        }
        fn tree_in_workdir(&self) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
            Ok(vec![
                ("Containerfile".into(), b"FROM busybox".to_vec()),
                ("train.py".into(), b"print(1)".to_vec()),
            ])
        }
    }

    #[test]
    fn answers_file() {
        let r = answer(
            &GatewayOp::FileInWorkdir {
                path: "qflow.yaml".into(),
            },
            &FakeGit,
        );
        assert_eq!(
            r,
            GatewayResult::File {
                content: Some("body:qflow.yaml".into())
            }
        );
    }

    #[test]
    fn answers_missing_file_as_none() {
        let r = answer(
            &GatewayOp::FileInWorkdir {
                path: "missing".into(),
            },
            &FakeGit,
        );
        assert_eq!(r, GatewayResult::File { content: None });
    }

    #[test]
    fn answers_dirty_and_commits() {
        assert_eq!(
            answer(&GatewayOp::HasUncommittedChanges, &FakeGit),
            GatewayResult::Dirty { dirty: true }
        );
        assert_eq!(
            answer(&GatewayOp::ListCommits, &FakeGit),
            GatewayResult::Commits {
                commits: vec!["c1".into(), "c0".into()]
            }
        );
    }

    #[test]
    fn answers_tree_with_all_files() {
        let r = answer(&GatewayOp::TreeInWorkdir, &FakeGit);
        assert_eq!(
            r,
            GatewayResult::Tree {
                files: vec![
                    ("Containerfile".into(), b"FROM busybox".to_vec()),
                    ("train.py".into(), b"print(1)".to_vec()),
                ]
            }
        );
    }
}
