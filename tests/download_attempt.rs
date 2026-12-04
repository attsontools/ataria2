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
        (
            6,
            "Exception: errorCode=6 Failed to establish connection, cause: Connection refused",
        ),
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

#[test]
fn http_failures_never_forward_even_with_a_network_diagnostic() {
    for diagnostic in [
        "HTTP 503\nConnection timed out",
        "HTTP 401\nConnection timed out",
        "HTTP/1.1 500 Internal Server Error\nConnection timed out",
        "HTTP/2 429 Too Many Requests\nConnection timed out",
        "errorCode=22 The response status is not successful. status=502\nConnection timed out",
        "HTTP response status code 504\nConnection timed out",
    ] {
        assert!(
            !should_retry_with_accelerator(&AttemptFailure::new(Some(7), diagnostic)),
            "{diagnostic}"
        );
    }
}

#[test]
fn a_timeout_filename_is_not_a_network_diagnostic() {
    assert!(!should_retry_with_accelerator(&AttemptFailure::new(
        Some(7),
        "unknown failure: https://github.com/o/r/timeout.zip",
    )));
}

#[test]
fn network_words_in_unknown_file_errors_are_not_diagnostics() {
    for diagnostic in [
        "unknown failure: /tmp/Connection timed out.zip",
        "unknown failure: /tmp/Name resolution for github.com failed: report.txt",
        "unknown failure: /tmp/SSL/TLS handshake failure.log",
        "Exception: errorCode=1 Connection timed out",
    ] {
        assert!(
            !should_retry_with_accelerator(&AttemptFailure::new(Some(7), diagnostic)),
            "{diagnostic}"
        );
    }
}

#[test]
fn recognizes_the_runtime_dns_diagnostic_family() {
    for diagnostic in [
        "Name resolution for github.com failed: Domain name not found",
        "12/04 12:00:00 [ERROR] Name resolution for raw.githubusercontent.com failed: Could not contact DNS servers",
    ] {
        assert!(should_retry_with_accelerator(&AttemptFailure::new(Some(19), diagnostic)), "{diagnostic}");
    }
}

#[test]
fn recognizes_structured_runtime_dns_diagnostics_with_changing_cuids() {
    for diagnostic in [
        "Exception: [AbstractCommand.cc:789] errorCode=19 CUID#1 - Name resolution for github.com failed:Domain name not found",
        "Exception: [AbstractCommand.cc:789] errorCode=19 CUID#42683 - Name resolution for raw.githubusercontent.com failed:Could not contact DNS servers",
    ] {
        assert!(
            should_retry_with_accelerator(&AttemptFailure::new(Some(19), diagnostic)),
            "{diagnostic}"
        );
    }
    for diagnostic in [
        "unknown failure: CUID#1 - Name resolution for github.com failed:Domain name not found",
        "Exception: [AbstractCommand.cc:789] errorCode=19 CUID#abc - Name resolution for github.com failed:Domain name not found",
        "Exception: [AbstractCommand.cc:789] errorCode=1 CUID#1 - Name resolution for github.com failed:Domain name not found",
    ] {
        assert!(
            !should_retry_with_accelerator(&AttemptFailure::new(Some(19), diagnostic)),
            "{diagnostic}"
        );
    }
}

#[test]
fn pinned_runtime_structured_code_one_network_failures_retry() {
    for diagnostic in [
        include_str!("fixtures/aria2-1.37.0/connection.txt"),
        include_str!("fixtures/aria2-1.37.0/tls.txt"),
        include_str!("fixtures/aria2-1.37.0/network.txt"),
        include_str!("fixtures/aria2-1.37.0/eof.txt"),
    ] {
        assert!(
            should_retry_with_accelerator(&AttemptFailure::new(Some(1), diagnostic)),
            "{diagnostic}"
        );
    }
}

#[test]
fn code_one_requires_a_known_structured_runtime_network_diagnostic() {
    for diagnostic in [
        "Connection refused",
        "errorCode=1 SSL/TLS handshake failure: reset",
        "Exception: [DefaultDiskWriter.cc:100] errorCode=1 Failed to open /tmp/SSL/TLS handshake failure.log",
        "Exception: [SocketCore.cc:1019] errorCode=1 unknown failure",
        "Exception: [Other.cc:1] errorCode=1 Got EOF from the server.",
        "Exception: [AbstractCommand.cc:856] errorCode=1 Failed to establish connection, cause: reset\nHTTP 403",
        "Exception: [HttpConnection.cc:156] errorCode=1 Got EOF from the server.\nPermission denied",
        "Exception: [HttpConnection.cc:156] errorCode=1 Got EOF from the server.\nException: [DefaultDiskWriter.cc:200] errorCode=16 Failed to open the file /tmp/file, cause: invalid path",
    ] {
        assert!(!should_retry_with_accelerator(&AttemptFailure::new(Some(1), diagnostic)), "{diagnostic}");
    }
}

#[test]
fn unknown_or_local_nested_errors_veto_even_a_structured_network_failure() {
    let network = include_str!("fixtures/aria2-1.37.0/eof.txt");
    for other in [
        "Exception: [DefaultDiskWriter.cc:100] errorCode=16 file operation failed\n",
        "Exception: [DefaultDiskWriter.cc:100] errorCode=1 unknown file failure\n",
        "Exception: [Unknown.cc:100] errorCode=42 unknown error\n",
    ] {
        assert!(
            !should_retry_with_accelerator(&AttemptFailure::new(
                Some(1),
                format!("{other}{network}")
            )),
            "{other}"
        );
    }
}
