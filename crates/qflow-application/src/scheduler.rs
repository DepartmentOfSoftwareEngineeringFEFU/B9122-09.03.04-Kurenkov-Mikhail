//! Use-case'ы планировщика: регистрация и активность узлов, атомарная выдача
//! заданий (`claim`), приём статуса задания от узла (с переводом образа в `Ready`/
//! `Failed` и назначением системного алиаса `latest-‹профиль›`), возврат заданий
//! протухших узлов в очередь.

use crate::error::AppError;
use crate::events::{AppEvent, EventPublisher};
use crate::ports::{Clock, ImageRepository, JobQueue, NodeRegistry, RunRepository};
use qflow_domain::ids::{JobId, NodeId, RunId};
use qflow_domain::image::ImageStatus;
use qflow_domain::job::{Job, JobStatus, JobType};
use qflow_domain::node::Node;
use qflow_domain::run::RunStatus;
use std::sync::Arc;
use std::time::Duration;

/// Регистрирует узел слоя исполнения.
pub struct RegisterNode {
    nodes: Arc<dyn NodeRegistry>,
}

impl RegisterNode {
    pub fn new(nodes: Arc<dyn NodeRegistry>) -> Self {
        Self { nodes }
    }
    pub async fn execute(&self, name: &str, labels: &[String]) -> Result<Node, AppError> {
        self.nodes.register(name, labels).await
    }
}

/// Фиксирует активность узла (heartbeat).
pub struct Heartbeat {
    nodes: Arc<dyn NodeRegistry>,
}

impl Heartbeat {
    pub fn new(nodes: Arc<dyn NodeRegistry>) -> Self {
        Self { nodes }
    }
    pub async fn execute(&self, id: NodeId) -> Result<(), AppError> {
        self.nodes.heartbeat(id).await
    }
}

/// Атомарно выдаёт узлу подходящее задание из очереди.
pub struct ClaimJob {
    jobs: Arc<dyn JobQueue>,
}

impl ClaimJob {
    pub fn new(jobs: Arc<dyn JobQueue>) -> Self {
        Self { jobs }
    }
    pub async fn execute(&self, node: NodeId, labels: &[String]) -> Result<Option<Job>, AppError> {
        self.jobs.claim(node, labels).await
    }
}

/// Принимает статус задания от узла и синхронизирует статус образа/запуска.
pub struct ReportJobStatus {
    jobs: Arc<dyn JobQueue>,
    images: Arc<dyn ImageRepository>,
    runs: Arc<dyn RunRepository>,
    clock: Arc<dyn Clock>,
    events: Arc<dyn EventPublisher>,
}

impl ReportJobStatus {
    pub fn new(
        jobs: Arc<dyn JobQueue>,
        images: Arc<dyn ImageRepository>,
        runs: Arc<dyn RunRepository>,
        clock: Arc<dyn Clock>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            jobs,
            images,
            runs,
            clock,
            events,
        }
    }

    /// Отчёт узла о задании.
    ///
    /// Build-задание: `Running` → образ `Building`; `Done` → образ `Ready`
    /// (с `image_ref` и алиасом `latest-‹профиль›`), плюс **авто-цепочка build→run**:
    /// ожидающие этот образ запуски ставятся в очередь run-заданием; `Failed` → образ
    /// `Failed`. Run-задание: статус запуска синхронизируется (`Running`/`Succeeded`/
    /// `Failed`), журнал дописывается.
    pub async fn execute(
        &self,
        job_id: JobId,
        status: JobStatus,
        image_ref: Option<&str>,
        logs: &[String],
    ) -> Result<(), AppError> {
        let job = self
            .jobs
            .find(job_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("задание {}", job_id.value())))?;

        if let Some(image_id) = job.image_id {
            // Идемпотентность: отчёты по уже терминальному образу игнорируем
            // (контейнер сборки мог умереть после успеха и прислать поздний Failed).
            let terminal = self
                .images
                .find(image_id)
                .await?
                .map(|i| i.status.is_terminal())
                .unwrap_or(false);
            if !terminal {
                self.images.append_logs(image_id, logs).await?;
                match status {
                    JobStatus::Running => {
                        self.images
                            .set_status(image_id, ImageStatus::Building, None)
                            .await?;
                        self.publish_image_changed(image_id, logs).await?;
                    }
                    JobStatus::Done => {
                        self.images
                            .set_status(image_id, ImageStatus::Ready, image_ref)
                            .await?;
                        if let Some(image) = self.images.find(image_id).await? {
                            let alias = format!("latest-{}", image.profile_name);
                            self.images
                                .set_alias(image.task_id, &alias, image_id)
                                .await?;
                        }
                        self.publish_image_changed(image_id, logs).await?;
                        // Авто-цепочка build→run: запускаем ожидавшие готовности образа.
                        for run in self.runs.pending_for_image(image_id).await? {
                            self.jobs
                                .enqueue(JobType::Run, None, Some(run.id), &run.labels)
                                .await?;
                            self.runs
                                .set_status(run.id, RunStatus::Queued, None, None)
                                .await?;
                            if let Some(run) = self.runs.find(run.id).await? {
                                self.events.publish(AppEvent::RunChanged(run));
                            }
                        }
                    }
                    JobStatus::Failed => {
                        self.images
                            .set_status(image_id, ImageStatus::Failed, None)
                            .await?;
                        self.publish_image_changed(image_id, logs).await?;
                    }
                    JobStatus::Queued | JobStatus::Assigned => {}
                }
            }
        }

        if let Some(run_id) = job.run_id {
            // Идемпотентность: поздние отчёты по терминальному запуску игнорируем.
            let terminal = self
                .runs
                .find(run_id)
                .await?
                .map(|r| r.status.is_terminal())
                .unwrap_or(false);
            if !terminal {
                let now = self.clock.now();
                match status {
                    JobStatus::Running => {
                        // Инкрементальные строки журнала из running-отчётов узла.
                        self.runs.append_logs(run_id, logs).await?;
                        self.runs
                            .set_status(run_id, RunStatus::Running, Some(now), None)
                            .await?;
                        self.publish_run_changed(run_id, logs).await?;
                    }
                    JobStatus::Done => {
                        self.runs.append_logs(run_id, logs).await?;
                        self.runs
                            .set_status(run_id, RunStatus::Succeeded, None, Some(now))
                            .await?;
                        self.publish_run_changed(run_id, logs).await?;
                    }
                    JobStatus::Failed => {
                        self.runs.append_logs(run_id, logs).await?;
                        self.runs
                            .set_status(run_id, RunStatus::Failed, None, Some(now))
                            .await?;
                        self.publish_run_changed(run_id, logs).await?;
                    }
                    JobStatus::Queued | JobStatus::Assigned => {}
                }
            }
        }

        self.jobs.update(job_id, status).await?;
        Ok(())
    }

    /// Перечитывает образ и публикует `ImageChanged`; если `logs` не пуст — также `ImageLogs`.
    async fn publish_image_changed(
        &self,
        image_id: qflow_domain::ids::ImageId,
        logs: &[String],
    ) -> Result<(), AppError> {
        if let Some(image) = self.images.find(image_id).await? {
            self.events.publish(AppEvent::ImageChanged(image));
        }
        if !logs.is_empty() {
            self.events.publish(AppEvent::ImageLogs {
                image_id,
                lines: logs.to_vec(),
            });
        }
        Ok(())
    }

    /// Перечитывает запуск и публикует `RunChanged`; если `logs` не пуст — также `RunLogs`.
    async fn publish_run_changed(&self, run_id: RunId, logs: &[String]) -> Result<(), AppError> {
        if let Some(run) = self.runs.find(run_id).await? {
            self.events.publish(AppEvent::RunChanged(run));
        }
        if !logs.is_empty() {
            self.events.publish(AppEvent::RunLogs {
                run_id,
                lines: logs.to_vec(),
            });
        }
        Ok(())
    }
}

/// Возвращает в очередь задания, закреплённые за протухшими узлами.
pub struct RequeueStaleJobs {
    nodes: Arc<dyn NodeRegistry>,
    jobs: Arc<dyn JobQueue>,
    clock: Arc<dyn Clock>,
}

impl RequeueStaleJobs {
    pub fn new(
        nodes: Arc<dyn NodeRegistry>,
        jobs: Arc<dyn JobQueue>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self { nodes, jobs, clock }
    }
    pub async fn execute(&self, ttl: Duration) -> Result<u64, AppError> {
        let stale = self.nodes.stale(self.clock.now(), ttl).await?;
        if stale.is_empty() {
            return Ok(0);
        }
        self.jobs.requeue_assigned_to(&stale).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::InMemoryEventPublisher;
    use crate::ports::{ImageRepository, JobQueue, NodeRegistry, RunRepository};
    use async_trait::async_trait;
    use qflow_domain::ids::{ContextHash, ImageId, NodeId, RunId, TaskId};
    use qflow_domain::image::Image;
    use qflow_domain::job::{JobStatus, JobType};
    use qflow_domain::parameter::ParamValue;
    use qflow_domain::run::{Run, RunStatus};
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::time::SystemTime;

    #[derive(Default)]
    struct InMemoryNodes {
        rows: Mutex<Vec<Node>>,
    }
    #[async_trait]
    impl NodeRegistry for InMemoryNodes {
        async fn register(&self, name: &str, labels: &[String]) -> Result<Node, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let node = Node {
                id: NodeId::new(rows.len() as i64 + 1),
                name: name.to_string(),
                labels: labels.to_vec(),
                last_heartbeat: SystemTime::UNIX_EPOCH,
            };
            rows.push(node.clone());
            Ok(node)
        }
        async fn heartbeat(&self, id: NodeId) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(n) = rows.iter_mut().find(|n| n.id == id) {
                n.last_heartbeat = SystemTime::now();
            }
            Ok(())
        }
        async fn list(&self) -> Result<Vec<Node>, AppError> {
            Ok(self.rows.lock().unwrap().clone())
        }
        async fn stale(&self, now: SystemTime, ttl: Duration) -> Result<Vec<NodeId>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|n| n.is_stale(now, ttl))
                .map(|n| n.id)
                .collect())
        }
    }

    #[derive(Default)]
    struct InMemoryJobs {
        rows: Mutex<Vec<Job>>,
    }
    #[async_trait]
    impl JobQueue for InMemoryJobs {
        async fn enqueue(
            &self,
            job_type: JobType,
            image_id: Option<ImageId>,
            run_id: Option<qflow_domain::ids::RunId>,
            labels: &[String],
        ) -> Result<Job, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let id = qflow_domain::ids::JobId::new(rows.len() as i64 + 1);
            let job = Job {
                id,
                job_type,
                status: JobStatus::Queued,
                node_id: None,
                image_id,
                run_id,
                labels: labels.to_vec(),
                created_at: SystemTime::UNIX_EPOCH,
            };
            rows.push(job.clone());
            Ok(job)
        }
        async fn claim(&self, node: NodeId, labels: &[String]) -> Result<Option<Job>, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let pick = rows
                .iter_mut()
                .filter(|j| j.status == JobStatus::Queued)
                .find(|j| j.labels.iter().all(|l| labels.contains(l)));
            if let Some(j) = pick {
                j.status = JobStatus::Assigned;
                j.node_id = Some(node);
                Ok(Some(j.clone()))
            } else {
                Ok(None)
            }
        }
        async fn update(&self, id: JobId, status: JobStatus) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(j) = rows.iter_mut().find(|j| j.id == id) {
                j.status = status;
            }
            Ok(())
        }
        async fn find(&self, id: JobId) -> Result<Option<Job>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|j| j.id == id)
                .cloned())
        }
        async fn requeue_assigned_to(&self, nodes: &[NodeId]) -> Result<u64, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let mut n = 0;
            for j in rows.iter_mut() {
                let active = matches!(j.status, JobStatus::Assigned | JobStatus::Running);
                if active && j.node_id.map(|id| nodes.contains(&id)).unwrap_or(false) {
                    j.status = JobStatus::Queued;
                    j.node_id = None;
                    n += 1;
                }
            }
            Ok(n)
        }
        async fn find_active_by_image(&self, image: ImageId) -> Result<Option<Job>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|j| {
                    j.image_id == Some(image)
                        && matches!(
                            j.status,
                            JobStatus::Queued | JobStatus::Assigned | JobStatus::Running
                        )
                })
                .cloned())
        }
    }

    #[derive(Default)]
    struct InMemoryImages {
        rows: Mutex<Vec<Image>>,
        aliases: Mutex<Vec<(TaskId, String, ImageId)>>,
        logs: Mutex<Vec<(ImageId, Vec<String>)>>,
    }
    impl InMemoryImages {
        fn seed(&self, profile: &str) -> ImageId {
            let mut rows = self.rows.lock().unwrap();
            let id = ImageId::new(rows.len() as i64 + 1);
            rows.push(Image {
                id,
                uuid: format!("img-uuid-{}", id.value()),
                task_id: TaskId::new(7),
                task_image_number: id.value(),
                profile_name: profile.to_string(),
                context_hash: ContextHash::new("h"),
                image_ref: None,
                commit: "c1".into(),
                status: ImageStatus::Pending,
                started_at: None,
                finished_at: None,
            });
            id
        }
    }
    #[async_trait]
    impl ImageRepository for InMemoryImages {
        async fn find_by_key(
            &self,
            _t: TaskId,
            _p: &str,
            _h: &ContextHash,
        ) -> Result<Option<Image>, AppError> {
            Ok(None)
        }
        async fn create(
            &self,
            _t: TaskId,
            _p: &str,
            _h: &ContextHash,
            _c: &str,
            _r: &str,
            _cf: &str,
            _a: &BTreeMap<String, String>,
        ) -> Result<Image, AppError> {
            unimplemented!()
        }
        async fn set_status(
            &self,
            id: ImageId,
            status: ImageStatus,
            image_ref: Option<&str>,
        ) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(i) = rows.iter_mut().find(|i| i.id == id) {
                i.status = status;
                if let Some(r) = image_ref {
                    i.image_ref = Some(r.to_string());
                }
            }
            Ok(())
        }
        async fn find(&self, id: ImageId) -> Result<Option<Image>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|i| i.id == id)
                .cloned())
        }
        async fn list_by_task(&self, task: TaskId) -> Result<Vec<Image>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|i| i.task_id == task)
                .cloned()
                .collect())
        }
        async fn append_logs(&self, id: ImageId, lines: &[String]) -> Result<(), AppError> {
            let mut logs = self.logs.lock().unwrap();
            match logs.iter_mut().find(|(i, _)| *i == id) {
                Some((_, v)) => v.extend_from_slice(lines),
                None => logs.push((id, lines.to_vec())),
            }
            Ok(())
        }
        async fn logs(&self, id: ImageId) -> Result<Vec<String>, AppError> {
            Ok(self
                .logs
                .lock()
                .unwrap()
                .iter()
                .find(|(i, _)| *i == id)
                .map(|(_, v)| v.clone())
                .unwrap_or_default())
        }
        async fn build_inputs(
            &self,
            _id: ImageId,
        ) -> Result<Option<(String, BTreeMap<String, String>, String)>, AppError> {
            Ok(None)
        }
        async fn set_alias(
            &self,
            task: TaskId,
            name: &str,
            image: ImageId,
        ) -> Result<(), AppError> {
            let mut a = self.aliases.lock().unwrap();
            a.retain(|(t, n, _)| !(*t == task && n == name));
            a.push((task, name.to_string(), image));
            Ok(())
        }
        async fn remove_alias(&self, task: TaskId, name: &str) -> Result<bool, AppError> {
            let mut a = self.aliases.lock().unwrap();
            let before = a.len();
            a.retain(|(t, n, _)| !(*t == task && n == name));
            Ok(a.len() != before)
        }
        async fn resolve_alias(
            &self,
            task: TaskId,
            name: &str,
        ) -> Result<Option<ImageId>, AppError> {
            Ok(self
                .aliases
                .lock()
                .unwrap()
                .iter()
                .find(|(t, n, _)| *t == task && n == name)
                .map(|(_, _, id)| *id))
        }
        async fn list_aliases(&self, task: TaskId) -> Result<Vec<(String, ImageId)>, AppError> {
            let mut out: Vec<(String, ImageId)> = self
                .aliases
                .lock()
                .unwrap()
                .iter()
                .filter(|(t, _, _)| *t == task)
                .map(|(_, n, id)| (n.clone(), *id))
                .collect();
            out.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(out)
        }
        async fn delete(&self, id: ImageId) -> Result<bool, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let before = rows.len();
            rows.retain(|i| i.id != id);
            self.aliases.lock().unwrap().retain(|(_, _, i)| *i != id);
            Ok(rows.len() != before)
        }
    }

    #[derive(Default)]
    struct InMemoryRuns {
        rows: Mutex<Vec<Run>>,
        logs: Mutex<Vec<(RunId, Vec<String>)>>,
    }
    impl InMemoryRuns {
        fn seed(&self, image_id: ImageId, status: RunStatus) -> RunId {
            let mut rows = self.rows.lock().unwrap();
            let id = RunId::new(rows.len() as i64 + 1);
            rows.push(Run {
                id,
                uuid: format!("uuid-{}", id.value()),
                task_id: TaskId::new(7),
                task_run_number: id.value(),
                image_id: Some(image_id),
                profile_name: "release".into(),
                commit: "c1".into(),
                is_dirty: false,
                is_reproducible: true,
                initiator: None,
                status,
                parameters: BTreeMap::new(),
                labels: vec![],
                started_at: None,
                finished_at: None,
            });
            id
        }
    }
    #[async_trait]
    impl RunRepository for InMemoryRuns {
        #[allow(clippy::too_many_arguments)]
        async fn create(
            &self,
            _t: TaskId,
            _i: Option<ImageId>,
            _p: &str,
            _c: &str,
            _d: bool,
            _r: bool,
            _params: &BTreeMap<String, ParamValue>,
            _l: &[String],
            _initiator: Option<qflow_domain::run::Initiator>,
        ) -> Result<Run, AppError> {
            unimplemented!()
        }
        async fn add_output(
            &self,
            _run: RunId,
            _version: qflow_domain::ids::VersionId,
        ) -> Result<(), AppError> {
            unimplemented!()
        }
        async fn list_outputs(
            &self,
            _run: RunId,
        ) -> Result<Vec<qflow_domain::ids::VersionId>, AppError> {
            unimplemented!()
        }
        async fn add_input(
            &self,
            _run: RunId,
            _version: qflow_domain::ids::VersionId,
        ) -> Result<(), AppError> {
            Ok(())
        }
        async fn list_inputs(
            &self,
            _run: RunId,
        ) -> Result<Vec<qflow_domain::ids::VersionId>, AppError> {
            Ok(vec![])
        }
        async fn find(&self, id: RunId) -> Result<Option<Run>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.id == id)
                .cloned())
        }
        async fn list_by_task(&self, _t: TaskId) -> Result<Vec<Run>, AppError> {
            unimplemented!()
        }
        async fn set_status(
            &self,
            id: RunId,
            status: RunStatus,
            _s: Option<SystemTime>,
            _f: Option<SystemTime>,
        ) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(r) = rows.iter_mut().find(|r| r.id == id) {
                r.status = status;
            }
            Ok(())
        }
        async fn append_logs(&self, id: RunId, lines: &[String]) -> Result<(), AppError> {
            self.logs.lock().unwrap().push((id, lines.to_vec()));
            Ok(())
        }
        async fn logs(&self, id: RunId) -> Result<Vec<String>, AppError> {
            Ok(self
                .logs
                .lock()
                .unwrap()
                .iter()
                .filter(|(rid, _)| *rid == id)
                .flat_map(|(_, l)| l.clone())
                .collect())
        }
        async fn pending_for_image(&self, image_id: ImageId) -> Result<Vec<Run>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.image_id == Some(image_id) && r.status == RunStatus::Created)
                .cloned()
                .collect())
        }
        async fn delete(&self, id: RunId) -> Result<bool, AppError> {
            let mut rows = self.rows.lock().unwrap();
            let before = rows.len();
            rows.retain(|r| r.id != id);
            Ok(rows.len() < before)
        }
    }

    struct FixedClock(SystemTime);
    impl Clock for FixedClock {
        fn now(&self) -> SystemTime {
            self.0
        }
    }

    fn report(
        jobs: Arc<InMemoryJobs>,
        images: Arc<InMemoryImages>,
        runs: Arc<InMemoryRuns>,
    ) -> ReportJobStatus {
        report_with_events(
            jobs,
            images,
            runs,
            Arc::new(InMemoryEventPublisher::default()),
        )
    }

    fn report_with_events(
        jobs: Arc<InMemoryJobs>,
        images: Arc<InMemoryImages>,
        runs: Arc<InMemoryRuns>,
        events: Arc<InMemoryEventPublisher>,
    ) -> ReportJobStatus {
        ReportJobStatus::new(
            jobs,
            images,
            runs,
            Arc::new(FixedClock(SystemTime::UNIX_EPOCH)),
            events,
        )
    }

    /// Runtime-агностичный запуск async-теста (прикладной слой не привязан к tokio).
    fn block<F: std::future::Future>(f: F) -> F::Output {
        pollster::block_on(f)
    }

    #[test]
    fn claim_returns_oldest_matching_by_labels() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            jobs.enqueue(
                JobType::Build,
                Some(ImageId::new(1)),
                None,
                &["gpu".to_string()],
            )
            .await
            .unwrap();
            jobs.enqueue(
                JobType::Build,
                Some(ImageId::new(2)),
                None,
                &["cpu".to_string()],
            )
            .await
            .unwrap();
            let nodes = Arc::new(InMemoryNodes::default());
            let node = nodes.register("n", &["cpu".to_string()]).await.unwrap();

            let claim = ClaimJob::new(jobs.clone());
            let job = claim
                .execute(node.id, &["cpu".to_string()])
                .await
                .unwrap()
                .expect("cpu-задание");
            assert_eq!(job.image_id, Some(ImageId::new(2)));
            // gpu-задание не выдаётся cpu-узлу.
            assert!(claim
                .execute(node.id, &["cpu".to_string()])
                .await
                .unwrap()
                .is_none());
        });
    }

    #[test]
    fn report_done_marks_image_ready_and_sets_alias() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let image_id = images.seed("release");
            let job = jobs
                .enqueue(JobType::Build, Some(image_id), None, &[])
                .await
                .unwrap();

            let runs = Arc::new(InMemoryRuns::default());
            let events = Arc::new(InMemoryEventPublisher::default());
            report_with_events(jobs.clone(), images.clone(), runs, events.clone())
                .execute(job.id, JobStatus::Done, Some("qflow/7/release:abc"), &[])
                .await
                .unwrap();

            let img = images.find(image_id).await.unwrap().unwrap();
            assert_eq!(img.status, ImageStatus::Ready);
            assert_eq!(img.image_ref.as_deref(), Some("qflow/7/release:abc"));
            assert_eq!(
                images
                    .resolve_alias(TaskId::new(7), "latest-release")
                    .await
                    .unwrap(),
                Some(image_id)
            );
            assert_eq!(
                jobs.find(job.id).await.unwrap().unwrap().status,
                JobStatus::Done
            );
            // ImageChanged с готовым образом
            let published = events.events.lock().unwrap();
            assert_eq!(published.len(), 1);
            match &published[0] {
                AppEvent::ImageChanged(img) => assert_eq!(img.status, ImageStatus::Ready),
                other => panic!("unexpected event: {other:?}"),
            }
        });
    }

    #[test]
    fn report_failed_marks_image_failed() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let image_id = images.seed("release");
            let job = jobs
                .enqueue(JobType::Build, Some(image_id), None, &[])
                .await
                .unwrap();

            let runs = Arc::new(InMemoryRuns::default());
            report(jobs.clone(), images.clone(), runs)
                .execute(job.id, JobStatus::Failed, None, &[])
                .await
                .unwrap();

            assert_eq!(
                images.find(image_id).await.unwrap().unwrap().status,
                ImageStatus::Failed
            );
        });
    }

    #[test]
    fn report_run_done_marks_run_succeeded_with_logs() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let runs = Arc::new(InMemoryRuns::default());
            let run_id = runs.seed(ImageId::new(1), RunStatus::Running);
            let job = jobs
                .enqueue(JobType::Run, None, Some(run_id), &[])
                .await
                .unwrap();

            let events = Arc::new(InMemoryEventPublisher::default());
            report_with_events(jobs.clone(), images.clone(), runs.clone(), events.clone())
                .execute(
                    job.id,
                    JobStatus::Done,
                    None,
                    &["строка журнала".to_string()],
                )
                .await
                .unwrap();

            assert_eq!(
                runs.find(run_id).await.unwrap().unwrap().status,
                RunStatus::Succeeded
            );
            assert_eq!(runs.logs(run_id).await.unwrap(), vec!["строка журнала"]);
            // RunChanged (Succeeded) + RunLogs
            let published = events.events.lock().unwrap();
            assert_eq!(published.len(), 2);
            match &published[0] {
                AppEvent::RunChanged(r) => assert_eq!(r.status, RunStatus::Succeeded),
                other => panic!("unexpected event: {other:?}"),
            }
            match &published[1] {
                AppEvent::RunLogs { run_id: id, lines } => {
                    assert_eq!(*id, run_id);
                    assert_eq!(lines, &vec!["строка журнала".to_string()]);
                }
                other => panic!("unexpected event: {other:?}"),
            }
        });
    }

    #[test]
    fn build_done_enqueues_pending_run_jobs() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let image_id = images.seed("release");
            let runs = Arc::new(InMemoryRuns::default());
            // запуск, ожидающий готовности образа
            let run_id = runs.seed(image_id, RunStatus::Created);
            let build = jobs
                .enqueue(JobType::Build, Some(image_id), None, &[])
                .await
                .unwrap();

            let events = Arc::new(InMemoryEventPublisher::default());
            report_with_events(jobs.clone(), images.clone(), runs.clone(), events.clone())
                .execute(build.id, JobStatus::Done, Some("qflow/7/release:abc"), &[])
                .await
                .unwrap();

            // запуск переведён в Queued и появилось run-задание
            assert_eq!(
                runs.find(run_id).await.unwrap().unwrap().status,
                RunStatus::Queued
            );
            let run_job = jobs.find(JobId::new(2)).await.unwrap().unwrap();
            assert_eq!(run_job.job_type, JobType::Run);
            assert_eq!(run_job.run_id, Some(run_id));
            // ImageChanged(Ready) + RunChanged(Queued) от авто-цепочки build→run
            let published = events.events.lock().unwrap();
            assert_eq!(published.len(), 2);
            match &published[0] {
                AppEvent::ImageChanged(img) => assert_eq!(img.status, ImageStatus::Ready),
                other => panic!("unexpected event: {other:?}"),
            }
            match &published[1] {
                AppEvent::RunChanged(r) => {
                    assert_eq!(r.id, run_id);
                    assert_eq!(r.status, RunStatus::Queued);
                }
                other => panic!("unexpected event: {other:?}"),
            }
        });
    }

    #[test]
    fn build_running_appends_logs() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let image_id = images.seed("release");
            let job = jobs
                .enqueue(JobType::Build, Some(image_id), None, &[])
                .await
                .unwrap();
            let runs = Arc::new(InMemoryRuns::default());

            let events = Arc::new(InMemoryEventPublisher::default());
            report_with_events(jobs.clone(), images.clone(), runs, events.clone())
                .execute(
                    job.id,
                    JobStatus::Running,
                    None,
                    &["step 1/3".to_string(), "step 2/3".to_string()],
                )
                .await
                .unwrap();

            assert_eq!(
                images.find(image_id).await.unwrap().unwrap().status,
                ImageStatus::Building
            );
            assert_eq!(
                images.logs(image_id).await.unwrap(),
                vec!["step 1/3", "step 2/3"]
            );
            // ImageChanged(Building) + ImageLogs
            let published = events.events.lock().unwrap();
            assert_eq!(published.len(), 2);
            match &published[0] {
                AppEvent::ImageChanged(img) => assert_eq!(img.status, ImageStatus::Building),
                other => panic!("unexpected event: {other:?}"),
            }
            match &published[1] {
                AppEvent::ImageLogs {
                    image_id: id,
                    lines,
                } => {
                    assert_eq!(*id, image_id);
                    assert_eq!(lines, &vec!["step 1/3".to_string(), "step 2/3".to_string()]);
                }
                other => panic!("unexpected event: {other:?}"),
            }
        });
    }

    #[test]
    fn report_on_terminal_image_is_ignored() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let image_id = images.seed("release");
            images
                .set_status(image_id, ImageStatus::Ready, Some("qflow/7/release:abc"))
                .await
                .unwrap();
            let job = jobs
                .enqueue(JobType::Build, Some(image_id), None, &[])
                .await
                .unwrap();
            let runs = Arc::new(InMemoryRuns::default());

            // Узел рапортует Failed по уже готовому образу (контейнер сборки умер
            // после успеха) — статус не должен откатиться, паники нет.
            let events = Arc::new(InMemoryEventPublisher::default());
            report_with_events(jobs.clone(), images.clone(), runs, events.clone())
                .execute(job.id, JobStatus::Failed, None, &["boom".to_string()])
                .await
                .unwrap();

            assert_eq!(
                images.find(image_id).await.unwrap().unwrap().status,
                ImageStatus::Ready
            );
            // на терминальном образе событие не публикуется
            assert!(events.events.lock().unwrap().is_empty());
        });
    }

    #[test]
    fn report_on_terminal_run_is_ignored() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let runs = Arc::new(InMemoryRuns::default());
            let run_id = runs.seed(ImageId::new(1), RunStatus::Succeeded);
            let job = jobs
                .enqueue(JobType::Run, None, Some(run_id), &[])
                .await
                .unwrap();

            // Поздний Failed по завершённому запуску не сбрасывает статус.
            let events = Arc::new(InMemoryEventPublisher::default());
            report_with_events(jobs.clone(), images.clone(), runs.clone(), events.clone())
                .execute(job.id, JobStatus::Failed, None, &["late".to_string()])
                .await
                .unwrap();

            assert_eq!(
                runs.find(run_id).await.unwrap().unwrap().status,
                RunStatus::Succeeded
            );
            // на терминальном запуске событие не публикуется
            assert!(events.events.lock().unwrap().is_empty());
        });
    }

    #[test]
    fn requeue_returns_stale_node_jobs() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let nodes = Arc::new(InMemoryNodes::default());
            let node = nodes.register("n", &["cpu".to_string()]).await.unwrap();
            jobs.enqueue(
                JobType::Build,
                Some(ImageId::new(1)),
                None,
                &["cpu".to_string()],
            )
            .await
            .unwrap();
            // Узел забрал задание.
            ClaimJob::new(jobs.clone())
                .execute(node.id, &["cpu".to_string()])
                .await
                .unwrap();

            // now далеко в будущем относительно last_heartbeat (UNIX_EPOCH) → узел протух.
            let clock = Arc::new(FixedClock(SystemTime::now()));
            let requeue = RequeueStaleJobs::new(nodes, jobs.clone(), clock);
            let n = requeue.execute(Duration::from_secs(30)).await.unwrap();
            assert_eq!(n, 1);
            assert_eq!(
                jobs.find(JobId::new(1)).await.unwrap().unwrap().status,
                JobStatus::Queued
            );
        });
    }

    #[test]
    fn heartbeat_updates_node() {
        block(async {
            let nodes = Arc::new(InMemoryNodes::default());
            let node = nodes.register("n1", &[]).await.unwrap();
            assert_eq!(node.last_heartbeat, SystemTime::UNIX_EPOCH);

            Heartbeat::new(nodes.clone())
                .execute(node.id)
                .await
                .unwrap();

            let updated = nodes
                .list()
                .await
                .unwrap()
                .into_iter()
                .find(|n| n.id == node.id)
                .unwrap();
            assert_ne!(updated.last_heartbeat, SystemTime::UNIX_EPOCH);
        });
    }

    #[test]
    fn report_run_failed_marks_run_failed_with_logs() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let runs = Arc::new(InMemoryRuns::default());
            let run_id = runs.seed(ImageId::new(1), RunStatus::Running);
            let job = jobs
                .enqueue(JobType::Run, None, Some(run_id), &[])
                .await
                .unwrap();

            let events = Arc::new(InMemoryEventPublisher::default());
            report_with_events(jobs.clone(), images.clone(), runs.clone(), events.clone())
                .execute(job.id, JobStatus::Failed, None, &["err".to_string()])
                .await
                .unwrap();

            assert_eq!(
                runs.find(run_id).await.unwrap().unwrap().status,
                RunStatus::Failed
            );
            assert_eq!(runs.logs(run_id).await.unwrap(), vec!["err"]);
            let published = events.events.lock().unwrap();
            assert!(published.iter().any(|e| matches!(e,
                AppEvent::RunChanged(r) if r.status == RunStatus::Failed
            )));
        });
    }

    #[test]
    fn report_run_running_sets_status_and_appends_logs() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let runs = Arc::new(InMemoryRuns::default());
            let run_id = runs.seed(ImageId::new(1), RunStatus::Queued);
            let job = jobs
                .enqueue(JobType::Run, None, Some(run_id), &[])
                .await
                .unwrap();

            report(jobs.clone(), images.clone(), runs.clone())
                .execute(job.id, JobStatus::Running, None, &["step 1".to_string()])
                .await
                .unwrap();

            assert_eq!(
                runs.find(run_id).await.unwrap().unwrap().status,
                RunStatus::Running
            );
            assert_eq!(runs.logs(run_id).await.unwrap(), vec!["step 1"]);
        });
    }

    #[test]
    fn requeue_returns_zero_when_no_stale_nodes() {
        block(async {
            let nodes = Arc::new(InMemoryNodes::default());
            let jobs = Arc::new(InMemoryJobs::default());
            let clock = Arc::new(FixedClock(SystemTime::now()));
            let n = RequeueStaleJobs::new(nodes, jobs, clock)
                .execute(Duration::from_secs(30))
                .await
                .unwrap();
            assert_eq!(n, 0);
        });
    }

    #[test]
    fn report_assigned_status_for_image_job_is_noop() {
        block(async {
            let jobs = Arc::new(InMemoryJobs::default());
            let images = Arc::new(InMemoryImages::default());
            let image_id = images.seed("dev");
            let job = jobs
                .enqueue(JobType::Build, Some(image_id), None, &[])
                .await
                .unwrap();
            let runs = Arc::new(InMemoryRuns::default());

            report(jobs.clone(), images.clone(), runs)
                .execute(job.id, JobStatus::Assigned, None, &[])
                .await
                .unwrap();

            assert_eq!(
                images.find(image_id).await.unwrap().unwrap().status,
                ImageStatus::Pending
            );
        });
    }
}
