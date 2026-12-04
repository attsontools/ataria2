use ataria2_service::{accelerated_url, normalize_accelerator_url};

#[test]
fn accelerates_public_github_urls() {
    let original = "https://github.com/owner/repo/releases/download/v1/file.zip";
    assert_eq!(
        accelerated_url(original, "https://gh-proxy.com/").as_deref(),
        Some("https://gh-proxy.com/https://github.com/owner/repo/releases/download/v1/file.zip")
    );
}

#[test]
fn accelerates_only_exact_public_github_hosts() {
    for (original, expected) in [
        (
            "https://www.github.com/owner/repo/archive/main.zip",
            "https://gh-proxy.com/https://www.github.com/owner/repo/archive/main.zip",
        ),
        (
            "https://raw.githubusercontent.com/owner/repo/main/file?raw=true",
            "https://gh-proxy.com/https://raw.githubusercontent.com/owner/repo/main/file?raw=true",
        ),
    ] {
        assert_eq!(
            accelerated_url(original, "https://gh-proxy.com/").as_deref(),
            Some(expected)
        );
    }
    for original in [
        "https://example.com/file.zip",
        "https://github.com.example.com/file.zip",
        "https://GITHUB.COM/owner/repo/file.zip",
        "https://github.com:443/owner/repo/file.zip",
        "http://github.com/owner/repo/file.zip",
        "ftp://github.com/owner/repo/file.zip",
        "https://github.com\\@example.com/file.zip",
        "https://github.com/owner/repo/file with space.zip",
    ] {
        assert_eq!(
            accelerated_url(original, "https://gh-proxy.com/"),
            None,
            "{original}"
        );
    }
}

#[test]
fn does_not_accelerate_credentials_or_sensitive_queries() {
    for url in [
        "https://user:secret@github.com/owner/repo/file.zip",
        "https://github.com/owner/repo/file.zip?token=secret",
        "https://raw.githubusercontent.com/owner/repo/main/file?X-Amz-Signature=secret",
        "https://github.com/owner/repo/file.zip?raw=true&ACCESS_TOKEN=secret",
        "https://github.com/owner/repo/file.zip?Signature=secret",
        "https://github.com/owner/repo/file.zip?auth=secret",
        "https://github.com/owner/repo/file.zip?api_key=secret",
        "https://github.com/owner/repo/file.zip?%74oken=secret",
    ] {
        assert_eq!(accelerated_url(url, "https://gh-proxy.com/"), None, "{url}");
    }
}

#[test]
fn normalizes_https_accelerators_and_rejects_unsafe_values() {
    assert_eq!(
        normalize_accelerator_url(" https://mirror.example/prefix ").unwrap(),
        "https://mirror.example/prefix/"
    );
    assert_eq!(normalize_accelerator_url("").unwrap(), "");
    assert_eq!(normalize_accelerator_url("  ").unwrap(), "");
    assert_eq!(
        normalize_accelerator_url("https://mirror.example/prefix///").unwrap(),
        "https://mirror.example/prefix/"
    );
    for value in [
        "http://mirror.example/",
        "https://user@mirror.example/",
        "https://mirror.example/?token=secret",
        "https://mirror.example/#fragment",
        "https:///prefix",
        "https://mirror.example/pre fix",
        "https://mirror.example/\npath",
        "https://mirror.example\\@other.example/",
    ] {
        assert!(normalize_accelerator_url(value).is_err(), "{value}");
    }
}

#[test]
fn skips_disabled_or_invalid_accelerators() {
    let original = "https://github.com/owner/repo/file.zip";
    for accelerator in [
        "",
        " ",
        "http://mirror.example/",
        "https://user@mirror.example/",
    ] {
        assert_eq!(accelerated_url(original, accelerator), None);
    }
    assert_eq!(
        accelerated_url(original, " https://mirror.example/base ").as_deref(),
        Some("https://mirror.example/base/https://github.com/owner/repo/file.zip")
    );
}

#[test]
fn accelerator_authorities_require_valid_hosts_ports_and_ipv6_brackets() {
    for value in [
        "https://:443/",
        "https://[]/",
        "https://mirror.example:invalid/",
        "https://mirror.example:/",
        "https://mirror.example:0/",
        "https://mirror.example:65536/",
        "https://mirror.example:-1/",
        "https://mirror.example:+443/",
        "https://[::1/",
        "https://::1/",
        "https://[::1]garbage/",
        "https://[::1]:bad/",
        "https://[not-ip]/",
        "https://a..example/",
        "https://mirror.example../",
        "https://-mirror.example/",
        "https://mirror_.example/",
        "https://mirror.example]/",
        "https://256.256.256.256/",
        "https://%65xample.com/",
    ] {
        assert!(normalize_accelerator_url(value).is_err(), "{value}");
    }
    for value in [
        "https://mirror.example:443/base",
        "https://127.0.0.1:8443/base",
        "https://[::1]/base",
        "https://[2001:db8::1]:65535/base",
        "https://localhost/base",
    ] {
        assert_eq!(
            normalize_accelerator_url(value).unwrap(),
            format!("{value}/")
        );
    }
}
