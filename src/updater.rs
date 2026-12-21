mod artifact;
mod download;

use crate::common::do_check_software_update;
use crate::hbbs_http::create_http_client_with_url_strict;
use serde_derive::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use artifact::verified_update_artifact_from_release_page_url;
pub(crate) use artifact::{current_update_arch, current_update_format, current_update_platform};
pub use artifact::{
    current_update_artifact_query, get_update_download_file_from_url,
    verified_update_artifact_for_download_url, verified_update_artifact_for_release_page_url,
};
use base::config::keys;
use download::ensure_verified_update_artifact;
pub(crate) use download::remove_update_file;
use hbb_common::{bail, config, log, ResultType};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};


#[cfg(target_os = "macos")]
use std::os::{
    fd::AsRawFd,
    unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
};

#[cfg(target_os = "macos")]
struct MacUpdateLock {
    _file: std::fs::File,
}

#[cfg(target_os = "macos")]
fn acquire_mac_update_lock() -> ResultType<MacUpdateLock> {
    let path = std::path::PathBuf::from("/var/run/rustdesk-update.lock");
    let handle = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .custom_flags(hbb_common::libc::O_NOFOLLOW | hbb_common::libc::O_CLOEXEC)
        .open(&path)?;
    let metadata = handle.metadata()?;
    if !metadata.file_type().is_file() || metadata.uid() != 0 {
        bail!("[root-update] update lock is not a root-owned regular file");
    }
    handle.set_permissions(std::fs::Permissions::from_mode(0o600))?;

    // Keep the descriptor open through update preparation and detached-script
    // launch. O_CLOEXEC means this lock does not cover the detached bundle
    // swap; flock is released when this guard is dropped or the process exits.
    let lock_result = unsafe {
        hbb_common::libc::flock(
            handle.as_raw_fd(),
            hbb_common::libc::LOCK_EX | hbb_common::libc::LOCK_NB,
        )
    };
    if lock_result != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::WouldBlock {
            bail!("[root-update] another update is already running");
        }
        return Err(err.into());
    }
    Ok(MacUpdateLock { _file: handle })
}

enum UpdateMsg {
    CheckUpdate,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckOutcome {
    Done,
    RetrySoon,
}

lazy_static::lazy_static! {
    static ref TX_MSG : Mutex<Sender<UpdateMsg>> = Mutex::new(start_auto_update_check());
}

static CONTROLLING_SESSION_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Initial wait after startup before the first update check (30 seconds).
pub const INITIAL_CHECK_DELAY: Duration = Duration::from_secs(30);

/// One full day — default interval between update checks.
pub const DUR_ONE_DAY: Duration = Duration::from_secs(60 * 60 * 24);

/// Minimum interval between consecutive update checks (10 minutes).
pub const MIN_INTERVAL: Duration = Duration::from_secs(60 * 10);

/// Retry interval when an update check fails or a session is active (30 minutes).
pub const RETRY_INTERVAL: Duration = Duration::from_secs(60 * 30);

const MANAGED_CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60 * 6);
const MANAGED_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MANAGED_MANIFEST_TIMEOUT: Duration = Duration::from_secs(20);
const MANAGED_PACKAGE_TIMEOUT: Duration = Duration::from_secs(60 * 10);
const MANAGED_MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MANAGED_REPO_RELEASE_PREFIX: &str =
    "https://github.com/onecat/rustdesk/releases/download/";

#[cfg(target_os = "windows")]
#[derive(Debug, Deserialize)]
struct ManagedManifestPayload {
    schema: u32,
    channel: String,
    version: String,
    build: u64,
    published_at: String,
    package: ManagedPackage,
    rollout: u8,
    mandatory: bool,
}

#[cfg(target_os = "windows")]
#[derive(Debug, Deserialize)]
struct ManagedPackage {
    url: String,
    sha256: String,
    size: u64,
}

#[cfg(target_os = "windows")]
#[derive(Debug, Serialize)]
struct ManagedUpdateState<'a> {
    current_version: &'a str,
    current_build: u64,
    channel: &'a str,
    last_check_unix: u64,
    last_check_unix_ms: u64,
    available_version: Option<&'a str>,
    available_build: Option<u64>,
    downloaded: bool,
    source: Option<&'a str>,
    last_result: &'a str,
    last_error: Option<&'a str>,
}

pub fn update_controlling_session_count(count: usize) {
    CONTROLLING_SESSION_COUNT.store(count, Ordering::SeqCst);
}

#[allow(dead_code)]
pub fn start_auto_update() {
    let _sender = TX_MSG.lock().unwrap();
}

#[allow(dead_code)]
pub fn manually_check_update() -> ResultType<()> {
    let sender = TX_MSG.lock().unwrap();
    sender.send(UpdateMsg::CheckUpdate)?;
    Ok(())
}

#[allow(dead_code)]
pub fn stop_auto_update() {
    let sender = TX_MSG.lock().unwrap();
    sender.send(UpdateMsg::Exit).unwrap_or_default();
}

#[inline]
/// Returns true when there are no active incoming or outgoing connections.
/// Used to avoid updating while a remote session is in progress.
pub fn has_no_active_conns() -> bool {
    let conns = crate::Connection::alive_conns();
    conns.is_empty() && has_no_controlling_conns()
}

#[cfg(any(not(target_os = "windows"), feature = "flutter"))]
fn has_no_controlling_conns() -> bool {
    CONTROLLING_SESSION_COUNT.load(Ordering::SeqCst) == 0
}

#[cfg(not(any(not(target_os = "windows"), feature = "flutter")))]
fn has_no_controlling_conns() -> bool {
    let app_exe = format!("{}.exe", crate::get_app_name().to_lowercase());
    for arg in [
        "--connect",
        "--play",
        "--file-transfer",
        "--view-camera",
        "--port-forward",
        "--rdp",
    ] {
        if !crate::platform::get_pids_of_process_with_first_arg(&app_exe, arg).is_empty() {
            return false;
        }
    }
    true
}

fn start_auto_update_check() -> Sender<UpdateMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || start_auto_update_check_(rx));
    tx
}

fn start_auto_update_check_(rx_msg: Receiver<UpdateMsg>) {
    let initial_delay = if crate::managed_config::managed_updates_enabled() {
        120 + (hbb_common::rand::random::<u64>() % 481)
    } else {
        INITIAL_CHECK_DELAY.as_secs()
    };
    // A manually requested check must never sit behind the randomized startup delay.
    // The timeout still schedules the first automatic check without busy waiting.
    let first_is_manual = match rx_msg.recv_timeout(Duration::from_secs(initial_delay)) {
        Ok(UpdateMsg::CheckUpdate) => true,
        Ok(UpdateMsg::Exit) | Err(RecvTimeoutError::Disconnected) => return,
        Err(RecvTimeoutError::Timeout) => false,
    };

    let mut check_interval = normal_check_interval();
    let mut last_check_time = Instant::now()
        .checked_sub(MIN_INTERVAL)
        .unwrap_or_else(Instant::now);

    match check_update(first_is_manual) {
        Ok(CheckOutcome::RetrySoon) => check_interval = RETRY_INTERVAL,
        Ok(CheckOutcome::Done) => {
            last_check_time = Instant::now();
            check_interval = normal_check_interval();
        }
        Err(e) => {
            let error = e.to_string();
            log::error!("Error checking for updates: {}", error);
            #[cfg(target_os = "windows")]
            write_managed_state_with_error(None, false, None, "check-failed", Some(&error));
            check_interval = RETRY_INTERVAL;
        }
    }

    loop {
        let recv_res = rx_msg.recv_timeout(check_interval);
        match &recv_res {
            Ok(UpdateMsg::CheckUpdate) | Err(RecvTimeoutError::Timeout) => {
                let manually = matches!(&recv_res, Ok(UpdateMsg::CheckUpdate));
                if should_rate_limit_update_check(manually, last_check_time.elapsed()) {
                    continue;
                }
                if !crate::managed_config::managed_updates_enabled() && !has_no_active_conns() {
                    check_interval = RETRY_INTERVAL;
                    continue;
                }
                match check_update(manually) {
                    Ok(CheckOutcome::Done) => {
                        last_check_time = Instant::now();
                        check_interval = normal_check_interval();
                    }
                    Ok(CheckOutcome::RetrySoon) => {
                        last_check_time = Instant::now();
                        check_interval = RETRY_INTERVAL;
                    }
                    Err(e) => {
                        let error = e.to_string();
                        log::error!("Error checking for updates: {}", error);
                        #[cfg(target_os = "windows")]
                        write_managed_state_with_error(None, false, None, "check-failed", Some(&error));
                        check_interval = RETRY_INTERVAL;
                    }
                }
            }
            Ok(UpdateMsg::Exit) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

// The 10-minute minimum protects scheduled checks only; explicit UI requests
// should be serviced even immediately after startup or another check.
fn should_rate_limit_update_check(manually: bool, elapsed: Duration) -> bool {
    !manually && elapsed < MIN_INTERVAL
}

#[cfg(test)]
mod managed_check_interval_tests {
    use super::{should_rate_limit_update_check, MIN_INTERVAL};
    use std::time::Duration;

    #[test]
    fn manual_checks_are_not_suppressed_by_automatic_check_cooldown() {
        assert!(!should_rate_limit_update_check(true, Duration::ZERO));
        assert!(!should_rate_limit_update_check(true, Duration::from_secs(1)));
        assert!(!should_rate_limit_update_check(true, MIN_INTERVAL));

        assert!(should_rate_limit_update_check(false, Duration::ZERO));
        assert!(should_rate_limit_update_check(false, MIN_INTERVAL - Duration::from_secs(1)));
        assert!(!should_rate_limit_update_check(false, MIN_INTERVAL));
    }
}

fn normal_check_interval() -> Duration {
    if crate::managed_config::managed_updates_enabled() {
        MANAGED_CHECK_INTERVAL
    } else {
        DUR_ONE_DAY
    }
}

fn check_update(manually: bool) -> ResultType<CheckOutcome> {
    #[cfg(target_os = "windows")]
    if crate::managed_config::managed_updates_enabled() {
        if !crate::platform::is_msi_installed()? {
            if manually {
                bail!("Managed updates require an MSI installation");
            }
            return Ok(CheckOutcome::Done);
        }
        return check_managed_update();
    }

    check_legacy_update(manually)?;
    Ok(CheckOutcome::Done)
}

fn check_legacy_update(manually: bool) -> ResultType<()> {
    // On macOS, auto-update is handled by check_update_as_root() in the service process.
    // The shared check_update() path is only used for manual update checks from the GUI.
    #[cfg(target_os = "macos")]
    if !manually {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    let update_msi = crate::platform::is_msi_installed()? && !crate::is_custom_client();
    #[cfg(not(target_os = "windows"))]
    let update_msi = false;
    if !(manually || config::Config::get_bool_option(keys::OPTION_ALLOW_AUTO_UPDATE)) {
        return Ok(());
    }
    do_check_software_update()?;

    let update_url = crate::common::SOFTWARE_UPDATE_URL.lock().unwrap().clone();
    if update_url.is_empty() {
        log::debug!("No update available.");
    } else {
        let update_format = current_update_format(update_msi);
        if update_format == "unknown" {
            log::debug!("Automatic update is not supported on this platform.");
            return Ok(());
        }
        let query = crate::update_metadata::UpdateArtifactQuery {
            platform: current_update_platform(),
            arch: current_update_arch(),
            format: update_format,
        };
        let artifact = verified_update_artifact_from_release_page_url(&update_url, &query)?;
        let download_url = artifact.url.as_str();
        #[cfg(target_os = "windows")]
        let version = artifact.version.as_str();
        #[cfg(target_os = "windows")]
        log::debug!("New version available: {}", &version);
        let Some(file_path) = get_update_download_file_from_url(download_url) else {
            bail!("Failed to get the file path from the URL: {}", download_url);
        };
        ensure_verified_update_artifact(download_url, &file_path, artifact.size, &artifact.sha256)?;
        // We have checked if the `conns` is empty before, but we need to check again.
        // No need to care about the downloaded file here, because it's rare case that the `conns` are empty
        // before the download, but not empty after the download.
        if has_no_active_conns() {
            #[cfg(target_os = "windows")]
            update_new_version(update_msi, version, &file_path, &artifact.sha256);
            #[cfg(target_os = "macos")]
            {
                let Some(file_path) = file_path.to_str() else {
                    bail!("Invalid UTF-8 path: {}", file_path.display());
                };
                crate::platform::macos::update_to_verified_dmg(
                    file_path,
                    &artifact.sha256,
                    Some(artifact.size),
                )?;
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn check_managed_update() -> ResultType<CheckOutcome> {
    let channel = crate::managed_config::managed_update_channel();
    let manifest_base_url = crate::managed_config::managed_update_manifest_url();
    let cache_bucket = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() / MANAGED_CHECK_INTERVAL.as_secs())
        .unwrap_or_default();
    let manifest_url = format!("{}?managed_check={}", manifest_base_url, cache_bucket);

    log::info!(
        "Managed update check: current={} build={} channel={}",
        crate::managed_config::MANAGED_VERSION,
        crate::managed_config::MANAGED_BUILD,
        channel
    );

    let (manifest_text, manifest_used_fallback) = fetch_text_with_fallback(&manifest_url, false)?;
    let payload = parse_managed_manifest(&manifest_text)?;

    validate_managed_manifest(&payload, &channel)?;
    if payload.build <= crate::managed_config::MANAGED_BUILD {
        log::debug!(
            "Managed client is up to date: current build {}, available build {}",
            crate::managed_config::MANAGED_BUILD,
            payload.build
        );
        write_managed_state(
            Some(&payload),
            false,
            if manifest_used_fallback {
                Some("fallback")
            } else {
                Some("github")
            },
            "up-to-date",
        );
        return Ok(CheckOutcome::Done);
    }

    if !selected_for_rollout(payload.rollout, payload.build)? {
        log::info!(
            "Managed update {} build {} is outside this device's {}% rollout cohort.",
            payload.version,
            payload.build,
            payload.rollout
        );
        write_managed_state(
            Some(&payload),
            false,
            if manifest_used_fallback {
                Some("fallback")
            } else {
                Some("github")
            },
            "rollout-wait",
        );
        return Ok(CheckOutcome::Done);
    }

    log::info!(
        "Managed update available: {} build {} (published {}, mandatory={})",
        payload.version,
        payload.build,
        payload.published_at,
        payload.mandatory
    );

    // The UI and the server run separate update workers but share the package directory.
    use std::os::windows::fs::OpenOptionsExt;
    let dir = managed_update_dir();
    fs::create_dir_all(&dir)?;
    let lock_path = dir.join("package.lock");
    // A lock file first created by the service may only be readable by the UI.
    let lock = OpenOptions::new().read(true).share_mode(0).open(&lock_path);
    let lock = match lock {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(lock_path),
        result => result,
    };
    let _package_lock = match lock {
        Ok(file) => file,
        Err(e) if e.raw_os_error() == Some(32) => return Ok(CheckOutcome::RetrySoon),
        Err(e) => return Err(e.into()),
    };
    write_managed_state(
        Some(&payload),
        false,
        if manifest_used_fallback {
            Some("fallback")
        } else {
            Some("github")
        },
        "checked",
    );

    let package_path = download_managed_package(&payload, manifest_used_fallback)?;
    write_managed_state(
        Some(&payload),
        true,
        if manifest_used_fallback {
            Some("fallback-preferred")
        } else {
            Some("github-preferred")
        },
        "downloaded",
    );

    if !has_no_active_conns() || (!crate::is_server() && !managed_server_is_idle()) {
        log::info!(
            "Managed update {} is downloaded; installation deferred until idle is confirmed.",
            payload.version
        );
        write_managed_state(
            Some(&payload),
            true,
            if manifest_used_fallback {
                Some("fallback-preferred")
            } else {
                Some("github-preferred")
            },
            "waiting-for-idle",
        );
        return Ok(CheckOutcome::RetrySoon);
    }

    if let Err(error) = install_managed_package(&payload, &package_path) {
        let message = error.to_string();
        log::error!("Managed update installation failed: {message}");
        write_managed_state_with_error(
            Some(&payload),
            true,
            None,
            "install-failed",
            Some(&message),
        );
        return Ok(CheckOutcome::RetrySoon);
    }
    Ok(CheckOutcome::Done)
}

// Manual checks run on the UI process's updater thread. Only the server sees
// incoming sessions and the controlling-session count reported over IPC.
#[cfg(target_os = "windows")]
fn managed_server_is_idle() -> bool {
    matches!(
        crate::ipc::get_config("managed-update-idle"),
        Ok(Some(value)) if value == "true"
    )
}

#[cfg(target_os = "windows")]
fn allowed_update_destination(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host_str(), Some(
            "github.com" | "gh.catmak.name" | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com" | "github-releases.githubusercontent.com"
        ))
}

#[cfg(target_os = "windows")]
fn strict_update_client(request_timeout: Duration) -> ResultType<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .use_rustls_tls()
        .connect_timeout(MANAGED_CONNECT_TIMEOUT)
        .timeout(request_timeout)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 || !allowed_update_destination(attempt.url()) {
                attempt.error("Managed update redirect destination not permitted")
            } else {
                attempt.follow()
            }
        }))
        .build()?)
}

#[cfg(target_os = "windows")]
fn github_fallback_url(primary: &str) -> Option<String> {
    if !primary.starts_with("https://github.com/") {
        return None;
    }
    Some(format!(
        "{}{}",
        crate::managed_config::MANAGED_GITHUB_FALLBACK_PREFIX,
        primary
    ))
}

#[cfg(target_os = "windows")]
fn ordered_sources(primary: &str, prefer_fallback: bool) -> Vec<(String, bool)> {
    let fallback = github_fallback_url(primary);
    match (fallback, prefer_fallback) {
        (Some(fallback), true) => vec![(fallback, true), (primary.to_owned(), false)],
        (Some(fallback), false) => vec![(primary.to_owned(), false), (fallback, true)],
        (None, _) => vec![(primary.to_owned(), false)],
    }
}

#[cfg(target_os = "windows")]
fn should_try_fallback(status: reqwest::StatusCode) -> bool {
    // A real 404 normally means the release/asset has not been published.
    // Other failures can be caused by regional connectivity, throttling,
    // filtering or an intermediary, so try the alternate source.
    status != reqwest::StatusCode::NOT_FOUND
}

#[cfg(target_os = "windows")]
fn fetch_text_with_fallback(primary: &str, prefer_fallback: bool) -> ResultType<(String, bool)> {
    if !primary.starts_with(MANAGED_REPO_RELEASE_PREFIX)
        || !reqwest::Url::parse(primary).map_or(false, |url| allowed_update_destination(&url)) {
        bail!("Managed update URL is not an approved GitHub URL: {}", primary);
    }

    let sources = ordered_sources(primary, prefer_fallback);
    let mut last_error = String::new();
    for (index, (url, is_fallback)) in sources.iter().enumerate() {
        let client = strict_update_client(MANAGED_MANIFEST_TIMEOUT)?;
        match client.get(url).send() {
            Ok(response) if response.status().is_success() => {
                let mut bytes = Vec::new();
                if let Err(error) = response
                    .take((MANAGED_MAX_MANIFEST_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)
                {
                    last_error = format!("Failed to read managed manifest: {error}");
                    continue;
                }
                if bytes.len() > MANAGED_MAX_MANIFEST_BYTES {
                    bail!(
                        "Managed update manifest is too large: {} bytes",
                        bytes.len()
                    );
                }
                let text = String::from_utf8(bytes)
                    .map_err(|_| hbb_common::anyhow::anyhow!("Managed update manifest is not UTF-8"))?;
                return Ok((text, *is_fallback));
            }
            Ok(response) => {
                let status = response.status();
                last_error = format!("HTTP {} from {}", status, url);
                if status == reqwest::StatusCode::NOT_FOUND {
                    bail!("{}", last_error);
                }
                let has_more = index + 1 < sources.len();
                if !(has_more && should_try_fallback(status)) {
                    bail!("{}", last_error);
                }
                log::warn!(
                    "Managed update primary request failed ({}); trying alternate source.",
                    status
                );
            }
            Err(e) => {
                let e = e.without_url();
                last_error = format!("{}: {}", url, e);
                if index + 1 >= sources.len() {
                    break;
                }
                log::warn!(
                    "Managed update request failed for {}; trying alternate source: {}",
                    url,
                    e
                );
            }
        }
    }
    bail!("Managed update request failed: {}", last_error)
}

#[cfg(target_os = "windows")]
fn parse_managed_manifest(body: &str) -> ResultType<ManagedManifestPayload> {
    Ok(serde_json::from_str(body)?)
}

#[cfg(target_os = "windows")]
fn validate_managed_manifest(payload: &ManagedManifestPayload, expected_channel: &str) -> ResultType<()> {
    if payload.schema != 1 {
        bail!("Unsupported managed update schema: {}", payload.schema);
    }
    if payload.channel != expected_channel {
        bail!(
            "Managed update channel mismatch: expected {}, got {}",
            expected_channel,
            payload.channel
        );
    }
    if payload.version.trim().is_empty() {
        bail!("Managed update version is empty");
    }
    if payload.rollout > 100 {
        bail!("Managed update rollout must be in the range 0..=100");
    }
    if payload.package.size == 0 {
        bail!("Managed update package size is zero");
    }
    if payload.package.sha256.len() != 64
        || !payload
            .package
            .sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        bail!("Managed update package SHA-256 is invalid");
    }
    let package_url = reqwest::Url::parse(&payload.package.url)?;
    if !allowed_update_destination(&package_url)
        || package_url.host_str() != Some("github.com")
        || package_url.query().is_some() || package_url.fragment().is_some()
        || !payload.package.url.starts_with(MANAGED_REPO_RELEASE_PREFIX)
        || !package_url.path().starts_with("/onecat/rustdesk/releases/download/")
        || !payload.package.url.to_ascii_lowercase().ends_with(".msi")
    {
        bail!(
            "Managed update package URL is not an approved RustDesk Managed MSI URL: {}",
            payload.package.url
        );
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn managed_update_dir() -> PathBuf {
    let base = std::env::var_os("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("RustDesk").join("managed-update")
}

// Display state only: remember this process's actual result even if the
// ordinary Windows user cannot write the shared ProgramData state file.
#[cfg(target_os = "windows")]
lazy_static::lazy_static! {
    static ref MANAGED_LAST_UI_STATE: Mutex<Option<serde_json::Value>> = Mutex::new(None);
}

#[cfg(target_os = "windows")]
fn managed_state_time(state: &serde_json::Value) -> u64 {
    state["last_check_unix_ms"].as_u64().unwrap_or_else(|| {
        state["last_check_unix"].as_u64().unwrap_or_default().saturating_mul(1000)
    })
}

#[cfg(target_os = "windows")]
pub fn managed_update_state_json() -> String {
    let path = managed_update_dir().join("state.json");
    let disk = File::open(path).ok()
        .and_then(|file| {
            let mut bytes = Vec::new();
            file.take((MANAGED_MAX_MANIFEST_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() > MANAGED_MAX_MANIFEST_BYTES {
                return None;
            }
            serde_json::from_slice::<serde_json::Value>(&bytes).ok()
        })
        .filter(|s| s.is_object());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let disk = disk.filter(|s| u128::from(managed_state_time(s)) <= now);
    let memory = MANAGED_LAST_UI_STATE.lock().ok().and_then(|s| s.clone());
    let memory = memory.filter(|s| u128::from(managed_state_time(s)) <= now);
    let mut state = match (disk, memory) {
        (Some(d), Some(m)) => if managed_state_time(&m) >= managed_state_time(&d) { m } else { d },
        (Some(d), None) => d,
        (None, Some(m)) => m,
        (None, None) => serde_json::json!({
            "last_check_unix": 0,
            "last_check_unix_ms": 0,
            "available_version": serde_json::Value::Null,
            "available_build": serde_json::Value::Null,
            "downloaded": false,
            "source": serde_json::Value::Null,
            "last_result": "not-checked",
            "last_error": serde_json::Value::Null,
        }),
    };
    // A persisted result from a previous installation must not misreport the
    // running binary's identity.
    state["current_version"] = serde_json::json!(crate::managed_config::MANAGED_VERSION);
    state["current_build"] = serde_json::json!(crate::managed_config::MANAGED_BUILD);
    state["channel"] = serde_json::json!(crate::managed_config::managed_update_channel());
    state.to_string()
}

#[cfg(not(target_os = "windows"))]
pub fn managed_update_state_json() -> String {
    "{}".to_owned()
}

#[cfg(target_os = "windows")]
fn managed_cohort_id() -> ResultType<String> {
    let dir = managed_update_dir();
    fs::create_dir_all(&dir)?;
    let path = dir.join("cohort-id");
    if let Ok(existing) = fs::read_to_string(&path) {
        let existing = existing.trim();
        if !existing.is_empty() && existing.len() <= 128 {
            return Ok(existing.to_owned());
        }
    }

    let id = uuid::Uuid::new_v4().to_string();
    fs::write(&path, &id)?;
    Ok(id)
}

#[cfg(target_os = "windows")]
fn selected_for_rollout(rollout: u8, build: u64) -> ResultType<bool> {
    if rollout >= 100 {
        return Ok(true);
    }
    if rollout == 0 {
        return Ok(false);
    }

    let cohort = managed_cohort_id()?;
    let mut hasher = Sha256::new();
    hasher.update(cohort.as_bytes());
    hasher.update(b":");
    hasher.update(build.to_string().as_bytes());
    let digest = hasher.finalize();
    let bucket = u16::from_be_bytes([digest[0], digest[1]]) % 100;
    Ok(bucket < rollout as u16)
}

#[cfg(target_os = "windows")]
fn managed_package_paths(url: &str) -> ResultType<(PathBuf, PathBuf)> {
    let filename = url
        .split('/')
        .last()
        .and_then(|s| s.split('?').next())
        .filter(|s| !s.is_empty() && !s.contains(['\\', '/', ':']))
        .ok_or_else(|| hbb_common::anyhow::anyhow!("Invalid managed update package filename"))?;
    let dir = managed_update_dir().join("packages");
    fs::create_dir_all(&dir)?;
    let final_path = dir.join(filename);
    let part_path = dir.join(format!("{}.part", filename));
    Ok((final_path, part_path))
}

#[cfg(target_os = "windows")]
fn download_managed_package(
    payload: &ManagedManifestPayload,
    prefer_fallback: bool,
) -> ResultType<PathBuf> {
    let (final_path, part_path) = managed_package_paths(&payload.package.url)?;

    if final_path.exists()
        && verify_managed_package(
            &final_path,
            payload.package.size,
            &payload.package.sha256,
        )?
    {
        log::info!("Managed update package already downloaded and verified.");
        return Ok(final_path);
    }
    if final_path.exists() {
        fs::remove_file(&final_path).ok();
    }

    let sources = ordered_sources(&payload.package.url, prefer_fallback);
    let mut last_error = String::new();

    for (index, (url, is_fallback)) in sources.iter().enumerate() {
        match download_package_from_source(url, &part_path, payload.package.size) {
            Ok(()) => {
                if verify_managed_package(
                    &part_path,
                    payload.package.size,
                    &payload.package.sha256,
                )? {
                    if final_path.exists() {
                        fs::remove_file(&final_path)?;
                    }
                    fs::rename(&part_path, &final_path)?;
                    log::info!(
                        "Managed update package verified from {} source.",
                        if *is_fallback { "fallback" } else { "GitHub" }
                    );
                    return Ok(final_path);
                }

                last_error = format!("SHA-256 or size mismatch from {}", url);
                log::warn!("{}", last_error);
                fs::remove_file(&part_path).ok();
            }
            Err(e) => {
                last_error = e.to_string();
                log::warn!("Managed update download attempt failed: {}", e);
            }
        }

        if index + 1 < sources.len() {
            log::info!("Trying alternate managed update download source.");
        }
    }

    bail!("Failed to download managed update package: {}", last_error)
}

#[cfg(target_os = "windows")]
fn download_package_from_source(url: &str, part_path: &Path, expected_size: u64) -> ResultType<()> {
    if !reqwest::Url::parse(url).map_or(false, |url| allowed_update_destination(&url)) {
        bail!("Managed update source not permitted");
    }
    let mut offset = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
    if offset > expected_size {
        fs::remove_file(part_path).ok();
        offset = 0;
    }
    if offset == expected_size {
        return Ok(());
    }

    let client = strict_update_client(MANAGED_PACKAGE_TIMEOUT)?;
    let mut request = client.get(url);
    if offset > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={}-", offset));
    }

    let response = request.send().map_err(reqwest::Error::without_url)?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        bail!("Managed update package returned HTTP 404 from {}", url);
    }
    if status != reqwest::StatusCode::OK && status != reqwest::StatusCode::PARTIAL_CONTENT {
        bail!("Managed update package returned HTTP {} from {}", status, url);
    }

    let append = status == reqwest::StatusCode::PARTIAL_CONTENT;
    if append {
        let range = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok());
        if !valid_managed_resume(range, offset, expected_size) {
            bail!("Managed update source returned an unexpected Content-Range");
        }
    } else if offset > 0 {
        // Server ignored Range. Restart safely from byte zero.
        offset = 0;
    }

    let remaining = expected_size - offset;
    if response.content_length().is_some_and(|len| len != remaining) {
        bail!("Managed update response length does not match manifest");
    }
    let mut file = if append {
        OpenOptions::new().create(true).append(true).open(part_path)?
    } else {
        File::create(part_path)?
    };
    let mut limited = response.take(remaining);
    let copied = std::io::copy(&mut limited, &mut file)?;
    if copied != remaining {
        bail!("Managed update download ended early");
    }
    if limited.into_inner().read(&mut [0u8; 1])? != 0 {
        drop(file);
        fs::remove_file(part_path)?;
        bail!("Managed update response exceeds manifest size");
    }
    file.flush()?;
    file.sync_all()?;
    log::debug!(
        "Managed update downloaded {} bytes from {} (resume offset {}).",
        copied,
        url,
        offset
    );
    Ok(())
}

#[cfg(target_os = "windows")]
fn valid_managed_resume(range: Option<&str>, offset: u64, size: u64) -> bool {
    offset > 0 && offset < size
        && range.is_some_and(|v| v == format!("bytes {offset}-{}/{size}", size - 1))
}

#[cfg(target_os = "windows")]
fn verify_managed_package(path: &Path, expected_size: u64, expected_sha256: &str) -> ResultType<bool> {
    let metadata = fs::metadata(path)?;
    if metadata.len() != expected_size {
        return Ok(false);
    }

    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1024 * 128];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let actual = digest
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<String>();
    Ok(actual.eq_ignore_ascii_case(expected_sha256))
}

#[cfg(target_os = "windows")]
fn install_managed_package(payload: &ManagedManifestPayload, package_path: &Path) -> ResultType<()> {
    let Some(path) = package_path.to_str() else {
        bail!(
            "Failed to convert managed update package path to string: {}",
            package_path.display()
        );
    };

    log::info!(
        "Installing RustDesk Managed {} build {} silently.",
        payload.version,
        payload.build
    );
    write_managed_state(Some(payload), true, None, "installing");

    crate::platform::update_me_msi(path, &payload.package.sha256, true)?;
    log::info!(
        "RustDesk Managed {} build {} installation launched successfully.",
        payload.version,
        payload.build
    );
    write_managed_state(Some(payload), true, None, "install-success");
    Ok(())
}

#[cfg(target_os = "windows")]
fn write_managed_state(
    payload: Option<&ManagedManifestPayload>,
    downloaded: bool,
    source: Option<&str>,
    result: &str,
) {
    write_managed_state_with_error(payload, downloaded, source, result, None);
}

#[cfg(target_os = "windows")]
fn write_managed_state_with_error(
    payload: Option<&ManagedManifestPayload>,
    downloaded: bool,
    source: Option<&str>,
    result: &str,
    error: Option<&str>,
) {
    let dir = managed_update_dir();
    let channel = crate::managed_config::managed_update_channel();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let state = ManagedUpdateState {
        current_version: crate::managed_config::MANAGED_VERSION,
        current_build: crate::managed_config::MANAGED_BUILD,
        channel: &channel,
        last_check_unix: now.as_secs(),
        last_check_unix_ms: now.as_millis().min(u64::MAX as u128) as u64,
        available_version: payload.map(|p| p.version.as_str()),
        available_build: payload.map(|p| p.build),
        downloaded,
        source,
        last_result: result,
        last_error: error,
    };
    if let Ok(value) = serde_json::to_value(&state) {
        if let Ok(mut cached) = MANAGED_LAST_UI_STATE.lock() {
            *cached = Some(value);
        }
    }
    if let Err(e) = fs::create_dir_all(&dir) {
        log::warn!("Failed to create managed update state directory: {}", e);
        return;
    }
    match serde_json::to_vec_pretty(&state) {
        Ok(bytes) => {
            if let Err(e) = fs::write(dir.join("state.json"), bytes) {
                log::warn!("Failed to write managed update state: {}", e);
            }
        }
        Err(e) => log::warn!("Failed to serialize managed update state: {}", e),
    }
}

#[cfg(target_os = "windows")]
fn verified_update_path(
    p: &str,
    expected_sha256: &str,
    kind: &str,
    file_path: &Path,
) -> Option<(crate::platform::VerifiedUpdateFile, String)> {
    let update_file = match crate::platform::copy_and_verify_update_file_sha256(p, expected_sha256)
    {
        Ok(update_file) => update_file,
        Err(e) => {
            log::error!("Refusing to update from invalid {}: {}", kind, e);
            remove_update_file(file_path);
            return None;
        }
    };
    let update_path = match update_file.path_str() {
        Ok(path) => path.to_owned(),
        Err(e) => {
            log::error!("Failed to get verified {} path: {}", kind, e);
            update_file.cleanup();
            remove_update_file(file_path);
            return None;
        }
    };
    Some((update_file, update_path))
}

#[cfg(target_os = "windows")]
fn update_new_version(update_msi: bool, version: &str, file_path: &PathBuf, expected_sha256: &str) {
    log::debug!(
        "New version is downloaded, update begin, update msi: {update_msi}, version: {version}, file: {:?}",
        file_path.to_str()
    );
    if let Some(p) = file_path.to_str() {
        if let Some(session_id) = crate::platform::get_current_process_session_id() {
            if update_msi {
                let Some((update_file, update_path)) =
                    verified_update_path(p, expected_sha256, "msi", file_path)
                else {
                    return;
                };
                let result = crate::platform::update_me_msi(&update_path, expected_sha256, true);
                update_file.cleanup();
                match result {
                    Ok(_) => {
                        log::debug!("New version \"{}\" updated.", version);
                    }
                    Err(e) => {
                        log::error!(
                            "Failed to install the new msi version  \"{}\": {}",
                            version,
                            e
                        );
                        remove_update_file(file_path);
                    }
                }
            } else {
                let Some((update_file, update_path)) =
                    verified_update_path(p, expected_sha256, "exe", file_path)
                else {
                    return;
                };
                let custom_client_staging_dir = if crate::is_custom_client() {
                    let custom_client_staging_dir =
                        crate::platform::get_custom_client_staging_dir();
                    if let Err(e) = crate::platform::handle_custom_client_staging_dir_before_update(
                        &custom_client_staging_dir,
                    ) {
                        log::error!(
                            "Failed to handle custom client staging dir before update: {}",
                            e
                        );
                        update_file.cleanup();
                        remove_update_file(file_path);
                        return;
                    }
                    Some(custom_client_staging_dir)
                } else {
                    // Clean up any residual staging directory from previous custom client
                    let staging_dir = crate::platform::get_custom_client_staging_dir();
                    hbb_common::allow_err!(crate::platform::remove_custom_client_staging_dir(
                        &staging_dir
                    ));
                    None
                };
                let update_launched = match crate::platform::launch_privileged_process(
                    session_id,
                    &format!("\"{}\" --update", update_path),
                ) {
                    Ok(h) => {
                        if h.is_null() {
                            log::error!("Failed to update to the new version: {}", version);
                            false
                        } else {
                            log::debug!("New version \"{}\" is launched.", version);
                            unsafe {
                                winapi::um::handleapi::CloseHandle(h);
                            }
                            true
                        }
                    }
                    Err(e) => {
                        log::error!("Failed to run the new version: {}", e);
                        false
                    }
                };
                if !update_launched {
                    if let Some(dir) = custom_client_staging_dir {
                        hbb_common::allow_err!(crate::platform::remove_custom_client_staging_dir(
                            &dir
                        ));
                    }
                    update_file.cleanup();
                    remove_update_file(file_path);
                }
            }
        } else {
            log::error!(
                "Failed to get the current process session id, Error {}",
                std::io::Error::last_os_error()
            );
            remove_update_file(file_path);
        }
    } else {
        // unreachable!()
        log::error!(
            "Failed to convert the file path to string: {}",
            file_path.display()
        );
    }
}

/// Queries all active connections (remote, file-transfer, port-forward, camera, terminal)
/// from every logged-in user's --server process via IPC.
/// The root service cannot read connection state directly since connections
/// live in user --server processes. Handles fast user switching by querying
/// all GUI users, including the login-window server at UID 0. Falls back to
/// false (assumes sessions active) on any IPC error to avoid updating during
/// an unknown session state.
#[cfg(target_os = "macos")]
pub fn has_no_active_conns_ipc() -> bool {
    let result = match hbb_common::tokio::runtime::Runtime::new() {
        Ok(rt) => rt.block_on(query_no_active_conns_ipc()),
        Err(err) => Err(hbb_common::anyhow::anyhow!(
            "failed to create IPC runtime: {err}"
        )),
    };
    match result {
        Ok(no_active_conns) => no_active_conns,
        Err(err) => {
            log::warn!(
                "[root-update] Unable to determine active connection state; deferring update: {}",
                err
            );
            false
        }
    }
}

#[cfg(target_os = "macos")]
async fn query_no_active_conns_ipc() -> ResultType<bool> {
    const IPC_TIMEOUT_MS: u64 = 1_000;
    // An empty GUI user set maps to UID 0 so LoginWindow must also confirm it is idle.
    let uids = crate::platform::get_logged_in_uids();
    for uid in uids {
        let mut conn = crate::ipc::connect_for_uid(IPC_TIMEOUT_MS, uid, "")
            .await
            .map_err(|err| {
                hbb_common::anyhow::anyhow!("IPC connection failed for uid {uid}: {err}")
            })?;
        conn.send(&crate::ipc::Data::HasNoActiveConns(None))
            .await
            .map_err(|err| hbb_common::anyhow::anyhow!("IPC send failed for uid {uid}: {err}"))?;
        match conn.next_timeout(IPC_TIMEOUT_MS).await {
            Ok(Some(crate::ipc::Data::HasNoActiveConns(Some(true)))) => {}
            Ok(Some(crate::ipc::Data::HasNoActiveConns(Some(false)))) => return Ok(false),
            Ok(Some(_)) => bail!("unexpected active-connection IPC response for uid {uid}"),
            Ok(None) => bail!("active-connection IPC closed for uid {uid}"),
            Err(err) => bail!("active-connection IPC failed for uid {uid}: {err}"),
        }
    }
    Ok(true)
}

#[cfg(target_os = "macos")]
fn wait_for_failed_update_retry() {
    const FAILURE_MARKER: &str = "/var/root/.rustdeskupdate_failed";
    let marker = std::path::Path::new(FAILURE_MARKER);
    if !marker.exists() {
        return;
    }

    // The updater script records failure immediately before launchd restarts
    // the old daemon. Preserve the retry deadline across that restart instead
    // of consuming the marker and retrying the same broken release in 30 sec.
    let remaining = std::fs::metadata(marker)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| {
            std::time::SystemTime::now()
                .duration_since(modified)
                .ok()
        })
        .map(|elapsed| RETRY_INTERVAL.saturating_sub(elapsed))
        .unwrap_or(RETRY_INTERVAL);
    if !remaining.is_zero() {
        log::info!(
            "[root-update] Previous update failed; retrying in {} seconds.",
            remaining.as_secs()
        );
        std::thread::sleep(remaining);
    }
    match std::fs::remove_file(marker) {
        Ok(()) => log::info!("[root-update] Previous update retry interval elapsed."),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => log::warn!("[root-update] Failed to clear failure marker: {}", err),
    }
}

/// Starts the background silent auto-update scheduler for macOS.
/// Called from `start_os_service()` which runs as root via LaunchDaemon.
#[cfg(target_os = "macos")]
pub fn start_auto_update_macos() {
    let spawn_result = std::thread::Builder::new()
        .name("rustdesk-auto-update".to_owned())
        .spawn(|| {
            log::info!("[root-update] Auto-update scheduler thread started.");
            std::thread::sleep(INITIAL_CHECK_DELAY);
            wait_for_failed_update_retry();
            let mut interval = DUR_ONE_DAY;
            loop {
                log::info!("[root-update] Running scheduled update check...");
                let no_active_conns = has_no_active_conns_ipc();
                if !no_active_conns {
                    log::info!("[root-update] Active session in progress, retrying in 10 min.");
                    interval = MIN_INTERVAL;
                } else {
                    match check_update_as_root() {
                        Ok(update_started) => {
                            if update_started {
                                // The replacement script is detached and may fail
                                // after this process returns. Always retry at the
                                // failure interval until the new daemon replaces us.
                                interval = RETRY_INTERVAL;
                            } else {
                                interval = DUR_ONE_DAY;
                            }
                        }
                        Err(e) => {
                            log::error!("[root-update] Update check failed: {}", e);
                            interval = RETRY_INTERVAL;
                        }
                    }
                }
                std::thread::sleep(interval);
            }
        });
    if let Err(err) = spawn_result {
        log::error!("[root-update] Failed to start scheduler thread: {}", err);
    }
}

#[cfg(target_os = "macos")]
pub fn check_update_as_root() -> ResultType<bool> {
    let _update_lock = acquire_mac_update_lock()?;
    // Allow-auto-update setting
    if !config::Config::get_bool_option(keys::OPTION_ALLOW_AUTO_UPDATE) {
        log::info!("[root-update] Auto update is disabled, skipping.");
        return Ok(false);
    }
    if crate::is_custom_client() {
        log::info!("[root-update] Custom client detected, skipping stock update.");
        return Ok(false);
    }
    // Clean up only old temp dirs from previous failed updates. The detached
    // installer keeps using its update directory after this process exits and
    // releases the advisory lock, so a newly-started daemon must not remove a
    // directory that still belongs to the active transaction.
    if let Ok(entries) = std::fs::read_dir("/tmp") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with(".rustdeskupdate-root-")
                || name_str.starts_with(".rustdeskdownload-")
            {
                let path = entry.path();
                let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                let mode = metadata.mode() & 0o7777;
                let is_stale = metadata
                    .modified()
                    .ok()
                    .and_then(|modified| std::time::SystemTime::now().duration_since(modified).ok())
                    .is_some_and(|age| age >= RETRY_INTERVAL);
                if metadata.file_type().is_dir() && metadata.uid() == 0 && mode == 0o700 && is_stale
                {
                    if let Err(err) = std::fs::remove_dir_all(&path) {
                        log::warn!(
                            "[root-update] Failed to remove stale temp dir {}: {}",
                            path.display(),
                            err
                        );
                    }
                }
            }
        }
    }
    if let Err(e) = do_check_software_update() {
        bail!("[root-update] Failed to check for software update: {}", e);
    }
    let update_url = crate::common::SOFTWARE_UPDATE_URL.lock().unwrap().clone();
    if update_url.is_empty() {
        log::info!("[root-update] No update available.");
        return Ok(false);
    }
    let query = current_update_artifact_query(false);
    let artifact = verified_update_artifact_from_release_page_url(&update_url, &query)?;
    let dmg_url = artifact.url.as_str();
    log::info!(
        "[root-update] New version: {}, downloading from {}",
        artifact.version,
        dmg_url
    );
    // Validate URL against GitHub release allowlist before downloading as root
    let Some(file_path_validated) = get_update_download_file_from_url(dmg_url) else {
        bail!("[root-update] URL failed allowlist check: {}", dmg_url);
    };
    drop(file_path_validated);
    // Use mktemp so a local user cannot pre-create a predictable path and
    // permanently deny updates for a reused service PID.
    let private_tmp_output = std::process::Command::new("/usr/bin/mktemp")
        .args(["-d", "/tmp/.rustdeskdownload-XXXXXX"])
        .output()?;
    if !private_tmp_output.status.success() {
        bail!(
            "[root-update] Failed to create private download directory: {}",
            String::from_utf8_lossy(&private_tmp_output.stderr).trim()
        );
    }
    let private_tmp = String::from_utf8(private_tmp_output.stdout)
        .map_err(|err| hbb_common::anyhow::anyhow!("[root-update] mktemp output error: {}", err))?
        .trim()
        .to_owned();
    if private_tmp.is_empty() {
        bail!("[root-update] mktemp returned an empty download directory");
    }
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&private_tmp, std::fs::Permissions::from_mode(0o700))?;
    }
    let file_path = Path::new(&private_tmp).join(&artifact.file_name);
    let tmp_path = file_path.to_string_lossy().to_string();
    if let Err(err) =
        ensure_verified_update_artifact(dmg_url, &file_path, artifact.size, &artifact.sha256)
    {
        if let Err(cleanup_err) = std::fs::remove_dir_all(&private_tmp) {
            log::warn!(
                "[root-update] Failed to remove temp dir {}: {}",
                private_tmp,
                cleanup_err
            );
        }
        return Err(err);
    }
    log::info!("[root-update] Downloaded and verified at {}", tmp_path);
    // Recheck active sessions before installing — download can take minutes
    if !has_no_active_conns_ipc() {
        if let Err(e) = std::fs::remove_dir_all(&private_tmp) {
            log::warn!("[root-update] Failed to remove temp dir {}: {}", private_tmp, e);
        }
        bail!("[root-update] Active session started during download, deferring update.");
    }
    // Install silently as root
    let result = crate::platform::update_from_dmg_as_root(&tmp_path, &artifact.version);
    // Clean up download directory
    if let Err(e) = std::fs::remove_dir_all(&private_tmp) {
        log::warn!(
            "[root-update] Failed to remove temp dir {}: {}",
            private_tmp,
            e
        );
    }
    result.map(|_| true)
}


#[cfg(all(test, target_os = "windows"))]
mod managed_network_tests {
    use super::*;
    #[test]
    fn resume_requires_the_exact_remaining_package_range() {
        assert!(valid_managed_resume(Some("bytes 40-99/100"), 40, 100));
        for range in [
            None,
            Some("bytes 0-99/100"),
            Some("bytes 40-89/100"),
            Some("bytes 40-99/101"),
        ] {
            assert!(!valid_managed_resume(range, 40, 100));
        }
        assert!(!valid_managed_resume(Some("bytes 0-99/100"), 0, 100));
    }

    #[test]
    fn only_approved_https_update_redirects() {
        for value in [
            "https://github.com/onecat/rustdesk/releases/download/managed-update/stable.json",
            "https://gh.catmak.name/https://github.com/onecat/rustdesk/releases/download/managed-update/stable.json",
            "https://release-assets.githubusercontent.com/a?signature=x",
            "https://objects.githubusercontent.com/a",
            "https://github-releases.githubusercontent.com/a",
        ] {
            assert!(allowed_update_destination(&reqwest::Url::parse(value).unwrap()));
        }
        for value in [
            "http://github.com/a", "https://github.com:444/a", "https://github.com.evil.test/a",
            "https://user@github.com/a", "https://github.com@evil.test/a",
            "https://api.github.com/a", "https://127.0.0.1/a", "https://evil.test/a",
        ] {
            assert!(!allowed_update_destination(&reqwest::Url::parse(value).unwrap()));
        }
    }
}
