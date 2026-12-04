use ataria2_service::{should_retry_with_accelerator, AttemptFailure};

#[test]
fn retries_only_network_failures() {
    for (code, stderr) in [
        (6, "Could not resolve host"),
        (7, "SSL/TLS handshake failure"),
        (7, "Connection timed out"),
        (7, "network connection was interrupted"),
        (2, "Timeout."),
        (19, "Name resolution failed"),
        (6, "Connection refused"),
        (6, "Connection reset by peer"),
        (6, "Failed to establish connection"),
    ] {
        assert!(
            should_retry_with_accelerator(&AttemptFailure::new(Some(code), stderr)),
            "{code}: {stderr}"
        );
    }
    for (code, stderr) in [
        (Some(3), "resource was not found"),
        (Some(22), "HTTP 403"),
        (None, "unknown child process failure"),
        (Some(7), "download failed"),
        (Some(1), "Connection timed out"),
        (Some(0), "Connection timed out"),
        (None, "Could not resolve host"),
        (Some(7), "HTTP 404: resource was not found"),
        (Some(7), "HTTP 403\nConnection timed out"),
        (
            Some(7),
            "errorCode=3 Resource not found\nConnection timed out",
        ),
        (Some(7), "No space left on device\nConnection timed out"),
        (Some(7), "Permission denied\nConnection timed out"),
    ] {
        assert!(
            !should_retry_with_accelerator(&AttemptFailure::new(code, stderr)),
            "{code:?}: {stderr}"
        );
    }
}
