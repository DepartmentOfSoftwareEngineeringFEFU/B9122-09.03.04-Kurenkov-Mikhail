//! Адаптер OCI-реестра образов через shell-out к `podman` (порт [`ImageRegistry`]).
//!
//! Для прототипа реестр — стандартный `docker.io/library/registry:2`, поднимаемый
//! рядом. `push`/`pull`/`exists` делегируются podman; замена на skopeo/REST видна
//! только этому адаптеру.

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::ImageRegistry;
use tokio::process::Command;

/// Podman-адаптер OCI-реестра.
#[derive(Debug, Default, Clone)]
pub struct OciRegistry {
    binary: String,
}

impl OciRegistry {
    pub fn new() -> Self {
        Self {
            binary: "podman".to_string(),
        }
    }

    pub fn with_binary(binary: impl Into<String>) -> Self {
        Self {
            binary: binary.into(),
        }
    }

    async fn run(&self, args: &[&str]) -> Result<std::process::Output, AppError> {
        Command::new(&self.binary)
            .args(args)
            .output()
            .await
            .map_err(|e| AppError::Port(format!("запуск podman {}: {e}", args.join(" "))))
    }
}

#[async_trait]
impl ImageRegistry for OciRegistry {
    async fn push(&self, image_ref: &str) -> Result<(), AppError> {
        // `--tls-verify=false`: прототипный реестр (`registry:2` на localhost) —
        // по plain HTTP; без флага podman требовал бы TLS и push падал бы.
        let out = self.run(&["push", "--tls-verify=false", image_ref]).await?;
        if out.status.success() {
            Ok(())
        } else {
            Err(AppError::Port(format!(
                "podman push {image_ref}: {}",
                String::from_utf8_lossy(&out.stderr)
            )))
        }
    }

    async fn pull(&self, image_ref: &str) -> Result<(), AppError> {
        let out = self.run(&["pull", "--tls-verify=false", image_ref]).await?;
        if out.status.success() {
            Ok(())
        } else {
            Err(AppError::Port(format!(
                "podman pull {image_ref}: {}",
                String::from_utf8_lossy(&out.stderr)
            )))
        }
    }

    async fn exists(&self, image_ref: &str) -> Result<bool, AppError> {
        let out = self.run(&["image", "exists", image_ref]).await?;
        Ok(out.status.success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Создаёт фейковый `podman`, который пишет свои аргументы в `args.txt`.
    fn fake_podman(dir: &std::path::Path) -> String {
        let bin = dir.join("podman");
        let args = dir.join("args.txt");
        std::fs::write(
            &bin,
            format!("#!/bin/sh\necho \"$@\" >> {}\nexit 0\n", args.display()),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn push_and_pull_disable_tls_for_local_registry() {
        let dir = tempfile::tempdir().unwrap();
        let reg = OciRegistry::with_binary(fake_podman(dir.path()));

        reg.push("localhost:5000/qflow/7/release:abc")
            .await
            .unwrap();
        reg.pull("localhost:5000/qflow/7/release:abc")
            .await
            .unwrap();

        let recorded = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
        assert!(
            recorded.contains("push --tls-verify=false localhost:5000/qflow/7/release:abc"),
            "push без --tls-verify=false: {recorded}"
        );
        assert!(
            recorded.contains("pull --tls-verify=false localhost:5000/qflow/7/release:abc"),
            "pull без --tls-verify=false: {recorded}"
        );
    }
}
