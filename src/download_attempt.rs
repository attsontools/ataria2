use std::sync::OnceLock;

use regex::Regex;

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
    static HTTP_FAILURE: OnceLock<Regex> = OnceLock::new();
    if HTTP_FAILURE
        .get_or_init(|| {
            Regex::new(
                r"\bhttp(?:/\d(?:\.\d)?)?\s+[45]\d\d\b|\bstatus(?:\s+code)?\s*[=:]?\s*[45]\d\d\b|\berrorcode=22\b",
            )
            .expect("HTTP failure regex")
        })
        .is_match(&stderr)
    {
        return false;
    }
    if [
        "http error",
        "http request failed",
        "the response status is not successful",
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
    static RUNTIME_NETWORK_FAILURE: OnceLock<Regex> = OnceLock::new();
    RUNTIME_NETWORK_FAILURE
        .get_or_init(|| {
            Regex::new(concat!(
                r"(?m)(?:^[ \t]*|\berrorcode=(?:2|6|7|19)[ \t]+(?:cuid#[0-9]+[ \t]+-[ \t]+)?|\[error\][ \t]+)",
                r"(?:(?:could not resolve host|name resolution failed|ssl/tls handshake fail(?:ure|ed)",
                r"|connection timed out|network connection was interrupted|connection refused",
                r"|connection reset by peer|failed to establish connection)(?:$|[ \t:,]|\.(?:[ \t]|$))",
                r"|name resolution for [a-z0-9.-]+ failed:|timeout\.[ \t]*$)",
            ))
            .expect("runtime network failure regex")
        })
        .is_match(&stderr)
}
