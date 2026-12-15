use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, OnceLock},
};

use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, BufReader},
    process::Command,
    sync::{broadcast, oneshot, Mutex},
};

use crate::download_attempt::Diagnostics;

use crate::{
    accelerated_url, should_retry_with_accelerator, AttemptFailure, DownloadEventPayload,
    DownloadSettings, DownloadStatus, ServiceError, TaskStore,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartDownloadRequest {
    url: String,
    download_dir: String,
    file_name: Option<String>,
    connections: Option<u8>,
    split: Option<u8>,
    min_split_size: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StartParams {
    request: StartDownloadRequest,
}

#[derive(Debug, Deserialize)]
struct TaskParams {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GetSettingsParams {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateSettingsParams {
    settings: SettingsInput,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsInput {
    github_accelerator_url: String,
}

struct DownloadServiceInner {
    store: TaskStore,
    runtime_path: PathBuf,
    tasks: Mutex<HashMap<String, oneshot::Sender<()>>>,
    events: broadcast::Sender<DownloadEventPayload>,
}

#[derive(Clone)]
pub struct DownloadService {
    inner: Arc<DownloadServiceInner>,
}

impl DownloadService {
    pub fn open(data_directory: &Path, runtime_path: PathBuf) -> Result<Self, ServiceError> {
        let (store, _) = TaskStore::open(data_directory)?;
        let (events, _) = broadcast::channel(256);
        Ok(Self {
            inner: Arc::new(DownloadServiceInner {
                store,
                runtime_path,
                tasks: Mutex::new(HashMap::new()),
                events,
            }),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DownloadEventPayload> {
        self.inner.events.subscribe()
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, ServiceError> {
        match method {
            "download.settings.get" => {
                require_settings_object(&params)?;
                let _: GetSettingsParams =
                    serde_json::from_value(params).map_err(invalid_params)?;
                Ok(json!(self.inner.store.settings()?))
            }
            "download.settings.update" => {
                require_settings_object(&params)?;
                require_settings_object(&params["settings"])?;
                let params: UpdateSettingsParams =
                    serde_json::from_value(params).map_err(invalid_params)?;
                let settings = self
                    .inner
                    .store
                    .update_settings(&DownloadSettings {
                        github_accelerator_url: params.settings.github_accelerator_url,
                    })
                    .map_err(|error| {
                        if error.code == "DOWNLOAD_SERVICE_INVALID_ACCELERATOR_URL" {
                            ServiceError::new("DOWNLOAD_SERVICE_INVALID_PARAMS", error.message)
                        } else {
                            error
                        }
                    })?;
                Ok(json!(settings))
            }
            "download.defaultDirectory" => {
                let path = dirs::download_dir()
                    .or_else(|| std::env::current_dir().ok())
                    .ok_or_else(|| {
                        ServiceError::new(
                            "DOWNLOAD_SERVICE_RUNTIME_UNAVAILABLE",
                            "cannot determine the default download directory",
                        )
                    })?;
                Ok(json!({ "path": path.to_string_lossy() }))
            }
            "download.tasks.list" => {
                let tasks = self.inner.store.list_tasks()?;
                Ok(json!({ "tasks": tasks }))
            }
            "download.tasks.start" => {
                let params: StartParams = serde_json::from_value(params).map_err(invalid_params)?;
                let id = self.start(params.request).await?;
                Ok(json!({ "id": id }))
            }
            "download.tasks.cancel" => {
                let params: TaskParams = serde_json::from_value(params).map_err(invalid_params)?;
                let mut tasks = self.inner.tasks.lock().await;
                let sender = tasks.remove(&params.id).ok_or_else(|| {
                    ServiceError::new(
                        "DOWNLOAD_SERVICE_TASK_NOT_FOUND",
                        "running download task was not found",
                    )
                })?;
                let _ = sender.send(());
                Ok(json!({ "cancelled": true }))
            }
            "download.tasks.clearCompleted" => {
                let count = self.inner.store.clear_completed()?;
                Ok(json!({ "count": count }))
            }
            "download.tasks.delete" => {
                let params: TaskParams = serde_json::from_value(params).map_err(invalid_params)?;
                self.inner.store.delete_task(&params.id)?;
                Ok(json!({ "deleted": true }))
            }
            "download.tasks.openFolder" => {
                let params: TaskParams = serde_json::from_value(params).map_err(invalid_params)?;
                let directory = self.inner.store.download_directory(&params.id)?;
                open_folder(&directory)?;
                Ok(json!({ "opened": true }))
            }
            _ => Err(ServiceError::new(
                "DOWNLOAD_SERVICE_METHOD_NOT_FOUND",
                format!("unknown download service method: {method}"),
            )),
        }
    }

    async fn start(&self, request: StartDownloadRequest) -> Result<String, ServiceError> {
        let url = request.url.trim().to_string();
        let download_dir = request.download_dir.trim().to_string();
        if url.is_empty() || download_dir.is_empty() {
            return Err(ServiceError::new(
                "DOWNLOAD_SERVICE_INVALID_PARAMS",
                "download URL and directory are required",
            ));
        }
        let file_name = request
            .file_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let id = self
            .inner
            .store
            .create_task(&url, &download_dir, file_name.as_deref())?;
        let mut args = vec![
            "--continue=true".to_string(),
            "--allow-overwrite=false".to_string(),
            "--auto-file-renaming=true".to_string(),
            format!("--dir={download_dir}"),
            format!(
                "--max-connection-per-server={}",
                request.connections.unwrap_or(16).clamp(1, 16)
            ),
            format!("--split={}", request.split.unwrap_or(16).clamp(1, 64)),
            format!(
                "--min-split-size={}",
                sanitize_min_split_size(request.min_split_size.as_deref())
            ),
            "--summary-interval=1".to_string(),
            "--show-console-readout=true".to_string(),
            "--console-log-level=notice".to_string(),
            "--download-result=hide".to_string(),
        ];
        if let Some(file_name) = &file_name {
            args.push(format!("--out={file_name}"));
        }
        args.push("--".to_string());
        let (cancel_sender, cancel_receiver) = oneshot::channel();
        self.inner
            .tasks
            .lock()
            .await
            .insert(id.clone(), cancel_sender);
        self.emit(event(
            &id,
            DownloadStatus::Queued,
            0.0,
            None,
            None,
            Some("下载任务已创建".into()),
            None,
        ))?;

        let service = self.clone();
        let task_id = id.clone();
        tokio::spawn(async move {
            service
                .run_task(task_id, args, url, download_dir, file_name, cancel_receiver)
                .await;
        });
        Ok(id)
    }

    async fn run_task(
        &self,
        id: String,
        args: Vec<String>,
        url: String,
        download_dir: String,
        file_name: Option<String>,
        mut cancellation: oneshot::Receiver<()>,
    ) {
        let mut outcome = self.run_attempt(&id, &args, &url, &mut cancellation).await;
        if let AttemptOutcome::Failed(failure) = &outcome {
            if should_retry_with_accelerator(failure) {
                let accelerated =
                    self.inner.store.settings().ok().and_then(|settings| {
                        accelerated_url(&url, &settings.github_accelerator_url)
                    });
                if let Some(url) = accelerated {
                    if cancellation.try_recv().is_ok() {
                        outcome = AttemptOutcome::Cancelled;
                    } else {
                        let _ = self.emit(event(
                            &id,
                            DownloadStatus::Running,
                            0.0,
                            None,
                            None,
                            Some("直连失败，正在尝试 GitHub 加速".into()),
                            None,
                        ));
                        outcome = self.run_attempt(&id, &args, &url, &mut cancellation).await;
                    }
                }
            }
        }
        let mut tasks = self.inner.tasks.lock().await;
        if cancellation.try_recv().is_ok() {
            outcome = AttemptOutcome::Cancelled;
        }
        tasks.remove(&id);
        let (status, progress, message, local_path) = match outcome {
            AttemptOutcome::Completed(path) => (
                DownloadStatus::Completed,
                100.0,
                "下载完成".to_string(),
                path.or_else(|| {
                    file_name.map(|name| {
                        Path::new(&download_dir)
                            .join(name)
                            .to_string_lossy()
                            .into_owned()
                    })
                }),
            ),
            AttemptOutcome::Failed(failure) => {
                (DownloadStatus::Failed, 0.0, failure.user_message(), None)
            }
            AttemptOutcome::Cancelled => (
                DownloadStatus::Cancelled,
                0.0,
                "已取消下载任务".to_string(),
                None,
            ),
        };
        let _ = self.emit(event(
            &id,
            status,
            progress,
            None,
            None,
            Some(message),
            local_path,
        ));
    }

    async fn run_attempt(
        &self,
        id: &str,
        args: &[String],
        url: &str,
        cancellation: &mut oneshot::Receiver<()>,
    ) -> AttemptOutcome {
        // Serialize cancellation acceptance with spawning the next child.
        let tasks = self.inner.tasks.lock().await;
        if cancellation.try_recv().is_ok() {
            return AttemptOutcome::Cancelled;
        }
        let child = Command::new(&self.inner.runtime_path)
            .args(args)
            .arg(url)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        drop(tasks);
        let mut child = match child {
            Ok(child) => child,
            Err(error) => {
                return AttemptOutcome::Failed(AttemptFailure::new(
                    None,
                    format!("下载引擎启动失败：{error}"),
                ));
            }
        };
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let result = tokio::select! {
            biased;
            _ = &mut *cancellation => None,
            result = async {
                tokio::join!(
                    child.wait(),
                    read_stdout(stdout, self.clone(), id.to_string()),
                    read_stderr(stderr),
                )
            } => Some(result),
        };
        let Some((status, stdout, stderr)) = result else {
            let _ = child.kill().await;
            return AttemptOutcome::Cancelled;
        };
        let mut diagnostics = match stderr {
            Ok(stderr) => stderr,
            _ => {
                return AttemptOutcome::Failed(AttemptFailure::new(
                    None,
                    "读取下载引擎错误输出失败",
                ))
            }
        };
        let stdout = match stdout {
            Ok(output) => output,
            _ => return AttemptOutcome::Failed(AttemptFailure::new(None, "读取下载引擎输出失败")),
        };
        diagnostics.merge(stdout.diagnostics);
        match status {
            Ok(status) if status.success() => AttemptOutcome::Completed(stdout.local_path),
            Ok(status) => {
                AttemptOutcome::Failed(AttemptFailure::from_diagnostics(status.code(), diagnostics))
            }
            Err(error) => AttemptOutcome::Failed(AttemptFailure::new(
                None,
                format!("等待下载引擎结束失败：{error}"),
            )),
        }
    }

    fn emit(&self, event: DownloadEventPayload) -> Result<(), ServiceError> {
        self.inner.store.persist_event(&event)?;
        let _ = self.inner.events.send(event);
        Ok(())
    }
}

enum AttemptOutcome {
    Completed(Option<String>),
    Failed(AttemptFailure),
    Cancelled,
}

#[derive(Default)]
struct AttemptOutput {
    local_path: Option<String>,
    diagnostics: Diagnostics,
}

async fn read_stdout<R>(
    stream: R,
    service: DownloadService,
    id: String,
) -> Result<AttemptOutput, std::io::Error>
where
    R: AsyncRead + Unpin,
{
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    let mut output = AttemptOutput::default();
    loop {
        buffer.clear();
        let Some(truncated) = read_record(&mut reader, &mut buffer).await? else {
            break;
        };
        let line = String::from_utf8_lossy(&buffer);
        output.diagnostics.push(&line, truncated);
        if truncated {
            continue;
        }
        if let Some(event) = parse_progress_line(&id, &line) {
            let _ = service.emit(event);
        }
        if let Some(path) = parse_complete_line(&line) {
            output.local_path = Some(path);
        }
    }
    Ok(output)
}

async fn read_stderr<R>(stream: R) -> Result<Diagnostics, std::io::Error>
where
    R: AsyncRead + Unpin,
{
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    let mut diagnostics = Diagnostics::default();
    while let Some(truncated) = read_record(&mut reader, &mut buffer).await? {
        diagnostics.push(&String::from_utf8_lossy(&buffer), truncated);
    }
    Ok(diagnostics)
}

async fn read_record<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    record: &mut Vec<u8>,
) -> Result<Option<bool>, std::io::Error> {
    const RECORD_LIMIT: usize = 8 * 1024;
    record.clear();
    let mut truncated = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok((!record.is_empty() || truncated).then_some(truncated));
        }
        let delimiter = available
            .iter()
            .position(|byte| matches!(byte, b'\r' | b'\n'));
        let consumed = delimiter.map_or(available.len(), |index| index + 1);
        let retained = consumed.min(RECORD_LIMIT - record.len());
        record.extend_from_slice(&available[..retained]);
        truncated |= retained < consumed;
        reader.consume(consumed);
        if delimiter.is_some() {
            return Ok(Some(truncated));
        }
    }
}

fn event(
    id: &str,
    status: DownloadStatus,
    progress: f32,
    speed: Option<String>,
    eta: Option<String>,
    message: Option<String>,
    local_path: Option<String>,
) -> DownloadEventPayload {
    DownloadEventPayload {
        id: id.into(),
        status,
        progress,
        speed,
        eta,
        message,
        started_at: None,
        finished_at: None,
        local_path,
    }
}

fn parse_progress_line(id: &str, line: &str) -> Option<DownloadEventPayload> {
    static PROGRESS: OnceLock<Regex> = OnceLock::new();
    let percentage =
        PROGRESS.get_or_init(|| Regex::new(r"\((\d+(?:\.\d+)?)%\)").expect("progress regex"));
    let speed = extract_token(line, "DL:");
    let progress = match percentage.captures(line) {
        Some(captures) => captures[1].parse::<f32>().ok()?,
        // aria2 omits the percentage when the total size is unknown.
        None if line.trim_start().starts_with("[#") && speed.is_some() => 0.0,
        None => return None,
    };
    Some(event(
        id,
        DownloadStatus::Running,
        progress,
        speed,
        extract_token(line, "ETA:"),
        None,
        None,
    ))
}

fn parse_complete_line(line: &str) -> Option<String> {
    static COMPLETE: OnceLock<Regex> = OnceLock::new();
    COMPLETE
        .get_or_init(|| {
            Regex::new(r"\[NOTICE\][^\n\r]*Download complete:\s*(.+?)\s*$").expect("complete regex")
        })
        .captures(line.trim_end_matches(['\r', '\n']))
        .and_then(|captures| captures.get(1))
        .map(|value| value.as_str().to_string())
}

fn extract_token(line: &str, prefix: &str) -> Option<String> {
    line.split_whitespace()
        .find_map(|token| token.strip_prefix(prefix))
        .map(|value| value.trim_end_matches(']').to_string())
        .filter(|value| !value.is_empty())
}

fn sanitize_min_split_size(value: Option<&str>) -> String {
    static MIN_SPLIT: OnceLock<Regex> = OnceLock::new();
    let candidate = value.unwrap_or("1M").trim();
    if MIN_SPLIT
        .get_or_init(|| Regex::new(r"^\d+[KMG]?$").expect("min split regex"))
        .is_match(candidate)
    {
        candidate.into()
    } else {
        "1M".into()
    }
}

fn invalid_params(error: serde_json::Error) -> ServiceError {
    ServiceError::new("DOWNLOAD_SERVICE_INVALID_PARAMS", error.to_string())
}

fn require_settings_object(value: &Value) -> Result<(), ServiceError> {
    if value.is_object() {
        Ok(())
    } else {
        Err(ServiceError::new(
            "DOWNLOAD_SERVICE_INVALID_PARAMS",
            "settings parameters must be objects",
        ))
    }
}

fn open_folder(path: &Path) -> Result<(), ServiceError> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(path).spawn().map_err(|error| {
        ServiceError::new(
            "DOWNLOAD_SERVICE_OPEN_FOLDER_FAILED",
            format!("cannot open download directory: {error}"),
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;

    #[tokio::test]
    async fn stdout_diagnostics_stay_bounded_after_many_progress_records() {
        let root = tempfile::tempdir().unwrap();
        let service = DownloadService::open(root.path(), root.path().join("unused")).unwrap();
        let output = "[#1 1MiB/2MiB(50%) CN:4 DL:1MiB ETA:1s]\r".repeat(2_000);
        let collected = read_stdout(output.as_bytes(), service, "unused".into())
            .await
            .unwrap();
        assert!(collected.diagnostics.len() <= 16 * 1024);
    }

    #[tokio::test]
    async fn a_truncated_record_cannot_hide_a_veto_and_enable_forwarding() {
        let output = format!(
            "{}Permission denied\n{}",
            "x".repeat(100_000),
            include_str!("../tests/fixtures/aria2-1.37.0/eof.txt")
        );
        let diagnostics = read_stderr(output.as_bytes()).await.unwrap();
        assert!(diagnostics.len() <= 16 * 1024);
        assert!(!should_retry_with_accelerator(
            &AttemptFailure::from_diagnostics(Some(1), diagnostics)
        ));
    }

    #[tokio::test]
    async fn network_signals_and_safe_reasons_survive_text_eviction() {
        let output = format!(
            "{}{}",
            include_str!("../tests/fixtures/aria2-1.37.0/tls.txt"),
            "progress\n".repeat(20_000)
        );
        let diagnostics = read_stderr(output.as_bytes()).await.unwrap();
        assert!(diagnostics.len() <= 16 * 1024);
        let failure = AttemptFailure::from_diagnostics(Some(1), diagnostics);
        assert!(!failure.stderr.contains("SSL/TLS"));
        assert!(should_retry_with_accelerator(&failure));
        assert_eq!(
            failure.user_message(),
            "下载失败：TLS 连接失败，请检查网络后重试"
        );
    }

    #[tokio::test]
    async fn stderr_diagnostics_and_unterminated_records_stay_bounded() {
        for output in ["progress\n".repeat(100_000), "x".repeat(2_000_000)] {
            let collected = read_stderr(output.as_bytes()).await.unwrap();
            assert!(collected.len() <= 16 * 1024);
        }
    }
}
