use std::sync::OnceLock;

use regex::Regex;

const DIAGNOSTIC_LIMIT: usize = 16 * 1024;
const UNKNOWN_FAILURE: &str = "下载失败，请检查下载地址、网络和保存目录后重试";

#[derive(Debug)]
pub struct AttemptFailure {
    pub exit_code: Option<i32>,
    pub stderr: String,
    summary: DiagnosticSummary,
}

impl AttemptFailure {
    pub fn new(exit_code: Option<i32>, stderr: impl Into<String>) -> Self {
        let mut diagnostics = Diagnostics::default();
        diagnostics.push(&stderr.into(), false);
        Self::from_diagnostics(exit_code, diagnostics)
    }

    pub(crate) fn from_diagnostics(exit_code: Option<i32>, diagnostics: Diagnostics) -> Self {
        Self {
            exit_code,
            stderr: diagnostics.text,
            summary: diagnostics.summary,
        }
    }

    pub fn user_message(&self) -> String {
        self.summary
            .reason
            .map(FailureReason::message)
            .unwrap_or_else(|| UNKNOWN_FAILURE.to_string())
    }
}

#[derive(Debug, Default)]
struct DiagnosticSummary {
    veto: bool,
    structured_network: bool,
    legacy_network: bool,
    reason: Option<FailureReason>,
}

#[derive(Debug, Default)]
pub(crate) struct Diagnostics {
    text: String,
    summary: DiagnosticSummary,
}

impl Diagnostics {
    pub(crate) fn push(&mut self, text: &str, truncated: bool) {
        // Classification survives eviction of diagnostic text, including a truncated record.
        self.summary.veto |= truncated || has_veto(text);
        for line in text.lines() {
            let structured = raw_network_failure(Some(1), line);
            let legacy = raw_network_failure(Some(7), line);
            self.summary.structured_network |= structured;
            self.summary.legacy_network |= legacy;
            if let Some(reason) = diagnostic_reason(line, structured || legacy) {
                self.retain_reason(reason);
            }
        }
        self.append_bounded(text);
    }

    fn append_bounded(&mut self, text: &str) {
        let mut start = text.len().saturating_sub(DIAGNOSTIC_LIMIT);
        while !text.is_char_boundary(start) {
            start += 1;
        }
        let text = &text[start..];
        let mut discard = (self.text.len() + text.len()).saturating_sub(DIAGNOSTIC_LIMIT);
        while !self.text.is_char_boundary(discard) {
            discard += 1;
        }
        self.text.drain(..discard);
        self.text.push_str(text);
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.summary.veto |= other.summary.veto;
        self.summary.structured_network |= other.summary.structured_network;
        self.summary.legacy_network |= other.summary.legacy_network;
        if let Some(reason) = other.summary.reason {
            self.retain_reason(reason);
        }
        self.append_bounded(&other.text);
    }

    fn retain_reason(&mut self, reason: FailureReason) {
        if self
            .summary
            .reason
            .is_none_or(|old| reason.priority() >= old.priority())
        {
            self.summary.reason = Some(reason);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.text.len()
    }
}

pub fn should_retry_with_accelerator(failure: &AttemptFailure) -> bool {
    !failure.summary.veto
        && match failure.exit_code {
            Some(1) => failure.summary.structured_network,
            Some(2 | 6 | 7 | 19) => {
                failure.summary.legacy_network || failure.summary.structured_network
            }
            _ => false,
        }
}

fn has_veto(text: &str) -> bool {
    let stderr = text.to_ascii_lowercase();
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
        return true;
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
        "failed to open the file",
        "failed to write into the file",
        "failed to write into the segment file",
    ]
    .iter()
    .any(|signal| stderr.contains(signal))
    {
        return true;
    }
    static ERROR_CODE: OnceLock<Regex> = OnceLock::new();
    static URI_WRAPPER: OnceLock<Regex> = OnceLock::new();
    let codes =
        ERROR_CODE.get_or_init(|| Regex::new(r"\berrorcode=([0-9]+)\b").expect("error code regex"));
    let wrapper = URI_WRAPPER.get_or_init(|| {
        Regex::new(
            r"^[ \t]*(?:Exception: |-> )\[AbstractCommand\.cc:[0-9]+\] errorCode=1 URI=https://",
        )
        .expect("URI wrapper regex")
    });
    for line in text.lines() {
        for captures in codes.captures_iter(&line.to_ascii_lowercase()) {
            match &captures[1] {
                "2" | "6" | "7" | "19" => {}
                "1" if structured_network_failure(line) || wrapper.is_match(line) => {}
                _ => return true,
            }
        }
    }
    false
}

#[derive(Clone, Copy, Debug)]
enum FailureReason {
    EngineUnavailable,
    Permission,
    DiskFull,
    FileAccess,
    Http(u16),
    Dns,
    Tls,
    Timeout,
    Interrupted,
    Connection,
    MissingResource,
}

impl FailureReason {
    fn priority(self) -> u8 {
        match self {
            Self::EngineUnavailable => 6,
            Self::Permission | Self::DiskFull => 5,
            Self::FileAccess => 4,
            Self::Http(_) => 3,
            _ => 2,
        }
    }

    fn message(self) -> String {
        match self {
            Self::EngineUnavailable => "下载引擎启动失败，请重新安装应用后重试",
            Self::Permission => "下载失败：保存目录无写入权限，请选择其他目录",
            Self::DiskFull => "下载失败：磁盘空间不足，请清理空间后重试",
            Self::FileAccess => "下载失败：无法读写下载文件，请检查保存目录",
            Self::Http(status) => {
                let action = match status {
                    401 | 403 => "请检查资源访问权限或下载地址",
                    404 | 410 => "请检查下载地址或资源是否已删除",
                    _ => "请稍后重试",
                };
                return format!("下载失败：HTTP {status}，{action}");
            }
            Self::Dns => "下载失败：域名解析失败，请检查网络或 DNS 设置",
            Self::Tls => "下载失败：TLS 连接失败，请检查网络后重试",
            Self::Timeout => "下载失败：连接超时，请检查网络后重试",
            Self::Interrupted => "下载失败：网络连接中断，请重试",
            Self::Connection => "下载失败：无法建立连接，请检查网络后重试",
            Self::MissingResource => "下载失败：资源不存在，请检查下载地址",
        }
        .to_string()
    }
}

fn diagnostic_reason(text: &str, network: bool) -> Option<FailureReason> {
    let diagnostic = text.to_ascii_lowercase();
    if diagnostic.starts_with("下载引擎启动失败") {
        return Some(FailureReason::EngineUnavailable);
    }
    if diagnostic.contains("permission denied") {
        return Some(FailureReason::Permission);
    }
    if diagnostic.contains("no space left") {
        return Some(FailureReason::DiskFull);
    }
    if diagnostic.contains("failed to open the file")
        || diagnostic.contains("failed to write into the file")
        || diagnostic.contains("failed to write into the segment file")
    {
        return Some(FailureReason::FileAccess);
    }
    static HTTP_STATUS: OnceLock<Regex> = OnceLock::new();
    if let Some(captures) = HTTP_STATUS.get_or_init(|| {
        Regex::new(r"\bhttp(?:/\d(?:\.\d)?)?\s+([45]\d\d)\b|\bstatus(?:\s+code)?\s*[=:]?\s*([45]\d\d)\b").expect("HTTP status regex")
    }).captures(&diagnostic) {
        let status = captures.get(1).or_else(|| captures.get(2))?.as_str().parse().ok()?;
        return Some(FailureReason::Http(status));
    }
    if network {
        return Some(
            if diagnostic.contains("name resolution")
                || diagnostic.contains("could not resolve host")
            {
                FailureReason::Dns
            } else if diagnostic.contains("ssl/tls handshake") {
                FailureReason::Tls
            } else if diagnostic.contains("timed out") || diagnostic.contains("timeout.") {
                FailureReason::Timeout
            } else if diagnostic.contains("got eof")
                || diagnostic.contains("network problem has occurred")
                || diagnostic.contains("interrupted")
                || diagnostic.contains("connection reset by peer")
            {
                FailureReason::Interrupted
            } else {
                FailureReason::Connection
            },
        );
    }
    if diagnostic.contains("resource not found") || diagnostic.contains("resource was not found") {
        return Some(FailureReason::MissingResource);
    }
    None
}

fn raw_network_failure(exit_code: Option<i32>, text: &str) -> bool {
    if !matches!(exit_code, Some(1 | 2 | 6 | 7 | 19)) {
        return false;
    }
    if has_veto(text) {
        return false;
    }
    let stderr = text.to_ascii_lowercase();
    if exit_code == Some(1) {
        return structured_network_failure(text);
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

fn structured_network_failure(text: &str) -> bool {
    static STRUCTURED_NETWORK_FAILURE: OnceLock<Regex> = OnceLock::new();
    STRUCTURED_NETWORK_FAILURE
            .get_or_init(|| {
                Regex::new(concat!(
                    r"(?m)^[ \t]*(?:Exception: |-> )\[(?:",
                    r"AbstractCommand\.cc:[0-9]+\] (?:errNum=[0-9]+ )?errorCode=1 (?:Failed to establish connection, cause:|Network problem has occurred\. cause:)",
                    r"|SocketCore\.cc:[0-9]+\] (?:errNum=[0-9]+ )?errorCode=1 SSL/TLS handshake failure:",
                    r"|HttpConnection\.cc:[0-9]+\] (?:errNum=[0-9]+ )?errorCode=1 Got EOF from the server\.(?:[ \t]*$))",
                ))
                .expect("structured runtime network failure regex")
            })
            .is_match(text)
}
