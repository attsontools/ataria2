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
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(authority)
}
