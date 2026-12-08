//! Credential-scoped device telemetry. Never use the generic TLS fallback
//! or raw rendezvous HTTP proxy for a credential-bearing request.
use hbb_common::ResultType;
use std::time::Duration;

pub(crate) struct Response {
    pub status: u16,
    pub body: String,
    pub retry_after: Option<Duration>,
}

const API_HOST: &str = "rustdesk-api.catmak.name";
const MAX_RETRY_AFTER: u64 = 900;
const PATHS: &[&str] = &[
    "/api/heartbeat", "/api/sysinfo", "/api/sysinfo_ver",
    "/api/audit/conn", "/api/audit/file", "/api/audit/alarm",
];

fn allowed_url(value: &str) -> bool {
    let Ok(parsed) = url::Url::parse(value) else { return false; };
    parsed.scheme() == "https"
        && parsed.host_str() == Some(API_HOST)
        && parsed.port_or_known_default() == Some(443)
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && PATHS.contains(&parsed.path())
        // Exact spelling also rejects encoded/dot segments and userinfo tricks.
        && (value == format!("https://{}{}", API_HOST, parsed.path())
            || value == format!("https://{}:443{}", API_HOST, parsed.path()))
}

fn valid_token(value: &str) -> bool {
    (value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit()))
        || (value.len() == 43 && value.bytes().all(|c|
            c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
}

fn retry_after(value: &str) -> Option<Duration> {
    let seconds = value.trim().parse::<u64>().ok().or_else(|| {
        let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
        Some((at.timestamp() - chrono::Utc::now().timestamp()).max(0) as u64)
    })?;
    Some(Duration::from_secs(seconds.min(MAX_RETRY_AFTER)))
}

pub(crate) fn jitter() -> Duration {
    Duration::from_secs(u64::from(uuid::Uuid::new_v4().as_bytes()[0] % 11))
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use hbb_common::{
        bail,
        config::{Config, Socks5Server},
        proxy::{Proxy, ProxyScheme},
    };
    use reqwest::{Client, header::{HeaderValue, AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER}};
    use std::{sync::Mutex, time::Instant};

    const TOKEN: Option<&str> = option_env!("CATDESK_API_TOKEN");
    // Cache the strict client for connection reuse, and replace it if proxy
    // configuration changes. Do not reuse the generic client's TLS cache.
    static CLIENT: Mutex<Option<(Option<Socks5Server>, Client)>> = Mutex::new(None);
    static AUTH_COOLDOWN: Mutex<Option<(Instant, u16)>> = Mutex::new(None);

    fn client() -> ResultType<Client> {
        let conf = Config::get_socks();
        let mut cache = CLIENT.lock().map_err(|_| hbb_common::anyhow::anyhow!("API client unavailable"))?;
        if let Some((previous, client)) = cache.as_ref() {
            if previous == &conf {
                return Ok(client.clone());
            }
        }
        let mut builder = Client::builder()
            .use_rustls_tls()
            .https_only(true)
            .danger_accept_invalid_certs(false)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(12));
        if let Some(ref conf) = conf {
            let proxy = Proxy::from_conf(conf, None)
                .map_err(|_| hbb_common::anyhow::anyhow!("Invalid API proxy configuration"))?;
            let mut p = match &proxy.intercept {
                ProxyScheme::Http { host, .. } => reqwest::Proxy::all(format!("http://{}", host)),
                ProxyScheme::Https { host, .. } => reqwest::Proxy::all(format!("https://{}", host)),
                ProxyScheme::Socks5 { addr, .. } => reqwest::Proxy::all(format!("socks5://{}", addr)),
            }.map_err(|_| hbb_common::anyhow::anyhow!("Invalid API proxy configuration"))?;
            if let Some(auth) = proxy.intercept.maybe_auth() {
                if !auth.username().is_empty() && !auth.password().is_empty() {
                    p = p.basic_auth(auth.username(), auth.password());
                }
            }
            builder = builder.proxy(p);
        }
        let client = builder.build().map_err(|_| hbb_common::anyhow::anyhow!("Cannot initialize strict API client"))?;
        *cache = Some((conf, client.clone()));
        Ok(client)
    }

    pub(super) async fn post(url: String, body: String) -> ResultType<Response> {
        if !allowed_url(&url) {
            bail!("Managed API destination not allowed");
        }
        let Some(token) = TOKEN.filter(|v| valid_token(v)) else {
            // No anonymous fallback, even for a developer build.
            return Ok(Response { status: 401, body: String::new(),
                retry_after: Some(Duration::from_secs(300)) });
        };
        {
            let guard = AUTH_COOLDOWN.lock().map_err(|_| hbb_common::anyhow::anyhow!("API auth state unavailable"))?;
            if let Some((until, status)) = *guard {
                if let Some(remaining) = until.checked_duration_since(Instant::now()) {
                    return Ok(Response { status, body: String::new(), retry_after: Some(remaining) });
                }
            }
        }
        let mut auth = HeaderValue::from_str(&format!("Bearer {}", token))
            .map_err(|_| hbb_common::anyhow::anyhow!("Invalid API credential format"))?;
        auth.set_sensitive(true);
        let mut response = client()?.post(&url)
            .header(AUTHORIZATION, auth)
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send().await.map_err(|_| hbb_common::anyhow::anyhow!("Strict HTTPS API request failed"))?;
        let status = response.status().as_u16();
        let mut after = response.headers().get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok()).and_then(retry_after);
        if status == 401 || status == 403 {
            let delay = after.unwrap_or(Duration::from_secs(300))
                .max(Duration::from_secs(300)) + jitter();
            after = Some(delay);
            if let Ok(mut guard) = AUTH_COOLDOWN.lock() {
                *guard = Some((Instant::now() + delay, status));
            }
        }
        // Do not parse errors as successful control messages or log untrusted
        // response bodies (which could echo the credential).
        if !(200..300).contains(&status) {
            return Ok(Response { status, body: String::new(), retry_after: after });
        }
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await
            .map_err(|_| hbb_common::anyhow::anyhow!("Managed API response read failed"))? {
            if data.len().saturating_add(chunk.len()) > 256 * 1024 {
                bail!("Managed API response too large");
            }
            data.extend_from_slice(&chunk);
        }
        let body = String::from_utf8(data).map_err(|_| hbb_common::anyhow::anyhow!("Invalid API response encoding"))?;
        if body.contains(token) {
            bail!("Managed API response contains credential");
        }
        Ok(Response { status, body, retry_after: after })
    }
}

pub(crate) async fn post(url: String, body: String) -> ResultType<Response> {
    #[cfg(target_os = "windows")]
    { windows::post(url, body).await }
    #[cfg(not(target_os = "windows"))]
    {
        let (status, body) = crate::post_request_with_status(url, body, "").await?;
        Ok(Response { status, body, retry_after: None })
    }
}

/// Heartbeat/system-information failures must not be parsed as success.
/// Apply a bounded cooldown across the sync loop without changing its
/// normal 15-second/3-second schedule.
pub(crate) async fn sync_post(
    url: String, body: String, blocked_until: &mut Option<hbb_common::tokio::time::Instant>,
) -> ResultType<String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = blocked_until;
        return crate::post_request(url, body, "").await;
    }
    #[cfg(target_os = "windows")]
    {
    let response = post(url, body).await?;
    if (200..300).contains(&response.status) {
        return Ok(response.body);
    }
    if matches!(response.status, 401 | 403 | 429) {
        let minimum = Duration::from_secs(if response.status == 429 { 1 } else { 300 });
        let default = Duration::from_secs(if response.status == 429 { 60 } else { 300 });
        let delay = response.retry_after.unwrap_or(default).max(minimum) + jitter();
        *blocked_until = Some(hbb_common::tokio::time::Instant::now() + delay);
    }
    hbb_common::bail!("Managed API HTTP {}", response.status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_destination_only() {
        for path in PATHS {
            assert!(allowed_url(&format!("https://{}{}", API_HOST, path)));
            assert!(allowed_url(&format!("https://{}:443{}", API_HOST, path)));
        }
        for url in [
            "http://rustdesk-api.catmak.name/api/heartbeat",
            "https://rustdesk-api.catmak.name:444/api/heartbeat",
            "https://rustdesk-api.catmak.name.evil.test/api/heartbeat",
            "https://rustdesk-api.catmak.name@evil.test/api/heartbeat",
            "https://user@rustdesk-api.catmak.name/api/heartbeat",
            "https://rustdesk-api.catmak.name/api/audits/conn",
            "https://rustdesk-api.catmak.name/api/audit/other",
            "https://rustdesk-api.catmak.name/api/heartbeat?x=1",
            "https://rustdesk-api.catmak.name/api/heartbeat#x",
            "https://rustdesk-api.catmak.name/api/x/../heartbeat",
        ] { assert!(!allowed_url(url), "unexpected accepted destination"); }
    }
    #[test]
    fn token_format_and_retry_bounds() {
        assert!(valid_token(&"a".repeat(64)));
        assert!(valid_token(&"Z".repeat(43)));
        assert!(!valid_token(""));
        assert!(!valid_token(&" ".repeat(64)));
        assert!(!valid_token(&format!("{}\r\n", "a".repeat(62))));
        assert_eq!(retry_after("120"), Some(Duration::from_secs(120)));
        assert_eq!(retry_after("9999999"), Some(Duration::from_secs(900)));
        assert_eq!(retry_after("invalid"), None);
    }
}
