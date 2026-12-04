use ataria2_service::DownloadService;
#[cfg(unix)]
use ataria2_service::{DownloadEventPayload, DownloadSettings, DownloadStatus, TaskStore};
use serde_json::json;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[tokio::test]
async fn reads_and_updates_github_acceleration_settings() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("aria2c");
    let service = DownloadService::open(root.path(), runtime.clone()).unwrap();
    let initial = service
        .request("download.settings.get", json!({}))
        .await
        .unwrap();
    assert_eq!(
        initial,
        json!({"githubAcceleratorUrl": "https://gh-proxy.com/"})
    );

    let updated = service
        .request(
            "download.settings.update",
            json!({"settings": {"githubAcceleratorUrl": "https://mirror.example/base"}}),
        )
        .await
        .unwrap();
    assert_eq!(
        updated,
        json!({"githubAcceleratorUrl": "https://mirror.example/base/"})
    );
    let reopened = DownloadService::open(root.path(), runtime).unwrap();
    assert_eq!(
        reopened
            .request("download.settings.get", json!({}))
            .await
            .unwrap(),
        updated
    );

    let disabled = service
        .request(
            "download.settings.update",
            json!({"settings": {"githubAcceleratorUrl": ""}}),
        )
        .await
        .unwrap();
    assert_eq!(disabled, json!({"githubAcceleratorUrl": ""}));
}

#[tokio::test]
async fn settings_methods_reject_malformed_payloads_without_changing_saved_settings() {
    let root = tempfile::tempdir().unwrap();
    let service = DownloadService::open(root.path(), root.path().join("aria2c")).unwrap();
    for payload in [json!(null), json!([]), json!({"unexpected": true})] {
        let error = service
            .request("download.settings.get", payload)
            .await
            .unwrap_err();
        assert_eq!(error.code, "DOWNLOAD_SERVICE_INVALID_PARAMS");
    }
    for payload in [
        json!(null),
        json!([]),
        json!([[""]]),
        json!({}),
        json!({"settings": null}),
        json!({"settings": ["https://mirror.example/"]}),
        json!({"settings": {}}),
        json!({"settings": {"githubAcceleratorUrl": 42}}),
        json!({"settings": {"githubAcceleratorUrl": ""}, "unexpected": true}),
        json!({"settings": {"githubAcceleratorUrl": "", "unexpected": true}}),
    ] {
        let error = service
            .request("download.settings.update", payload)
            .await
            .unwrap_err();
        assert_eq!(error.code, "DOWNLOAD_SERVICE_INVALID_PARAMS");
    }
    assert_eq!(
        service
            .request("download.settings.get", json!({}))
            .await
            .unwrap(),
        json!({"githubAcceleratorUrl": "https://gh-proxy.com/"})
    );
}

#[tokio::test]
async fn settings_methods_reject_unsafe_accelerator_urls_without_changing_saved_settings() {
    let root = tempfile::tempdir().unwrap();
    let service = DownloadService::open(root.path(), root.path().join("aria2c")).unwrap();
    for url in [
        "http://mirror.example/",
        "https://user:secret@mirror.example/",
        "https://mirror.example/?token=secret",
        "https://mirror.example/#fragment",
        "not-a-url",
    ] {
        let error = service
            .request(
                "download.settings.update",
                json!({
                    "settings": {"githubAcceleratorUrl": url}
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, "DOWNLOAD_SERVICE_INVALID_PARAMS", "{url}");
    }
    assert_eq!(
        service
            .request("download.settings.get", json!({}))
            .await
            .unwrap(),
        json!({"githubAcceleratorUrl": "https://gh-proxy.com/"})
    );
}

#[cfg(unix)]
fn fallback_service(root: &std::path::Path, accelerator: &str) -> DownloadService {
    let runtime = root.join("aria2c");
    std::fs::write(
        &runtime,
        r#"#!/bin/sh
for argument do
  printf '%s\n' "$argument" >> "$0.args"
  url=$argument
done
printf '%s\n' END >> "$0.args"
printf '%s\n' "$url" >> "$0.urls"
case "$url" in
  https://mirror.example/*proxy-fails*) printf 'Connection timed out\n' >&2; exit 7 ;;
  https://mirror.example/*cancel-proxy*) exec sleep 30 ;;
  https://mirror.example/*) printf '[NOTICE] Download complete: /tmp/downloads/actual.zip\r'; exit 0 ;;
  *cancel-direct*) printf 'Connection timed out\n' >&2; exec sleep 30 ;;
  *http404*) printf 'HTTP 404: resource was not found\n' >&2; exit 3 ;;
  *unknown*) printf 'unknown child failure\n' >&2; exit 7 ;;
  *direct-success*) printf '[NOTICE] Download complete: /tmp/downloads/direct.zip\r'; exit 0 ;;
  *stdout-network*) printf '12/04 12:00:00 [ERROR] CUID#1 - Download aborted.\nException: errorCode=7 Connection timed out\n'; exit 7 ;;
  *stdout-dns*) printf '12/04 12:00:00 [ERROR] CUID#1 - Download aborted.\nException: [AbstractCommand.cc:789] errorCode=19 CUID#1 - Name resolution for github.com failed:Domain name not found\n'; exit 19 ;;
  *stdout-httpfail*) printf 'HTTP 503\n'; printf 'Connection timed out\n' >&2; exit 7 ;;
  *) printf 'Connection timed out\n' >&2; exit 7 ;;
esac
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&runtime, permissions).unwrap();
    let (store, _) = TaskStore::open(root).unwrap();
    store
        .update_settings(&DownloadSettings {
            github_accelerator_url: accelerator.into(),
        })
        .unwrap();
    DownloadService::open(root, runtime).unwrap()
}

#[cfg(unix)]
async fn collect_task_events(
    events: &mut tokio::sync::broadcast::Receiver<DownloadEventPayload>,
) -> Vec<DownloadEventPayload> {
    let mut collected = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let mut collected = Vec::new();
        loop {
            let event = events.recv().await.unwrap();
            let terminal = matches!(
                event.status,
                DownloadStatus::Completed | DownloadStatus::Failed | DownloadStatus::Cancelled
            );
            collected.push(event);
            if terminal {
                break collected;
            }
        }
    })
    .await
    .unwrap();
    while let Ok(Ok(event)) =
        tokio::time::timeout(std::time::Duration::from_millis(50), events.recv()).await
    {
        collected.push(event);
    }
    assert_eq!(
        collected
            .iter()
            .filter(|event| matches!(
                event.status,
                DownloadStatus::Completed | DownloadStatus::Failed | DownloadStatus::Cancelled
            ))
            .count(),
        1
    );
    collected
}

#[cfg(unix)]
async fn start_fallback_task(service: &DownloadService, url: &str) -> String {
    service
        .request(
            "download.tasks.start",
            json!({ "request": {
                "url": url, "downloadDir": "/tmp/downloads", "fileName": "chosen.zip",
                "connections": 4, "split": 8, "minSplitSize": "4M"
            } }),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[cfg(unix)]
#[tokio::test]
async fn github_network_failure_retries_in_the_same_task_with_the_same_arguments() {
    let root = tempfile::tempdir().unwrap();
    let service = fallback_service(root.path(), "https://mirror.example/");
    let mut events = service.subscribe();
    let original = "https://github.com/owner/repo/releases/download/v1/file.zip";
    let id = start_fallback_task(&service, original).await;
    let collected = collect_task_events(&mut events).await;
    assert_eq!(collected.last().unwrap().status, DownloadStatus::Completed);
    assert!(collected.iter().all(|event| event.id == id));
    assert!(collected
        .iter()
        .any(|event| event.status == DownloadStatus::Running
            && event.message.as_deref() == Some("直连失败，正在尝试 GitHub 加速")));
    assert_eq!(
        std::fs::read_to_string(root.path().join("aria2c.urls")).unwrap(),
        "https://github.com/owner/repo/releases/download/v1/file.zip\nhttps://mirror.example/https://github.com/owner/repo/releases/download/v1/file.zip\n"
    );
    let args = std::fs::read_to_string(root.path().join("aria2c.args")).unwrap();
    let attempts: Vec<_> = args.split("END\n").filter(|s| !s.is_empty()).collect();
    assert_eq!(attempts.len(), 2);
    let first: Vec<_> = attempts[0].lines().collect();
    let second: Vec<_> = attempts[1].lines().collect();
    assert_eq!(&first[..first.len() - 1], &second[..second.len() - 1]);
    for required in [
        "--continue=true",
        "--dir=/tmp/downloads",
        "--out=chosen.zip",
        "--split=8",
    ] {
        assert!(first.contains(&required));
    }
    let tasks = service
        .request("download.tasks.list", json!({}))
        .await
        .unwrap();
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(tasks["tasks"][0]["url"], original);
    assert_eq!(tasks["tasks"][0]["status"], "completed");
}

#[cfg(unix)]
#[tokio::test]
async fn runtime_network_diagnostics_on_stdout_trigger_one_fallback() {
    for url in [
        "https://github.com/owner/repo/stdout-network.zip",
        "https://github.com/owner/repo/stdout-dns.zip",
    ] {
        let root = tempfile::tempdir().unwrap();
        let service = fallback_service(root.path(), "https://mirror.example/");
        let mut events = service.subscribe();
        let id = start_fallback_task(&service, url).await;
        let collected = collect_task_events(&mut events).await;
        assert_eq!(
            collected.last().unwrap().status,
            DownloadStatus::Completed,
            "{url}"
        );
        assert!(collected.iter().all(|event| event.id == id));
        assert_eq!(
            std::fs::read_to_string(root.path().join("aria2c.urls")).unwrap(),
            format!("{url}\nhttps://mirror.example/{url}\n")
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn ineligible_or_non_network_failures_never_forward_to_the_accelerator() {
    for (url, accelerator) in [
        ("https://example.com/file.zip", "https://mirror.example/"),
        (
            "https://github.com/owner/repo/file.zip?token=secret",
            "https://mirror.example/",
        ),
        (
            "https://user:secret@github.com/owner/repo/file.zip",
            "https://mirror.example/",
        ),
        ("https://github.com/owner/repo/file.zip", ""),
        (
            "https://github.com/owner/repo/http404.zip",
            "https://mirror.example/",
        ),
        (
            "https://github.com/owner/repo/unknown.zip",
            "https://mirror.example/",
        ),
        (
            "https://github.com/owner/repo/stdout-httpfail.zip",
            "https://mirror.example/",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let service = fallback_service(root.path(), accelerator);
        let mut events = service.subscribe();
        start_fallback_task(&service, url).await;
        let collected = collect_task_events(&mut events).await;
        assert_eq!(
            collected.last().unwrap().status,
            DownloadStatus::Failed,
            "{url}"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("aria2c.urls")).unwrap(),
            format!("{url}\n")
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn failed_accelerator_attempt_is_terminal_without_further_retries() {
    let root = tempfile::tempdir().unwrap();
    let service = fallback_service(root.path(), "https://mirror.example/");
    let mut events = service.subscribe();
    start_fallback_task(&service, "https://github.com/owner/repo/proxy-fails.zip").await;
    let collected = collect_task_events(&mut events).await;
    assert_eq!(collected.last().unwrap().status, DownloadStatus::Failed);
    assert_eq!(
        std::fs::read_to_string(root.path().join("aria2c.urls"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cancelled_direct_download_never_starts_the_accelerator() {
    let root = tempfile::tempdir().unwrap();
    let service = fallback_service(root.path(), "https://mirror.example/");
    let mut events = service.subscribe();
    let id = start_fallback_task(&service, "https://github.com/owner/repo/cancel-direct.zip").await;
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !root.path().join("aria2c.urls").exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    service
        .request("download.tasks.cancel", json!({"id": id}))
        .await
        .unwrap();
    let collected = collect_task_events(&mut events).await;
    assert_eq!(collected.last().unwrap().status, DownloadStatus::Cancelled);
    assert_eq!(
        std::fs::read_to_string(root.path().join("aria2c.urls"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[cfg(unix)]
#[tokio::test]
async fn successful_direct_download_never_starts_the_accelerator() {
    let root = tempfile::tempdir().unwrap();
    let service = fallback_service(root.path(), "https://mirror.example/");
    let mut events = service.subscribe();
    start_fallback_task(&service, "https://github.com/owner/repo/direct-success.zip").await;
    let collected = collect_task_events(&mut events).await;
    let terminal = collected.last().unwrap();
    assert_eq!(terminal.status, DownloadStatus::Completed);
    assert_eq!(
        terminal.local_path.as_deref(),
        Some("/tmp/downloads/direct.zip")
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("aria2c.urls"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[cfg(unix)]
#[tokio::test]
async fn accelerator_attempt_can_be_cancelled_without_another_attempt() {
    let root = tempfile::tempdir().unwrap();
    let service = fallback_service(root.path(), "https://mirror.example/");
    let mut events = service.subscribe();
    let id = start_fallback_task(&service, "https://github.com/owner/repo/cancel-proxy.zip").await;
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let urls = std::fs::read_to_string(root.path().join("aria2c.urls")).unwrap_or_default();
            if urls.lines().count() == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    service
        .request("download.tasks.cancel", json!({ "id": id }))
        .await
        .unwrap();
    let collected = collect_task_events(&mut events).await;
    assert_eq!(collected.last().unwrap().status, DownloadStatus::Cancelled);
    assert_eq!(
        std::fs::read_to_string(root.path().join("aria2c.urls"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

#[cfg(unix)]
#[tokio::test]
async fn missing_runtime_emits_one_failed_event_without_attempting_a_proxy() {
    let root = tempfile::tempdir().unwrap();
    let service = DownloadService::open(root.path(), root.path().join("missing-engine")).unwrap();
    let mut events = service.subscribe();
    start_fallback_task(&service, "https://github.com/owner/repo/file.zip").await;
    let collected = collect_task_events(&mut events).await;
    let terminal = collected.last().unwrap();
    assert_eq!(terminal.status, DownloadStatus::Failed);
    assert!(terminal
        .message
        .as_deref()
        .unwrap()
        .starts_with("下载引擎启动失败"));
    assert!(!collected
        .iter()
        .any(|event| event.message.as_deref() == Some("直连失败，正在尝试 GitHub 加速")));
}

#[tokio::test]
async fn task_list_is_exposed_through_the_public_service_method() {
    let root = tempfile::tempdir().unwrap();
    let service = DownloadService::open(root.path(), root.path().join("aria2c")).unwrap();

    let result = service
        .request("download.tasks.list", json!({}))
        .await
        .unwrap();

    assert_eq!(result, json!({ "tasks": [] }));
}

#[tokio::test]
async fn default_download_directory_is_exposed_through_the_service() {
    let root = tempfile::tempdir().unwrap();
    let service = DownloadService::open(root.path(), root.path().join("aria2c")).unwrap();

    let result = service
        .request("download.defaultDirectory", json!({}))
        .await
        .unwrap();

    assert!(result["path"].as_str().is_some_and(|path| !path.is_empty()));
}

#[cfg(unix)]
#[tokio::test]
async fn starting_a_download_persists_and_broadcasts_terminal_state() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("aria2c");
    std::fs::write(
        &runtime,
        "#!/bin/sh\nprintf '[#1 1MiB/2MiB(50%%) CN:4 DL:2MiB ETA:1s]\\r'\nprintf '11/14 10:00:00 [NOTICE] Download complete: /tmp/downloads/file.zip\\r'\n",
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&runtime, permissions).unwrap();
    let service = DownloadService::open(root.path(), runtime).unwrap();
    let mut events = service.subscribe();

    let started = service
        .request(
            "download.tasks.start",
            json!({
                "request": {
                    "url": "https://example.com/file.zip",
                    "downloadDir": "/tmp/downloads",
                    "fileName": "file.zip",
                    "connections": 4,
                    "split": 8,
                    "minSplitSize": "4M"
                }
            }),
        )
        .await
        .unwrap();
    let id = started["id"].as_str().unwrap().to_string();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.id == id && event.status.as_str() == "completed" {
                break event;
            }
        }
    })
    .await
    .unwrap();

    assert_eq!(completed.progress, 100.0);
    assert_eq!(
        completed.local_path.as_deref(),
        Some("/tmp/downloads/file.zip")
    );
    let listed = service
        .request("download.tasks.list", json!({}))
        .await
        .unwrap();
    assert_eq!(listed["tasks"][0]["status"], "completed");
    assert_eq!(listed["tasks"][0]["progress"], 100.0);
}

#[cfg(unix)]
#[tokio::test]
async fn running_download_can_be_cancelled_through_the_service() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("aria2c");
    std::fs::write(&runtime, "#!/bin/sh\nsleep 30\n").unwrap();
    let mut permissions = std::fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&runtime, permissions).unwrap();
    let service = DownloadService::open(root.path(), runtime).unwrap();
    let mut events = service.subscribe();
    let started = service
        .request(
            "download.tasks.start",
            json!({ "request": { "url": "https://example.com/large.iso", "downloadDir": "/tmp" } }),
        )
        .await
        .unwrap();
    let id = started["id"].as_str().unwrap();

    let result = service
        .request("download.tasks.cancel", json!({ "id": id }))
        .await
        .unwrap();

    assert_eq!(result, json!({ "cancelled": true }));
    let cancelled = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.id == id && event.status.as_str() == "cancelled" {
                break event;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(cancelled.message.as_deref(), Some("已取消下载任务"));
}

#[cfg(unix)]
#[tokio::test]
async fn completed_downloads_can_be_cleared_from_history() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("aria2c");
    std::fs::write(&runtime, "#!/bin/sh\nexit 0\n").unwrap();
    let mut permissions = std::fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&runtime, permissions).unwrap();
    let service = DownloadService::open(root.path(), runtime).unwrap();
    let mut events = service.subscribe();
    let started = service
        .request(
            "download.tasks.start",
            json!({ "request": { "url": "https://example.com/done.zip", "downloadDir": "/tmp" } }),
        )
        .await
        .unwrap();
    let id = started["id"].as_str().unwrap().to_string();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.id == id && event.status.as_str() == "completed" {
                break;
            }
        }
    })
    .await
    .unwrap();

    let result = service
        .request("download.tasks.clearCompleted", json!({}))
        .await
        .unwrap();

    assert_eq!(result, json!({ "count": 1 }));
    assert_eq!(
        service
            .request("download.tasks.list", json!({}))
            .await
            .unwrap(),
        json!({ "tasks": [] })
    );
}

#[cfg(unix)]
#[tokio::test]
async fn task_must_be_terminal_before_it_can_be_deleted() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("aria2c");
    std::fs::write(&runtime, "#!/bin/sh\nsleep 30\n").unwrap();
    let mut permissions = std::fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&runtime, permissions).unwrap();
    let service = DownloadService::open(root.path(), runtime).unwrap();
    let mut events = service.subscribe();
    let started = service
        .request(
            "download.tasks.start",
            json!({ "request": { "url": "https://example.com/delete.iso", "downloadDir": "/tmp" } }),
        )
        .await
        .unwrap();
    let id = started["id"].as_str().unwrap();

    let error = service
        .request("download.tasks.delete", json!({ "id": id }))
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "DOWNLOAD_SERVICE_TASK_ACTIVE");
    service
        .request("download.tasks.cancel", json!({ "id": id }))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.id == id && event.status.as_str() == "cancelled" {
                break;
            }
        }
    })
    .await
    .unwrap();

    assert_eq!(
        service
            .request("download.tasks.delete", json!({ "id": id }))
            .await
            .unwrap(),
        json!({ "deleted": true })
    );
}
