#[derive(Debug)]
pub struct AttemptFailure {
    pub exit_code: Option<i32>,
    pub stderr: String,
}

impl AttemptFailure {
    pub fn new(exit_code: Option<i32>, stderr: impl Into<String>) -> Self {
        Self {
            exit_code,
            stderr: stderr.into(),
        }
    }
}

pub fn should_retry_with_accelerator(failure: &AttemptFailure) -> bool {
    if !matches!(failure.exit_code, Some(2 | 6 | 7 | 19)) {
        return false;
    }
    let stderr = failure.stderr.to_ascii_lowercase();
    if [
        "http 403",
        "http 404",
        "status=403",
        "status=404",
        "resource not found",
        "resource was not found",
        "permission denied",
        "no space left",
        "authorization failed",
    ]
    .iter()
    .any(|signal| stderr.contains(signal))
    {
        return false;
    }
    [
        "could not resolve host",
        "name resolution failed",
        "ssl/tls handshake failure",
        "ssl/tls handshake failed",
        "connection timed out",
        "timeout.",
        "network connection was interrupted",
        "connection refused",
        "connection reset by peer",
        "failed to establish connection",
    ]
    .iter()
    .any(|signal| stderr.contains(signal))
}
