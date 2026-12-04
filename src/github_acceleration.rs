use std::net::{Ipv4Addr, Ipv6Addr};

use crate::ServiceError;

pub const DEFAULT_GITHUB_ACCELERATOR_URL: &str = "https://gh-proxy.com/";

pub fn normalize_accelerator_url(value: &str) -> Result<String, ServiceError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(String::new());
    }
    if https_authority(value).is_none() || value.contains(['?', '#']) {
        return Err(ServiceError::new(
            "DOWNLOAD_SERVICE_INVALID_ACCELERATOR_URL",
            "GitHub accelerator must be an HTTPS URL without credentials, query or fragment",
        ));
    }
    Ok(format!("{}/", value.trim_end_matches('/')))
}

pub fn accelerated_url(original: &str, accelerator: &str) -> Option<String> {
    let authority = https_authority(original)?;
    if !matches!(
        authority,
        "github.com" | "www.github.com" | "raw.githubusercontent.com"
    ) {
        return None;
    }
    let before_fragment = original.split('#').next()?;
    if let Some((_, query)) = before_fragment.split_once('?') {
        if query.split(['&', ';']).any(|parameter| {
            let key = parameter.split('=').next().unwrap_or_default();
            let key = key.to_ascii_lowercase();
            key.contains('%')
                || key.starts_with("x-amz-")
                || key.starts_with("x-goog-")
                || matches!(
                    key.as_str(),
                    "token"
                        | "access_token"
                        | "auth"
                        | "authorization"
                        | "signature"
                        | "sig"
                        | "key"
                        | "api_key"
                        | "apikey"
                )
        }) {
            return None;
        }
    }
    let accelerator = normalize_accelerator_url(accelerator).ok()?;
    if accelerator.is_empty() {
        return None;
    }
    Some(format!("{accelerator}{original}"))
}

fn https_authority(value: &str) -> Option<&str> {
    if value
        .chars()
        .any(|character| character.is_whitespace() || character.is_control() || character == '\\')
    {
        return None;
    }
    let remainder = value.strip_prefix("https://")?;
    let authority = remainder.split(['/', '?', '#']).next()?;
    if !valid_authority(authority) {
        return None;
    }
    Some(authority)
}

fn valid_authority(authority: &str) -> bool {
    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((host, suffix)) = bracketed.split_once(']') else {
            return false;
        };
        return host.parse::<Ipv6Addr>().is_ok()
            && (suffix.is_empty() || suffix.strip_prefix(':').is_some_and(valid_port));
    }
    let (host, port) = authority
        .split_once(':')
        .map_or((authority, None), |(host, port)| (host, Some(port)));
    if port.is_some_and(|port| !valid_port(port)) {
        return false;
    }
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if host
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return host.parse::<Ipv4Addr>().is_ok();
    }
    host.strip_suffix('.')
        .unwrap_or(host)
        .split('.')
        .all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|port| port != 0)
}
