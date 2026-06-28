//! Адаптер среды выполнения контейнеров через shell-out к `podman build`
//! (порт [`ContainerRuntime`]).
//!
//! Сборочный контекст из [`BuildRequest`] раскладывается во временную директорию
//! (Containerfile + файлы контекста), затем вызывается `podman build`. stdout/stderr
//! собираются в журнал. Замена на libpod REST API позже видна только этому адаптеру.

use async_trait::async_trait;
use qflow_application::error::AppError;
use qflow_application::ports::{
    BuildOutput, BuildRequest, ContainerRuntime, LogSink, RunOutput, RunRequest,
};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

/// Podman-адаптер сборки образов.
#[derive(Debug, Default, Clone)]
pub struct PodmanRuntime {
    /// Имя бинаря (по умолчанию `podman`).
    binary: String,
}

impl PodmanRuntime {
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
}

#[async_trait]
impl ContainerRuntime for PodmanRuntime {
    async fn build(&self, req: BuildRequest, sink: &dyn LogSink) -> Result<BuildOutput, AppError> {
        let dir = tempfile::tempdir().map_err(|e| AppError::Port(e.to_string()))?;
        let root = dir.path();

        tokio::fs::write(root.join("Containerfile"), req.containerfile.as_bytes())
            .await
            .map_err(|e| AppError::Port(e.to_string()))?;
        for (path, bytes) in &req.context_files {
            let target = root.join(path);
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| AppError::Port(e.to_string()))?;
            }
            tokio::fs::write(&target, bytes)
                .await
                .map_err(|e| AppError::Port(e.to_string()))?;
        }

        let mut cmd = Command::new(&self.binary);
        cmd.arg("build")
            .arg("-f")
            .arg("Containerfile")
            .arg("-t")
            .arg(&req.image_ref);
        for (k, v) in &req.args {
            cmd.arg("--build-arg").arg(format!("{k}={v}"));
        }
        cmd.arg(root);

        let (ok, logs) = self.stream(cmd, sink, "podman build").await?;
        if ok {
            Ok(BuildOutput { logs })
        } else {
            Err(AppError::Port(format!(
                "podman build завершился с ошибкой: {}",
                logs.join("\n")
            )))
        }
    }

    async fn run(&self, req: RunRequest, sink: &dyn LogSink) -> Result<RunOutput, AppError> {
        let mut cmd = Command::new(&self.binary);
        // `--rm`: контейнер удаляется по завершении. `--network=host`: код задачи
        // обращается к SDK платформы по `QFLOW_API` (на хосте) — в прототипе сервер
        // слушает loopback, поэтому контейнер делит сеть с хостом.
        cmd.arg("run")
            .arg("--rm")
            .arg("--network=host")
            .arg("--name")
            .arg(&req.container_name);
        if let Some(workdir) = &req.workdir {
            cmd.arg("-w").arg(workdir);
        }
        for (k, v) in &req.env {
            cmd.arg("-e").arg(format!("{k}={v}"));
        }
        for (source, target) in &req.mounts {
            cmd.arg("-v").arg(format!("{source}:{target}"));
        }
        cmd.arg(&req.image_ref);
        if let Some(command) = &req.command {
            cmd.args(command);
        }

        let (success, logs) = self.stream(cmd, sink, "podman run").await?;
        Ok(RunOutput { success, logs })
    }

    async fn stop(&self, container_name: &str) -> Result<(), AppError> {
        self.control("stop", container_name).await
    }

    async fn pause(&self, container_name: &str) -> Result<(), AppError> {
        self.control("pause", container_name).await
    }

    async fn resume(&self, container_name: &str) -> Result<(), AppError> {
        self.control("unpause", container_name).await
    }
}

impl PodmanRuntime {
    /// Запускает команду, построчно отдавая stdout затем stderr в `sink` по мере
    /// чтения; возвращает `(успех, полный_журнал)`. Чтение последовательное —
    /// для прототипа этого достаточно (объём вывода скромный).
    async fn stream(
        &self,
        mut cmd: Command,
        sink: &dyn LogSink,
        what: &str,
    ) -> Result<(bool, Vec<String>), AppError> {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::Port(format!("запуск {what}: {e}")))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let mut logs: Vec<String> = Vec::new();
        if let Some(out) = stdout {
            let mut lines = BufReader::new(out).lines();
            while let Some(l) = lines
                .next_line()
                .await
                .map_err(|e| AppError::Port(e.to_string()))?
            {
                sink.line(&l);
                logs.push(l);
            }
        }
        if let Some(err) = stderr {
            let mut lines = BufReader::new(err).lines();
            while let Some(l) = lines
                .next_line()
                .await
                .map_err(|e| AppError::Port(e.to_string()))?
            {
                sink.line(&l);
                logs.push(l);
            }
        }

        let status = child
            .wait()
            .await
            .map_err(|e| AppError::Port(format!("ожидание {what}: {e}")))?;
        Ok((status.success(), logs))
    }

    /// Выполняет управляющую команду над контейнером (`stop`/`pause`/`unpause`).
    async fn control(&self, action: &str, container_name: &str) -> Result<(), AppError> {
        let output = Command::new(&self.binary)
            .arg(action)
            .arg(container_name)
            .output()
            .await
            .map_err(|e| AppError::Port(format!("запуск podman {action}: {e}")))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(AppError::Port(format!(
                "podman {action} завершился с ошибкой: {}",
                String::from_utf8_lossy(&output.stderr)
            )))
        }
    }
}

#[cfg(test)]
mod arg_tests {
    use super::*;
    use qflow_application::ports::NullSink;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Mutex;

    /// Фейковый `podman`, пишущий аргументы в `args.txt` (без реального podman).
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
    async fn run_shares_host_network_and_autoremoves() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = PodmanRuntime::with_binary(fake_podman(dir.path()));
        let req = RunRequest {
            image_ref: "localhost:5000/qflow/7/release:abc".into(),
            command: Some(vec!["python".into(), "train.py".into()]),
            workdir: Some("/app".into()),
            env: BTreeMap::new(),
            mounts: vec![],
            container_name: "qflow-run-9".into(),
        };
        let out = runtime.run(req, &NullSink).await.unwrap();
        assert!(out.success);

        let recorded = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
        assert!(
            recorded.contains("--network=host"),
            "нет host-сети: {recorded}"
        );
        assert!(recorded.contains("--rm"), "нет --rm: {recorded}");
    }

    /// Приёмник, копящий полученные строки (для проверки построчного стрима).
    #[derive(Default)]
    struct CollectSink(Mutex<Vec<String>>);
    impl LogSink for CollectSink {
        fn line(&self, line: &str) {
            self.0.lock().unwrap().push(line.to_string());
        }
    }

    /// Фейковый `podman`, печатающий три строки в stdout (без реального podman).
    fn echoing_podman(dir: &std::path::Path) -> String {
        let bin = dir.join("podman");
        std::fs::write(&bin, "#!/bin/sh\nprintf 'l1\\nl2\\nl3\\n'\nexit 0\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn run_streams_each_stdout_line_to_sink() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = PodmanRuntime::with_binary(echoing_podman(dir.path()));
        let req = RunRequest {
            image_ref: "img:1".into(),
            command: None,
            workdir: None,
            env: BTreeMap::new(),
            mounts: vec![],
            container_name: "c".into(),
        };
        let sink = CollectSink::default();
        let out = runtime.run(req, &sink).await.unwrap();
        assert!(out.success);
        assert_eq!(out.logs, vec!["l1", "l2", "l3"]);
        assert_eq!(*sink.0.lock().unwrap(), vec!["l1", "l2", "l3"]);
    }
}

#[cfg(all(test, feature = "podman-tests"))]
mod tests {
    use super::*;
    use qflow_application::ports::NullSink;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn builds_minimal_image() {
        let runtime = PodmanRuntime::new();
        let req = BuildRequest {
            containerfile: "FROM docker.io/library/busybox:latest\nRUN true\n".to_string(),
            args: BTreeMap::new(),
            context_files: vec![],
            image_ref: "localhost/qflow-test:podman".to_string(),
        };
        let out = runtime.build(req, &NullSink).await.unwrap();
        assert!(!out.logs.is_empty());
    }
}
