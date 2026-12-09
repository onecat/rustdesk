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
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const SOFTWARE_ACK: &str = "SOFTWARE_UPDATED";

fn response_limit(url: &str) -> usize {
    if url.ends_with("/api/inventory/software") {
        SOFTWARE_ACK.len()
    } else {
        MAX_RESPONSE_BYTES
    }
}
const PATHS: &[&str] = &[
    "/api/heartbeat", "/api/sysinfo", "/api/sysinfo_ver",
    "/api/audit/conn", "/api/audit/file", "/api/audit/alarm",
    "/api/inventory/software", "/api/switch-grant",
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

// One jittered cooldown per actual response. Cached rejections return the
// remaining duration rather than restarting the cooldown on each caller.
fn cooldown_delay(status: u16, after: Option<Duration>, jitter: Duration) -> Option<Duration> {
    let (minimum, default) = match status {
        401 | 403 => (300, 300),
        429 => (1, 60),
        _ => return None,
    };
    Some((after.unwrap_or(Duration::from_secs(default))
        .max(Duration::from_secs(minimum)) + jitter)
        .min(Duration::from_secs(MAX_RETRY_AFTER)))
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
    // Sync owns a separate long-lived current-thread Tokio runtime; audit
    // runs on the server runtime. Do not share pooled sockets between them.
    type ClientCache = Mutex<Option<(Option<Socks5Server>, Client)>>;
    static SYNC_CLIENT: ClientCache = Mutex::new(None);
    static AUDIT_CLIENT: ClientCache = Mutex::new(None);
    static AUTH_COOLDOWN: Mutex<Option<(Instant, u16)>> = Mutex::new(None);
    type Cooldown = Mutex<Option<(Instant, u16)>>;
    static SYNC_RATE_COOLDOWN: Cooldown = Mutex::new(None);
    static CONN_RATE_COOLDOWN: Cooldown = Mutex::new(None);
    static FILE_RATE_COOLDOWN: Cooldown = Mutex::new(None);
    static ALARM_RATE_COOLDOWN: Cooldown = Mutex::new(None);
    static SOFTWARE_RATE_COOLDOWN: Cooldown = Mutex::new(None);
    static SWITCH_RATE_COOLDOWN: Cooldown = Mutex::new(None);
    // An optional role-switch endpoint must not suppress core telemetry when
    // an older backend rejects its authorization.
    static SWITCH_AUTH_COOLDOWN: Cooldown = Mutex::new(None);

    fn rate_cooldown(url: &str, sync: bool) -> &'static Cooldown {
        // Keep the existing sync-loop scope; a file audit limit must not
        // make a healthy device appear offline or suppress other audit types.
        if url.ends_with("/api/inventory/software") {
            &SOFTWARE_RATE_COOLDOWN
        } else if url.ends_with("/api/switch-grant") {
            &SWITCH_RATE_COOLDOWN
        } else if sync {
            &SYNC_RATE_COOLDOWN
        } else if url.ends_with("/api/audit/conn") {
            &CONN_RATE_COOLDOWN
        } else if url.ends_with("/api/audit/file") {
            &FILE_RATE_COOLDOWN
        } else {
            &ALARM_RATE_COOLDOWN
        }
    }

    fn client(sync: bool, cache_enabled: bool) -> ResultType<Client> {
        let conf = Config::get_socks();
        let cache = if sync { &SYNC_CLIENT } else { &AUDIT_CLIENT };
        // Role-switch registration may run on an IPC runtime; do not share
        // pooled sockets across runtimes or retain another long-lived pool.
        let mut cache = if cache_enabled {
            Some(cache.lock().map_err(|_| hbb_common::anyhow::anyhow!("API client unavailable"))?)
        } else { None };
        if let Some(Some((previous, client))) = cache.as_deref() {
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
            .pool_max_idle_per_host(if cache_enabled { 2 } else { 0 })
            .pool_idle_timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(12));
        if let Some(ref conf) = conf {
            let proxy = Proxy::from_conf(conf, None)
                .map_err(|_| hbb_common::anyhow::anyhow!("Invalid API proxy configuration"))?;
            // reqwest 0.12.28 Proxy::basic_auth sets URL userinfo for
            // explicit HTTP/HTTPS/SOCKS proxies; SOCKS reads raw_auth().
            let mut p = match &proxy.intercept {
                ProxyScheme::Http { host, .. } => reqwest::Proxy::all(format!("http://{}", host)),
                ProxyScheme::Https { host, .. } => reqwest::Proxy::all(format!("https://{}", host)),
                // Resolve the target hostname via the explicitly configured proxy.
                ProxyScheme::Socks5 { addr, .. } => reqwest::Proxy::all(format!("socks5h://{}", addr)),
            }.map_err(|_| hbb_common::anyhow::anyhow!("Invalid API proxy configuration"))?;
            if let Some(auth) = proxy.intercept.maybe_auth() {
                if !auth.username().is_empty() && !auth.password().is_empty() {
                    p = p.basic_auth(auth.username(), auth.password());
                }
            }
            builder = builder.proxy(p);
        }
        let client = builder.build().map_err(|_| hbb_common::anyhow::anyhow!("Cannot initialize strict API client"))?;
        if let Some(cache) = cache.as_deref_mut() {
            *cache = Some((conf, client.clone()));
        }
        Ok(client)
    }

    pub(super) async fn post(url: String, body: String, sync: bool, fresh: bool) -> ResultType<Response> {
        if !allowed_url(&url) {
            bail!("Managed API destination not allowed");
        }
        let Some(token) = TOKEN.filter(|v| valid_token(v)) else {
            // No anonymous fallback, even for a developer build.
            return Ok(Response { status: 401, body: String::new(),
                retry_after: Some(Duration::from_secs(300)) });
        };
        let switch = url.ends_with("/api/switch-grant");
        let auth_cooldown = if switch { &SWITCH_AUTH_COOLDOWN } else { &AUTH_COOLDOWN };
        let rate = rate_cooldown(&url, sync);
        for cooldown in [auth_cooldown, rate] {
            let mut guard = cooldown.lock().map_err(|_| hbb_common::anyhow::anyhow!("API cooldown state unavailable"))?;
            if let Some((until, status)) = *guard {
                if let Some(remaining) = until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
                    return Ok(Response { status, body: String::new(), retry_after: Some(remaining) });
                }
                *guard = None;
            }
        }
        let mut auth = HeaderValue::from_str(&format!("Bearer {}", token))
            .map_err(|_| hbb_common::anyhow::anyhow!("Invalid API credential format"))?;
        auth.set_sensitive(true);
        let mut response = client(sync, !switch && !fresh)?.post(&url)
            .header(AUTHORIZATION, auth)
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send().await.map_err(|_| hbb_common::anyhow::anyhow!("Strict HTTPS API request failed"))?;
        let status = response.status().as_u16();
        let mut after = response.headers().get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok()).and_then(retry_after);
        if let Some(delay) = cooldown_delay(status, after, jitter()) {
            let cooldown = if status == 429 { rate } else { auth_cooldown };
            let now = Instant::now();
            let mut guard = cooldown.lock().map_err(|_| hbb_common::anyhow::anyhow!("API cooldown state unavailable"))?;
            // Concurrent responses cannot shorten an already active cooldown.
            let until = guard.as_ref().map(|(until, _)| *until)
                .unwrap_or(now).max(now + delay);
            *guard = Some((until, status));
            after = Some(until.saturating_duration_since(now));
        }
        // Do not parse errors as successful control messages or log untrusted
        // response bodies (which could echo the credential).
        if !(200..300).contains(&status) {
            return Ok(Response { status, body: String::new(), retry_after: after });
        }
        let limit = response_limit(&url);
        let software = limit == SOFTWARE_ACK.len();
        if response.content_length().map_or(false, |n| n > limit as u64) {
            // A software success body must be exactly the short ACK.
            // Return an invalid ACK to use the existing one-hour retry.
            if software {
                return Ok(Response { status, body: String::new(), retry_after: after });
            }
            bail!("Managed API response too large");
        }
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await
            .map_err(|_| hbb_common::anyhow::anyhow!("Managed API response read failed"))? {
            if data.len().saturating_add(chunk.len()) > limit {
                if software {
                    return Ok(Response { status, body: String::new(), retry_after: after });
                }
                bail!("Managed API response too large");
            }
            data.extend_from_slice(&chunk);
        }
        let body = match String::from_utf8(data) {
            Ok(body) => body,
            Err(_) if software => String::new(),
            Err(_) => bail!("Invalid API response encoding"),
        };
        if body.contains(token) {
            bail!("Managed API response contains credential");
        }
        Ok(Response { status, body, retry_after: after })
    }
}

pub(crate) async fn post(url: String, body: String) -> ResultType<Response> {
    #[cfg(target_os = "windows")]
    { windows::post(url, body, false, false).await }
    #[cfg(not(target_os = "windows"))]
    {
        let (status, body) = crate::post_request_with_status(url, body, "").await?;
        Ok(Response { status, body, retry_after: None })
    }
}

// Session notes use a short-lived runtime; reuse the same authentication
// and rate scope as connection audits without sharing pooled sockets.
#[cfg(target_os = "windows")]
pub(crate) async fn note_post(url: String, body: String) -> ResultType<Response> {
    if !url.ends_with("/api/audit/conn") {
        hbb_common::bail!("Invalid managed audit note destination");
    }
    windows::post(url, body, false, true).await
}

#[cfg(target_os = "windows")]
pub(crate) async fn software_post(url: String, body: String) -> ResultType<Response> {
    if !url.ends_with("/api/inventory/software") || body.len() > 1024 * 1024 {
        hbb_common::bail!("Invalid software inventory request");
    }
    windows::post(url, body, true, false).await
}

/// Heartbeat/system-information failures must not be parsed as success.
/// Apply a bounded cooldown across the sync loop without changing its
/// normal idle/active heartbeat schedule or internal task tick.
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
    let response = windows::post(url, body, true, false).await?;
    if (200..300).contains(&response.status) {
        return Ok(response.body);
    }
    if matches!(response.status, 401 | 403 | 429) {
        // The actual response has already established a shared cooldown.
        // A locally suppressed request carries only its remaining time.
        let delay = response.retry_after.unwrap_or_else(|| Duration::from_secs(if response.status == 429 { 60 } else { 300 }));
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
    fn software_ack_has_small_independent_response_limit() {
        assert_eq!(response_limit("https://rustdesk-api.catmak.name/api/inventory/software"), SOFTWARE_ACK.len());
        assert_eq!(response_limit("https://rustdesk-api.catmak.name/api/heartbeat"), MAX_RESPONSE_BYTES);
        assert_eq!(response_limit("https://rustdesk-api.catmak.name/api/audit/conn"), MAX_RESPONSE_BYTES);
    }

    #[test]
    fn cooldown_is_bounded_and_has_one_jitter() {
        let j = Duration::from_secs(10);
        assert_eq!(cooldown_delay(401, Some(Duration::ZERO), j), Some(Duration::from_secs(310)));
        assert_eq!(cooldown_delay(429, None, j), Some(Duration::from_secs(70)));
        assert_eq!(cooldown_delay(429, Some(Duration::from_secs(900)), j), Some(Duration::from_secs(900)));
        assert_eq!(cooldown_delay(503, None, j), None);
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
