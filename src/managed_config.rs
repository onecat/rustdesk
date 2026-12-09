use base::config::keys;
use hbb_common::{
    config::{self, Config},
    lazy_static,
    sysinfo::System,
};
use std::{collections::HashMap, net::Ipv4Addr, sync::Mutex};
#[cfg(not(target_os = "windows"))]
use hbb_common::sysinfo::Disks;

pub(crate) const MANAGED_VERSION: &str = "1.5.3-R13";
pub(crate) const MANAGED_BUILD: u64 = 1028;
// Existing public server key, shared by configuration and socket authentication.
pub(crate) const MANAGED_SERVER_PUBLIC_KEY: &str = "LmNVkrH1xApjMUUdBggKBz9NCieG+jBS8te9pmrdZcQ=";
pub(crate) const MANAGED_UPDATE_MANIFEST_BASE: &str =
    "https://github.com/onecat/rustdesk/releases/download/managed-update";
pub(crate) const MANAGED_GITHUB_FALLBACK_PREFIX: &str = "https://gh.catmak.name/";

pub(crate) fn managed_updates_enabled() -> bool {
    cfg!(target_os = "windows")
}

pub(crate) fn managed_password_policy_enabled() -> bool {
    cfg!(target_os = "windows")
}

pub(crate) fn managed_update_channel() -> String {
    "stable".to_owned()
}

pub(crate) fn managed_update_manifest_url() -> String {
    format!(
        "{}/{}.json",
        MANAGED_UPDATE_MANIFEST_BASE,
        managed_update_channel()
    )
}

lazy_static::lazy_static! {
    /// Reuse one sysinfo instance so CPU utilization has a previous sample and
    /// the dashboard does not repeatedly rebuild expensive system state.
    static ref MANAGED_SYSTEM_INFO: Mutex<System> = Mutex::new(System::new());
    static ref MANAGED_LAN_ROUTES: Mutex<HashMap<String, ManagedLanRoute>> =
        Mutex::new(HashMap::new());
}

// Apply cfg to the whole macro invocation, not an individual static ref:
// lazy_static's generated impls do not all inherit per-entry attributes.
#[cfg(not(target_os = "windows"))]
lazy_static::lazy_static! {
    static ref MANAGED_DISKS: Mutex<Disks> = Mutex::new(Disks::new());
}

#[cfg(target_os = "windows")]
static MANAGED_DASHBOARD_DISK: Mutex<Option<(u64, u64)>> = Mutex::new(None);

#[derive(Clone, Default)]
struct ManagedLanRoute {
    reported_ips: Vec<String>,
    source_ips: Vec<String>,
}

// Only query the system drive for the dashboard. Do not enumerate all
// volumes (including remote/removable media) every minute.
#[cfg(target_os = "windows")]
fn dashboard_disk(refresh: bool) -> (Option<u64>, Option<u64>, bool) {
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW}};
    let Ok(mut cache) = MANAGED_DASHBOARD_DISK.lock() else {
        return (None, None, false);
    };
    let mut refreshed = false;
    if refresh {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
        let bytes = drive.as_bytes();
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let path = [bytes[0].to_ascii_uppercase() as u16, b':' as u16, b'\\' as u16, 0];
            let (mut total, mut free) = (0u64, 0u64);
            if unsafe { GetDriveTypeW(PCWSTR(path.as_ptr())) } == 3
                && unsafe { GetDiskFreeSpaceExW(PCWSTR(path.as_ptr()), Some(&mut free), Some(&mut total), None) }.is_ok()
                && total > 0 && free <= total
            {
                *cache = Some((total, free));
                refreshed = true;
            }
        }
    }
    match *cache {
        Some((total, free)) => (Some(total), Some(free), refreshed),
        None => (None, None, false),
    }
}

/// Lightweight system snapshot for the Cat dashboard.
///
/// Memory values follow the sysinfo 0.29 representation and are passed through
/// unchanged; the Flutter side formats them defensively. Disk enumeration is
/// intentionally optional so the common 10-second refresh does not rescan
/// volumes. The UI requests disk data only on first display and every 60 seconds.
pub(crate) fn managed_system_info_json(refresh_disk: bool) -> String {
    let mut sys = match MANAGED_SYSTEM_INFO.lock() {
        Ok(sys) => sys,
        Err(_) => return "{}".to_owned(),
    };

    sys.refresh_cpu();
    sys.refresh_memory();

    let cpu_usage = sys.global_cpu_info().cpu_usage();
    let cpu_brand = sys
        .cpus()
        .first()
        .map(|cpu| cpu.brand().trim().to_owned())
        .unwrap_or_default();

    // Release the CPU/memory mutex before the optional disk query.
    let memory_total = sys.total_memory();
    let memory_used = sys.used_memory();
    let uptime = sys.uptime();
    drop(sys);
    #[cfg(target_os = "windows")]
    let (disk_total, disk_available, disk_refreshed) = dashboard_disk(refresh_disk);
    #[cfg(not(target_os = "windows"))]
    let (disk_total, disk_available, disk_refreshed) = {
    let system_drive = std::env::var("SystemDrive")
        .unwrap_or_else(|_| "C:".to_owned())
        .to_lowercase();
    let (total, free) = match MANAGED_DISKS.lock() {
        Ok(mut disks) => {
            if refresh_disk {
                disks.refresh_list();
                disks.refresh();
            }
            disks
                .list()
                .iter()
                .find(|disk| {
                    disk.mount_point()
                        .to_string_lossy()
                        .to_lowercase()
                        .starts_with(&system_drive)
                })
                .map(|disk| (disk.total_space(), disk.available_space()))
                .unwrap_or((0, 0))
        }
        Err(_) => (0, 0),
    };
    (Some(total), Some(free), refresh_disk && total > 0 && free <= total)
    };

    serde_json::json!({
        "cpu_usage": cpu_usage,
        "cpu_brand": cpu_brand,
        "memory_total": memory_total,
        "memory_used": memory_used,
        "uptime": uptime,
        "disk_total": disk_total,
        "disk_available": disk_available,
        "disk_refreshed": disk_refreshed,
    })
    .to_string()
}

#[cfg(target_os = "windows")]
const MANAGED_TELEMETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(300);

#[cfg(target_os = "windows")]
fn managed_telemetry_due(age: Option<std::time::Duration>) -> bool {
    age.map_or(true, |age| age >= MANAGED_TELEMETRY_INTERVAL)
}

/// Device telemetry is cached by the sync loop, not by remote session workers.
/// Refresh on demand at most once per five minutes; sysinfo and heartbeat share the snapshot.
#[cfg(target_os = "windows")]
#[derive(Default)]
pub(crate) struct ManagedTelemetry {
    snapshot: Option<(std::time::Instant, serde_json::Value)>,
}

#[cfg(target_os = "windows")]
impl ManagedTelemetry {
    pub(crate) fn append_to(&mut self, target: &mut serde_json::Value) {
        let Some(target) = target.as_object_mut() else {
            return;
        };
        if managed_telemetry_due(self.snapshot.as_ref().map(|(at, _)| at.elapsed())) {
            let snapshot = collect_managed_telemetry();
            self.snapshot = Some((std::time::Instant::now(), snapshot));
        }
        if let Some((_, snapshot)) = self.snapshot.as_ref() {
            if let Some(fields) = snapshot.as_object() {
                // A telemetry extension must not overwrite existing native keys.
                for (key, value) in fields {
                    target.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
        }
    }
}

#[cfg(any(test, target_os = "windows"))]
fn valid_telemetry_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !ip.is_link_local()
        && ip != Ipv4Addr::BROADCAST
        && ip.octets()[0] != 0
}

#[cfg(any(test, target_os = "windows"))]
fn select_telemetry_network(
    default_index: Option<u32>,
    adapters: &[serde_json::Value],
) -> (Option<String>, Option<String>) {
    // Prefer the active adapter on the local default route. Otherwise retain
    // the R10 deterministic private-address/MAC fallback. Never mix adapters.
    let selected = adapters.iter().filter_map(|adapter| {
        let index = adapter["index"].as_u64().and_then(|n| u32::try_from(n).ok())?;
        let ip = adapter["ipv4"].as_array()?.iter()
            .filter_map(|v| v.as_str()?.parse::<Ipv4Addr>().ok())
            .filter(|ip| valid_telemetry_ipv4(*ip))
            .min_by_key(|ip| (!ip.is_private(), u32::from(*ip)))?;
        let mac = adapter["mac_address"].as_str().filter(|mac| {
            !mac.is_empty() && *mac != "00:00:00:00:00:00"
                && !mac.eq_ignore_ascii_case("ff:ff:ff:ff:ff:ff")
        }).map(str::to_owned);
        Some((index, ip, mac))
    }).min_by_key(|(index, ip, mac)| (
        Some(*index) != default_index, !ip.is_private(), mac.is_none(), u32::from(*ip), *index
    ));
    match selected {
        Some((_, ip, mac)) => (Some(ip.to_string()), mac),
        None => (None, None),
    }
}

#[cfg(target_os = "windows")]
fn telemetry_network() -> (Option<String>, Option<String>) {
    let (index, adapters) = crate::managed_assets::telemetry_adapters();
    select_telemetry_network(index, &adapters)
}

#[cfg(target_os = "windows")]
fn telemetry_service_running() -> Option<bool> {
    use windows_service::{
        service::{ServiceAccess, ServiceState},
        service_manager::{ServiceManager, ServiceManagerAccess},
    };

    // A failed SCM query is unknown, not a confirmed stopped service.
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).ok()?;
    let service = manager.open_service(crate::get_app_name(), ServiceAccess::QUERY_STATUS).ok()?;
    let status = service.query_status().ok()?;
    Some(status.current_state == ServiceState::Running)
}

#[cfg(target_os = "windows")]
fn collect_managed_telemetry() -> serde_json::Value {
    let (local_ip, mac_address) = telemetry_network();
    let (os_build, os_ubr) = read_managed_windows_version()
        .map(|(_, build, _, ubr)| (build.parse::<u32>().ok().filter(|n| *n > 0), ubr))
        .unwrap_or((None, None));
    serde_json::json!({
        "client_name": "CatDesk",
        "managed_version": MANAGED_VERSION,
        "managed_build": MANAGED_BUILD,
        "local_ip": local_ip,
        "mac_address": mac_address,
        "arch": std::env::consts::ARCH,
        "os_build": os_build,
        "os_ubr": os_ubr,
        "uptime": unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000,
        "service_running": telemetry_service_running(),
        "installed": crate::platform::windows::is_installed(),
    })
}

fn valid_managed_lan_ipv4(value: &str) -> Option<String> {
    let ip = value.parse::<Ipv4Addr>().ok()?;
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return None;
    }
    Some(ip.to_string())
}

/// Route metadata observed during the current discovery pass. The RustDesk
/// protobuf has no dedicated IP field, so Cat clients advertise their selected
/// local interface IPv4 in PeerDiscovery.misc while the UDP source is retained
/// separately for diagnostics.
pub(crate) fn clear_managed_lan_routes() {
    if let Ok(mut routes) = MANAGED_LAN_ROUTES.lock() {
        routes.clear();
    }
}

pub(crate) fn record_managed_lan_route(
    peer_id: &str,
    reported_ip: Option<&str>,
    source_ip: &str,
) {
    if peer_id.is_empty() {
        return;
    }
    let source_ip = valid_managed_lan_ipv4(source_ip);
    let reported_ip = reported_ip.and_then(valid_managed_lan_ipv4);
    if source_ip.is_none() && reported_ip.is_none() {
        return;
    }

    if let Ok(mut routes) = MANAGED_LAN_ROUTES.lock() {
        let route = routes.entry(peer_id.to_owned()).or_default();
        if let Some(ip) = reported_ip {
            if !route.reported_ips.contains(&ip) {
                route.reported_ips.push(ip);
            }
        }
        if let Some(ip) = source_ip {
            if !route.source_ips.contains(&ip) {
                route.source_ips.push(ip);
            }
        }
    }
}

/// Pick the most useful IPv4 address for direct LAN access.
/// Prefer an address sharing the longest local subnet prefix; fall back to a
/// private/link-local address when no local subnet matches.
fn preferred_lan_ipv4(ip_mac: &std::collections::HashMap<String, String>) -> String {
    let interfaces = default_net::get_interfaces();
    let mut candidates: Vec<Ipv4Addr> = ip_mac
        .keys()
        .filter_map(|ip| ip.parse::<Ipv4Addr>().ok())
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast())
        .collect();
    candidates.sort_by_key(|ip| u32::from(*ip));
    candidates.dedup();

    let mut best: Option<(u32, u32, Ipv4Addr)> = None;
    for candidate in candidates {
        let candidate_num = u32::from(candidate);
        let mut score = if candidate.is_private() {
            100
        } else if candidate.is_link_local() {
            20
        } else {
            10
        };

        for interface in &interfaces {
            for local in &interface.ipv4 {
                if local.addr.is_loopback() || local.addr.is_unspecified() {
                    continue;
                }
                let mask = u32::from(local.netmask);
                if mask != 0 && (candidate_num & mask) == (u32::from(local.addr) & mask) {
                    score = score.max(1000 + mask.count_ones());
                }
            }
        }

        match best {
            None => best = Some((score, candidate_num, candidate)),
            Some((best_score, best_num, _))
                if score > best_score || (score == best_score && candidate_num < best_num) =>
            {
                best = Some((score, candidate_num, candidate));
            }
            _ => {}
        }
    }

    best.map(|(_, _, ip)| ip.to_string()).unwrap_or_default()
}

/// Rich LAN peer cache for the Cat Managed LAN page. RustDesk's native
/// discovery code already marks cached peers offline before each scan and
/// merges multiple IP/MAC pairs for the same peer.
pub(crate) fn managed_lan_peers_json() -> String {
    let routes = MANAGED_LAN_ROUTES
        .lock()
        .map(|routes| routes.clone())
        .unwrap_or_default();
    let peers: Vec<serde_json::Value> = config::LanPeers::load()
        .peers
        .into_iter()
        .map(|peer| {
            let route = routes.get(&peer.id).cloned().unwrap_or_default();
            let preferred_ip = if route.reported_ips.is_empty() {
                preferred_lan_ipv4(&peer.ip_mac)
            } else {
                let reported: HashMap<String, String> = route
                    .reported_ips
                    .iter()
                    .cloned()
                    .map(|ip| (ip, String::new()))
                    .collect();
                preferred_lan_ipv4(&reported)
            };
            serde_json::json!({
                "id": peer.id,
                "hostname": peer.hostname,
                "username": peer.username,
                "platform": peer.platform,
                "online": peer.online,
                "preferred_ip": preferred_ip,
                "reported_ips": route.reported_ips,
                "source_ips": route.source_ips,
                "ip_mac": peer.ip_mac,
            })
        })
        .collect();
    serde_json::to_string(&peers).unwrap_or_else(|_| "[]".to_owned())
}

/// Expose the enforced Managed endpoints read-only to the Managed diagnostics UI.
pub(crate) fn managed_server_config_json() -> String {
    serde_json::json!({
        "rendezvous": "rustdesk-server.catmak.name",
        "rendezvous_port": 21116,
        "relay": "rustdesk-relay.catmak.name",
        "relay_port": 21117,
        "api": "rustdesk-api.catmak.name",
        "api_port": 443,
        "direct_port": 21118,
        "lan_discovery_reply": true,
    })
    .to_string()
}



/// This build intentionally locks its private-server policy.
pub(crate) fn server_settings_locked() -> bool {
    true
}

/// Reject alternate ID servers even if a caller bypasses the UI.
pub(crate) fn check_managed_peer(peer: &str, has_other_server: bool) -> hbb_common::ResultType<()> {
    if server_settings_locked() && (peer.contains('@') || has_other_server) {
        hbb_common::bail!("Cross-server connections are disabled by CatDesk policy");
    }
    Ok(())
}

/// A server-supplied relay must not introduce an arbitrary network destination.
pub(crate) fn check_managed_relay(endpoint: &str) -> hbb_common::ResultType<()> {
    if server_settings_locked() && !endpoint.eq_ignore_ascii_case("rustdesk-relay.catmak.name:21117") {
        hbb_common::bail!("Relay destination is not permitted by CatDesk policy");
    }
    Ok(())
}

#[cfg(test)]
mod managed_network_tests {
    #[test]
    fn cross_server_ids_are_rejected_but_direct_targets_are_retained() {
        for peer in ["123456789", "192.168.1.5", "host.example:21118", "[2001:db8::1]:21118"] {
            assert!(super::check_managed_peer(peer, false).is_ok());
            assert!(super::check_managed_peer(peer, true).is_err());
        }
        for peer in ["123@public", "123@other.example", "123@rustdesk-server.catmak.name"] {
            assert!(super::check_managed_peer(peer, false).is_err());
        }
    }

    #[test]
    fn only_private_relay_is_permitted() {
        assert!(super::check_managed_relay("rustdesk-relay.catmak.name:21117").is_ok());
        for endpoint in ["rs-ny.rustdesk.com:21117", "rustdesk-relay.catmak.name:443",
            "rustdesk-relay.catmak.name.evil.test:21117", "127.0.0.1:21117",
            "wss://rustdesk-relay.catmak.name/ws/relay"] {
            assert!(super::check_managed_relay(endpoint).is_err());
        }
    }
    #[test]
    fn managed_api_and_rendezvous_do_not_accept_overrides() {
        #[cfg(target_os = "windows")]
        {
            assert_eq!(hbb_common::config::Config::get_rendezvous_server(), "rustdesk-server.catmak.name:21116");
            assert_eq!(hbb_common::config::Config::get_rendezvous_servers(), vec!["rustdesk-server.catmak.name".to_owned()]);
            assert!(hbb_common::webrtc::WebRTCStream::default_stun_servers().is_empty());
        }
        assert_eq!(crate::common::get_custom_rendezvous_server("other.example".into()), "rustdesk-server.catmak.name");
        assert_eq!(crate::common::get_api_server("https://other.example".into(), "other.example".into()),
            if hbb_common::config::Config::no_register_device() { "" } else { "https://rustdesk-api.catmak.name" });
        assert!(!crate::common::get_webrtc_enabled());
    }
}

/// Version checks against the public RustDesk update service are disabled.
pub(crate) fn version_check_disabled() -> bool {
    true
}

/// Cat Managed keeps the incoming-session permission window hidden on Windows.
/// Session visibility is retained through the tray tooltip/session count.
pub(crate) fn connection_manager_hidden() -> bool {
    cfg!(target_os = "windows")
}

/// Detect the Windows secure/locked desktop without treating ordinary focus
/// changes or minimization as a lock event. A secure desktop also covers UAC
/// secure prompts, where relocking the local management UI is conservative.
#[cfg(target_os = "windows")]
pub(crate) fn windows_session_locked() -> bool {
    use winapi::um::winuser::{
        CloseDesktop, OpenInputDesktop, SwitchDesktop, DESKTOP_SWITCHDESKTOP,
    };

    unsafe {
        let desktop = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        if desktop.is_null() {
            return true;
        }
        let unlocked = SwitchDesktop(desktop) != 0;
        CloseDesktop(desktop);
        !unlocked
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn windows_session_locked() -> bool {
    false
}

/// Read password-derived material injected only into the final Windows build.
///
/// The public repository never contains the plaintext permanent password.
/// GitHub Actions derives the authentication hash from the password secret and
/// the public, stable Managed salt, then injects both at compile time.
#[cfg(target_os = "windows")]
fn installed_password_material(hash_name: &str, salt_name: &str) -> Option<(String, String)> {
    use winreg::{
        enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY},
        RegKey,
    };

    let root = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = root
        .open_subkey_with_flags(
            r"SOFTWARE\RustDesk\Managed",
            KEY_READ | KEY_WOW64_64KEY,
        )
        .ok()?;
    let storage: String = key.get_value(hash_name).ok()?;
    let salt: String = key.get_value(salt_name).ok()?;
    if storage.starts_with("00") && storage.len() > 2 && !salt.is_empty() {
        Some((storage, salt))
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn installed_password_material(_hash_name: &str, _salt_name: &str) -> Option<(String, String)> {
    None
}

fn preset_password_material() -> Option<(String, String)> {
    if let Some(material) =
        installed_password_material("RemotePasswordStorage", "RemotePasswordSalt")
    {
        return Some(material);
    }

    let storage = option_env!("RUSTDESK_FIXED_PASSWORD_HASH").unwrap_or("");
    let salt = option_env!("RUSTDESK_FIXED_PASSWORD_SALT").unwrap_or("");
    if storage.starts_with("00") && storage.len() > 2 && !salt.is_empty() {
        Some((storage.to_owned(), salt.to_owned()))
    } else {
        None
    }
}

/// Verify the managed settings/uninstall password against the same
/// build-time material used by RustDesk permanent-password authentication.
/// No plaintext password is embedded in the public source or final binary.
pub(crate) fn verify_fixed_password(input: &str) -> bool {
    if input.is_empty() {
        return false;
    }
    let Some((storage, salt)) = preset_password_material() else {
        return false;
    };
    let Some(expected) = config::decode_preset_password_h1_from_storage(&storage) else {
        return false;
    };
    let actual = config::compute_permanent_password_h1(input, &salt);

    // Constant-time comparison for the fixed-size SHA-256 value.
    let mut diff = 0u8;
    for i in 0..actual.len() {
        diff |= actual[i] ^ expected[i];
    }
    diff == 0
}

/// Read the dedicated Cat dashboard administrator credential injected at build time.
///
/// Managed builds support a separate RUSTDESK_ADMIN_PASSWORD repository secret. The CI
/// pipeline may temporarily fall back to the remote-access secret if the new
/// secret has not been configured yet, allowing a non-breaking migration.
fn preset_admin_password_material() -> Option<(String, String)> {
    if let Some(material) =
        installed_password_material("AdminPasswordStorage", "AdminPasswordSalt")
    {
        return Some(material);
    }

    let storage = option_env!("RUSTDESK_ADMIN_PASSWORD_HASH").unwrap_or("");
    let salt = option_env!("RUSTDESK_ADMIN_PASSWORD_SALT").unwrap_or("");
    if storage.starts_with("00") && storage.len() > 2 && !salt.is_empty() {
        Some((storage.to_owned(), salt.to_owned()))
    } else {
        None
    }
}

/// Validate the local Cat management-mode password without exposing plaintext.
pub(crate) fn verify_admin_password(input: &str) -> bool {
    if input.is_empty() {
        return false;
    }
    let Some((storage, salt)) = preset_admin_password_material() else {
        return false;
    };
    let Some(expected) = config::decode_preset_password_h1_from_storage(&storage) else {
        return false;
    };
    let actual = config::compute_permanent_password_h1(input, &salt);

    let mut diff = 0u8;
    for i in 0..actual.len() {
        diff |= actual[i] ^ expected[i];
    }
    diff == 0
}

/// Apply managed's enforced client policy after any external/custom configuration.
pub(crate) fn apply() {
    let has_preset_password = if let Some((storage, salt)) = preset_password_material() {
        {
            let mut hard = config::HARD_SETTINGS.write().unwrap();
            hard.insert("password".to_owned(), storage);
            hard.insert("salt".to_owned(), salt);
        }

        // Remove an old locally persisted password so the injected preset password
        // remains authoritative when upgrading an existing RustDesk installation.
        if !Config::is_disable_change_permanent_password() {
            let _ = Config::set_permanent_password("");
        }
        true
    } else {
        false
    };

    {
        // Hide account-related pages/features in this managed client.
        config::HARD_SETTINGS
            .write()
            .unwrap()
            .insert("disable-account".to_owned(), "Y".to_owned());
    }

    {
        let mut settings = config::OVERWRITE_SETTINGS.write().unwrap();
        for (key, value) in [
            (
                keys::OPTION_CUSTOM_RENDEZVOUS_SERVER,
                "rustdesk-server.catmak.name",
            ),
            (keys::OPTION_RELAY_SERVER, "rustdesk-relay.catmak.name"),
            (
                keys::OPTION_API_SERVER,
                "https://rustdesk-api.catmak.name",
            ),
            (
                keys::OPTION_KEY,
                MANAGED_SERVER_PUBLIC_KEY,
            ),
            (keys::OPTION_ALLOW_AUTO_UPDATE, "N"),
            (keys::OPTION_ENABLE_LAN_DISCOVERY, "Y"),
            (keys::OPTION_DIRECT_SERVER, "Y"),
            (keys::OPTION_DIRECT_ACCESS_PORT, "21118"),
            (keys::OPTION_ALLOW_REMOTE_CONFIG_MODIFICATION, "Y"),
            ("stop-service", "N"),
        ] {
            settings.insert(key.to_owned(), value.to_owned());
        }
        if managed_password_policy_enabled() {
            settings.insert(keys::OPTION_APPROVE_MODE.to_owned(), "password".to_owned());
            settings.insert(keys::OPTION_VERIFICATION_METHOD.to_owned(), "use-both-passwords".to_owned());
            settings.insert(keys::OPTION_TEMPORARY_PASSWORD_LENGTH.to_owned(), "8".to_owned());
        } else if has_preset_password {
            settings.insert(keys::OPTION_APPROVE_MODE.to_owned(), "password".to_owned());
            settings.insert(keys::OPTION_VERIFICATION_METHOD.to_owned(), "use-permanent-password".to_owned());
        }
    }

    {
        let mut local = config::OVERWRITE_LOCAL_SETTINGS.write().unwrap();
        local.insert(keys::OPTION_ENABLE_CHECK_UPDATE.to_owned(), "N".to_owned());
        local.insert(keys::OPTION_ENABLE_WEBRTC.to_owned(), "N".to_owned());
    }

    // These are user-overridable defaults, not enforced settings.
    // Explicit per-user display choices continue to take precedence.
    {
        let mut defaults = config::DEFAULT_DISPLAY_SETTINGS.write().unwrap();
        defaults.insert(keys::OPTION_VIEW_STYLE.to_owned(), "adaptive".to_owned());
        defaults.insert(keys::OPTION_SCROLL_STYLE.to_owned(), "scrollbar".to_owned());
    }

    {
        let mut builtin = config::BUILTIN_SETTINGS.write().unwrap();
        for (key, value) in [
            (keys::OPTION_HIDE_SERVER_SETTINGS, "Y"),
            (keys::OPTION_HIDE_HELP_CARDS, "Y"),
            (keys::OPTION_HIDE_STOP_SERVICE, "Y"),
            (keys::OPTION_HIDE_REMOTE_PRINTER_SETTINGS, "Y"),
            (keys::OPTION_ALLOW_DEEP_LINK_SERVER_SETTINGS, "N"),
        ] {
            builtin.insert(key.to_owned(), value.to_owned());
        }
        if has_preset_password {
            builtin.insert(
                keys::OPTION_REMOVE_PRESET_PASSWORD_WARNING.to_owned(),
                "Y".to_owned(),
            );
            builtin.insert(
                keys::OPTION_DISABLE_CHANGE_PERMANENT_PASSWORD.to_owned(),
                "Y".to_owned(),
            );
        }
    }
}


// Windows 11 still reports NT 10.0, and registry ProductName can keep the
// Windows 10 branding after an upgrade. Use the actual OS build to distinguish
// Windows 10 from Windows 11 without misclassifying Windows Server.
#[cfg(any(test, target_os = "windows"))]
fn format_managed_windows_version(
    product_name: &str,
    build_number: &str,
    display_version: &str,
    ubr: u32,
) -> String {
    let name = product_name.trim();
    if name.is_empty() {
        return String::new();
    }
    let build_number = build_number.trim();
    let build = build_number.parse::<u32>().unwrap_or(0);
    let name = if build >= 22000 && name.starts_with("Windows 10") {
        name.replacen("Windows 10", "Windows 11", 1)
    } else {
        name.to_owned()
    };
    let version = display_version.trim();
    let mut parts = vec![name];
    if !version.is_empty() {
        parts.push(version.to_owned());
    }
    if build > 0 {
        let build_text = if ubr > 0 {
            format!("Build {}.{}", build_number, ubr)
        } else {
            format!("Build {}", build_number)
        };
        parts.push(format!("({})", build_text));
    }
    parts.join(" ")
}

#[cfg(target_os = "windows")]
fn read_managed_windows_version() -> Option<(String, String, String, Option<u32>)> {
    use winreg::{
        enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY},
        RegKey,
    };

    let root = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(key) = root.open_subkey_with_flags(
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        KEY_READ | KEY_WOW64_64KEY,
    ) else {
        return None;
    };
    let product: String = key.get_value("ProductName").unwrap_or_default();
    let build: String = key
        .get_value("CurrentBuildNumber")
        .or_else(|_| key.get_value("CurrentBuild"))
        .unwrap_or_default();
    let display: String = key.get_value("DisplayVersion").unwrap_or_default();
    let ubr: Option<u32> = key.get_value("UBR").ok();
    Some((product, build, display, ubr))
}

#[cfg(target_os = "windows")]
pub(crate) fn managed_windows_version() -> String {
    read_managed_windows_version()
        .map(|(product, build, display, ubr)| {
            format_managed_windows_version(&product, &build, &display, ubr.unwrap_or_default())
        })
        .unwrap_or_default()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn managed_windows_version() -> String {
    String::new()
}

#[cfg(test)]
mod managed_windows_version_tests {
    use super::format_managed_windows_version;

    #[test]
    fn distinguishes_windows_11_from_nt10_and_preserves_edition() {
        assert_eq!(
            format_managed_windows_version("Windows 10 Pro", "22631", "23H2", 4602),
            "Windows 11 Pro 23H2 (Build 22631.4602)"
        );
        assert_eq!(
            format_managed_windows_version("Windows 10 Enterprise", "19045", "22H2", 0),
            "Windows 10 Enterprise 22H2 (Build 19045)"
        );
    }

    #[test]
    fn does_not_rebrand_windows_server() {
        assert_eq!(
            format_managed_windows_version("Windows Server 2022 Datacenter", "20348", "", 0),
            "Windows Server 2022 Datacenter (Build 20348)"
        );
    }
}

#[cfg(test)]
mod managed_telemetry_tests {
    #[cfg(target_os = "windows")]
    #[test]
    fn dashboard_native_disk_cache_smoke() {
        let (total, free, refreshed) = dashboard_disk(true);
        assert!(refreshed, "local system drive query failed");
        assert!(matches!((total, free), (Some(t), Some(f)) if t > 0 && f <= t));
        assert_eq!(dashboard_disk(false), (total, free, false));
    }

    use super::*;

    #[test]
    fn telemetry_excludes_unusable_ipv4_addresses() {
        for ip in ["0.0.0.0", "127.0.0.1", "169.254.1.2", "224.0.0.1", "255.255.255.255"] {
            assert!(!valid_telemetry_ipv4(ip.parse().unwrap()));
        }
        for ip in ["10.0.0.12", "192.168.1.42", "172.16.1.2", "203.0.113.42"] {
            assert!(valid_telemetry_ipv4(ip.parse().unwrap()));
        }
    }

    #[test]
    fn telemetry_prefers_route_and_never_mixes_mac() {
        let adapters = vec![
            serde_json::json!({"index":1,"ipv4":["192.168.1.10"],"mac_address":"02:11:22:33:44:55"}),
            serde_json::json!({"index":2,"ipv4":["10.0.0.2","169.254.1.2"],"mac_address":null}),
            serde_json::json!({"index":3,"ipv4":["127.0.0.1"],"mac_address":"02:aa:bb:cc:dd:ee"}),
        ];
        assert_eq!(select_telemetry_network(Some(2), &adapters), (Some("10.0.0.2".into()), None));
        assert_eq!(select_telemetry_network(None, &adapters), (Some("192.168.1.10".into()), Some("02:11:22:33:44:55".into())));
        assert_eq!(select_telemetry_network(Some(3), &[]), (None, None));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn telemetry_refreshes_only_after_five_minutes() {
        use std::time::Duration;
        assert!(managed_telemetry_due(None));
        assert!(!managed_telemetry_due(Some(Duration::ZERO)));
        assert!(!managed_telemetry_due(Some(Duration::from_secs(60))));
        assert!(!managed_telemetry_due(Some(Duration::from_secs(299))));
        assert!(managed_telemetry_due(Some(Duration::from_secs(300))));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn cached_telemetry_preserves_native_fields_and_nulls() {
        let mut telemetry = ManagedTelemetry {
            snapshot: Some((std::time::Instant::now(), serde_json::json!({
                "client_name": "CatDesk", "managed_version": MANAGED_VERSION,
                "managed_build": MANAGED_BUILD, "local_ip": null, "service_running": null,
            }))),
        };
        let mut target = serde_json::json!({"version": "1.5.3", "id": "123456789", "client_name": "existing"});
        telemetry.append_to(&mut target);
        assert_eq!(target["version"], "1.5.3");
        assert_eq!(target["id"], "123456789");
        assert_eq!(target["client_name"], "existing");
        assert_eq!(target["managed_build"], serde_json::json!(MANAGED_BUILD));
        assert!(target["local_ip"].is_null());
        assert!(target["service_running"].is_null());
    }
}
