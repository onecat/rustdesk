//! Low-frequency, Windows-only asset inventory. No shell processes or live
//! performance sampling. At most one worker per asset group, isolated from
//! heartbeat and remote-session threads; a stalled provider cannot spawn more.
use serde_json::{json, Map, Value};
use std::{
    cell::Cell,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use hbb_common::{log, sysinfo::System};
use windows::{
    core::{BSTR, PCWSTR},
    Win32::{
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
        NetworkManagement::IpHelper::{GetAdaptersAddresses, GetBestRoute,
            GET_ADAPTERS_ADDRESSES_FLAGS, IP_ADAPTER_ADDRESSES_LH,
            IP_ADAPTER_UNICAST_ADDRESS_LH, MIB_IPFORWARDROW},
        Networking::WinSock::SOCKET_ADDRESS,
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoTaskMemFree,
                CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
                EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
            },
            Variant::{VariantClear, VariantToBoolean, VariantToStringAlloc,
                VariantToUInt64, VARIANT, VT_EMPTY, VT_NULL},
            Wmi::{IWbemClassObject, IWbemContext, IWbemLocator, IWbemServices,
                WbemLocator, WBEM_GENERIC_FLAG_TYPE, WBEM_FLAG_FORWARD_ONLY,
                WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_S_FALSE, WBEM_S_TIMEDOUT},
        },
    },
};

const STATIC_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const DYNAMIC_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const FORCE_INTERVAL: Duration = Duration::from_secs(60);
const FAILED_STATIC_INTERVAL: Duration = Duration::from_secs(60 * 60);
const FAILED_DYNAMIC_INTERVAL: Duration = Duration::from_secs(10 * 60);
const MAX_ROWS: usize = 64;
const MAX_TEXT: usize = 256;
const MAX_SECTION_BYTES: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct AssetInventory {
    hardware: Collector,
    dynamic: Collector,
    pending: bool,
    force: bool,
}

type Snapshot = (Value, bool);

#[derive(Default)]
struct Collector {
    snapshot: Option<Value>,
    last_started: Option<Instant>,
    next_due: Option<Instant>,
    retry_at: Option<Instant>,
    running: Option<JoinHandle<(Snapshot, i64)>>,
    collected_at: Option<i64>,
    content_hash: Option<String>,
    last_attempt_at: Option<i64>,
    last_success_at: Option<i64>,
    complete: Option<bool>,
    attempt_status: Option<&'static str>,
}

fn due(last: Option<Instant>, now: Instant, interval: Duration) -> bool {
    last.map_or(true, |at| now.saturating_duration_since(at) >= interval)
}

fn replace_if_changed(target: &mut Option<Value>, next: Value) -> bool {
    if target.as_ref() == Some(&next) {
        return false;
    }
    *target = Some(next);
    true
}

impl Collector {
    fn can_start(&self, now: Instant, force: bool) -> bool {
        self.running.is_none()
            && self.retry_at.map_or(true, |at| now >= at)
            && (self.next_due.map_or(true, |at| now >= at)
                || (force && due(self.last_started, now, FORCE_INTERVAL)))
    }

    fn record_result(&mut self, now: Instant, result: Option<Snapshot>,
        interval: Duration, retry: Duration) -> bool {
        self.record_result_at(now, result, chrono::Utc::now().timestamp(), interval, retry)
    }

    fn record_result_at(&mut self, now: Instant, result: Option<Snapshot>,
        collected_at: i64, interval: Duration, retry: Duration) -> bool {
        self.last_attempt_at = Some(collected_at);
        let (changed, complete) = match result {
            Some((value, complete)) => {
                let (value, encoded) = bounded_section(value);
                let complete = complete && !value.is_null();
                self.collected_at = Some(collected_at);
                self.complete = Some(complete);
                self.attempt_status = Some(if complete { "complete" } else { "partial" });
                if complete { self.last_success_at = Some(collected_at); }
                // Explicit null means unknown, not deletion; retain prior
                // server-side values per API contract. No fabricated freshness.
                let changed = replace_if_changed(&mut self.snapshot, value);
                // Hash only changed content, never on every heartbeat.
                if changed || self.content_hash.is_none() {
                    use sha2::{Digest, Sha256};
                    // Reuse the bytes already produced for the size check.
                    self.content_hash = Some(format!("{:x}", Sha256::digest(&encoded)));
                }
                (changed, complete)
            }
            None => {
                self.attempt_status = Some("failed");
                (false, false)
            } // A worker failure is not a new observation.
        };
        self.next_due = Some(now + if complete { interval } else { retry });
        self.retry_at = if complete { None } else { Some(now + retry) };
        changed
    }

    fn tick(&mut self, now: Instant, force: bool, interval: Duration,
        retry: Duration, name: &str, collect: fn() -> Snapshot) -> bool {
        let mut changed = false;
        if self.running.as_ref().map_or(false, |worker| worker.is_finished()) {
            if let Some(worker) = self.running.take() {
                let result = match worker.join() {
                    Ok((value, timestamp)) => (Some(value), timestamp),
                    Err(_) => {
                        log::warn!("Asset collection worker failed");
                        (None, chrono::Utc::now().timestamp())
                    }
                };
                changed = self.record_result_at(now, result.0, result.1, interval, retry);
            }
        }
        if self.can_start(now, force) {
            self.last_started = Some(now);
            match std::thread::Builder::new().name(name.to_owned()).spawn(move || {
                let result = collect();
                (result, chrono::Utc::now().timestamp())
            }) {
                Ok(worker) => self.running = Some(worker),
                Err(_) => {
                    log::warn!("Failed to start asset collection worker");
                    self.record_result(now, None, interval, retry);
                }
            }
        }
        changed
    }

    fn status(&self) -> Value {
        json!({
            "collected_at": self.collected_at,
            "hash": self.content_hash,
            "last_attempt_at": self.last_attempt_at,
            "last_success_at": self.last_success_at,
            "complete": self.complete,
            "status": self.attempt_status.unwrap_or("not_collected"),
            "collecting": self.running.is_some(),
        })
    }
}

impl AssetInventory {
    pub(crate) fn request_refresh(&mut self) {
        self.force = true;
    }

    /// Poll only completed threads; never wait on a live provider. Independent
    /// bounded groups keep disk/network refresh working even if WMI stalls.
    pub(crate) fn tick(&mut self) {
        let now = Instant::now();
        let force = std::mem::take(&mut self.force);
        self.pending |= self.dynamic.tick(now, force, DYNAMIC_INTERVAL,
            FAILED_DYNAMIC_INTERVAL, "catdesk-assets-dynamic", collect_dynamic);
        self.pending |= self.hardware.tick(now, force, STATIC_INTERVAL,
            FAILED_STATIC_INTERVAL, "catdesk-assets-hardware", collect_static);
    }

    pub(crate) fn needs_upload(&self) -> bool {
        self.pending
    }

    pub(crate) fn append_to(&self, target: &mut Value) {
        if self.hardware.snapshot.is_none() && self.dynamic.snapshot.is_none() {
            return;
        }
        let Some(target) = target.as_object_mut() else { return; };
        target.insert("asset_inventory".to_owned(), json!({
            "schema": 1,
            "hardware": self.hardware.snapshot.as_ref(),
            "dynamic": self.dynamic.snapshot.as_ref(),
            "hardware_status": self.hardware.status(),
            "dynamic_status": self.dynamic.status(),
        }));
    }

    pub(crate) fn status(&self) -> Value {
        json!({"hardware": self.hardware.status(), "dynamic": self.dynamic.status()})
    }

    pub(crate) fn uploaded(&mut self) {
        self.pending = false;
    }
}

fn bounded_section(value: Value) -> (Value, Vec<u8>) {
    match serde_json::to_vec(&value) {
        Ok(encoded) if encoded.len() <= MAX_SECTION_BYTES => (value, encoded),
        _ => {
            log::warn!("Asset inventory section exceeds size limit");
            (Value::Null, b"null".to_vec())
        }
    }
}

fn text(value: &str) -> Option<String> {
    let value: String = value.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect();
    let value = value.trim();
    if value.is_empty() || matches!(value.to_ascii_lowercase().as_str(),
        "unknown" | "none" | "n/a" | "not specified" | "not applicable" |
        "default string" | "to be filled by o.e.m." | "system serial number" |
        "not available" | "not present" | "o.e.m." | "oem" | "to be filled by oem" |
        "system product name" | "system manufacturer" | "no asset tag") {
        return None;
    }
    Some(value.to_owned())
}

fn normalized_uuid(raw: &str) -> Option<String> {
    let value = raw.trim().trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase();
    if value.len() != 36 || !value.bytes().enumerate().all(|(i, c)| {
        if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() }
    }) || value == "00000000-0000-0000-0000-000000000000"
        || value == "ffffffff-ffff-ffff-ffff-ffffffffffff" {
        return None;
    }
    Some(value)
}

fn registry_string(key: Option<&winreg::RegKey>, name: &str) -> Option<String> {
    key.and_then(|key| key.get_value::<String, _>(name).ok())
        .and_then(|value| text(&value))
}

fn registry_key(path: &str) -> Option<winreg::RegKey> {
    use winreg::{enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY}, RegKey};
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY).ok()
}

#[derive(Clone, Copy)]
enum Kind { Text, Number, Bool }
use Kind::{Bool, Number, Text};
type Field = (&'static str, &'static str, Kind);

// The COM apartment and every COM interface stay on the collector thread.
struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) { unsafe { CoUninitialize() } }
}

// Fields drop in declaration order: COM interface before apartment guard.
struct WmiConnection {
    service: IWbemServices,
    _guard: ComGuard,
}

fn connect_wmi() -> Option<WmiConnection> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let guard = ComGuard;
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let empty = BSTR::default();
        // WBEM_FLAG_CONNECT_USE_MAX_WAIT: Windows bounds namespace connect to ~2 minutes.
        let service = locator.ConnectServer(&BSTR::from(r"ROOT\CIMV2"), &empty,
            &empty, &empty, 0x80, &empty, None::<&IWbemContext>).ok()?;
        // RPC_C_AUTHN_WINNT=10, RPC_C_AUTHZ_NONE=0. No process-wide COM security changes.
        CoSetProxyBlanket(&service, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE).ok()?;
        Some(WmiConnection { service, _guard: guard })
    }
}

fn property(row: &IWbemClassObject, name: &str, kind: Kind) -> Value {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut value = VARIANT::default();
    unsafe {
        if row.Get(PCWSTR(wide.as_ptr()), 0, &mut value, None, None).is_err() {
            let _ = VariantClear(&mut value);
            return Value::Null;
        }
        let vt = value.Anonymous.Anonymous.vt;
        let result = if vt == VT_EMPTY || vt == VT_NULL {
            Value::Null
        } else {
            match kind {
                Kind::Text => match VariantToStringAlloc(&value) {
                    Ok(ptr) => {
                        let result = if ptr.0.is_null() { None } else {
                            ptr.to_string().ok().and_then(|s| text(&s))
                        };
                        CoTaskMemFree(Some(ptr.0.cast()));
                        json!(result)
                    }
                    Err(_) => Value::Null,
                },
                Kind::Number => json!(VariantToUInt64(&value).ok()),
                Kind::Bool => json!(VariantToBoolean(&value).ok().map(|b| b.as_bool())),
            }
        };
        let _ = VariantClear(&mut value);
        result
    }
}

// All WQL and field names are constants, never taken from a server response.
fn query(service: Option<&IWbemServices>, class: &str, fields: &[Field],
    filter: &str, deadline: Instant) -> Option<Vec<Value>> {
    let service = service?;
    let deadline = deadline.min(Instant::now() + Duration::from_secs(8));
    if Instant::now() >= deadline { return None; }
    let columns = fields.iter().map(|f| f.0).collect::<Vec<_>>().join(",");
    let sql = format!("SELECT {columns} FROM {class}{filter}");
    unsafe {
        let enumerator = service.ExecQuery(&BSTR::from("WQL"), &BSTR::from(sql.as_str()),
            WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0),
            None::<&IWbemContext>).ok()?;
        CoSetProxyBlanket(&enumerator, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE).ok()?;
        let mut result = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() { return None; }
            let mut rows: [Option<IWbemClassObject>; 1] = [None];
            let mut count = 0;
            let timeout = remaining.as_millis().clamp(1, 2500) as i32;
            let hr = enumerator.Next(timeout, &mut rows, &mut count);
            if hr.is_err() || count > 1 { return None; }
            if count == 0 {
                if hr.0 == WBEM_S_FALSE.0 { break; }
                if hr.0 == WBEM_S_TIMEDOUT.0 {
                    // A temporarily slow provider is not an empty inventory.
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                return None;
            }
            if result.len() >= MAX_ROWS { return None; }
            let row = rows[0].take()?;
            let mut object = Map::new();
            for &(name, output, kind) in fields {
                object.insert(output.to_owned(), property(&row, name, kind));
            }
            result.push(Value::Object(object));
            if hr.0 == WBEM_S_FALSE.0 { break; }
        }
        // Stable order prevents provider enumeration order causing uploads.
        result.sort_by_cached_key(|row| row.to_string());
        Some(result)
    }
}

fn first(rows: Option<Vec<Value>>) -> Value {
    rows.and_then(|rows| rows.into_iter().next()).unwrap_or(Value::Null)
}

fn pick(primary: &Value, fallback: Option<String>) -> Value {
    if primary.is_null() { json!(fallback) } else { primary.clone() }
}

fn device_type(system: &Value, model: &Value) -> Value {
    let model = model.as_str().unwrap_or_default().to_ascii_lowercase();
    if ["virtual machine", "vmware", "virtualbox", "qemu", "kvm"].iter().any(|s| model.contains(*s)) {
        return json!("VM");
    }
    match system["pc_system_type"].as_u64() {
        Some(1) => json!("Desktop"),
        Some(2) => json!("Laptop"),
        Some(3) => json!("Workstation"),
        Some(4 | 5 | 7) => json!("Server"),
        Some(6) => json!("Appliance"),
        _ => Value::Null,
    }
}

fn activation_status(rows: Vec<Value>) -> Option<bool> {
    let statuses = rows.iter().map(|r| r["status"].as_u64()).collect::<Vec<_>>();
    if statuses.contains(&Some(1)) {
        Some(true)
    } else if !statuses.is_empty() && statuses.iter().all(|v| matches!(v, Some(0 | 2..=6))) {
        Some(false)
    } else {
        None
    }
}

fn collect_static() -> Snapshot {
    let mut sys = System::new();
    sys.refresh_cpu();
    sys.refresh_memory();
    let cpu_model = sys.cpus().first().and_then(|c| text(c.brand()));
    let cpu_logical = num_cpus::get();
    let cpu_physical = num_cpus::get_physical();
    let memory = sys.total_memory();
    let bios_reg = registry_key(r"HARDWARE\DESCRIPTION\System\BIOS");
    let os_reg = registry_key(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let edition = registry_string(os_reg.as_ref(), "EditionID");
    let display = registry_string(os_reg.as_ref(), "DisplayVersion")
        .or_else(|| registry_string(os_reg.as_ref(), "ReleaseId"));
    let install_date = os_reg.as_ref().and_then(|k| k.get_value::<u32, _>("InstallDate").ok())
        .filter(|v| *v > 0);

    let connection = connect_wmi();
    let service = connection.as_ref().map(|conn| &conn.service);
    let deadline = Instant::now() + Duration::from_secs(60);
    let complete = Cell::new(service.is_some());
    let q = |class: &str, fields: &[Field], filter: &str| {
        let result = query(service, class, fields, filter, deadline);
        if result.is_none() { complete.set(false); }
        result
    };
    let cs = first(q("Win32_ComputerSystem", &[
        ("Manufacturer", "manufacturer", Text), ("Model", "model", Text),
        ("PCSystemType", "pc_system_type", Number), ("Domain", "domain", Text),
        ("PartOfDomain", "domain_joined", Bool),
    ], ""));
    let product = first(q("Win32_ComputerSystemProduct", &[
        ("IdentifyingNumber", "serial_number", Text), ("UUID", "hardware_uuid", Text),
    ], ""));
    let enclosure = first(q("Win32_SystemEnclosure", &[
        ("SMBIOSAssetTag", "asset_tag", Text), ("SerialNumber", "serial_number", Text),
    ], ""));
    let bios = first(q("Win32_BIOS", &[
        ("Manufacturer", "manufacturer", Text), ("SMBIOSBIOSVersion", "version", Text),
        ("SerialNumber", "serial_number", Text),
    ], ""));
    let board = first(q("Win32_BaseBoard", &[
        ("Manufacturer", "manufacturer", Text), ("Product", "model", Text),
        ("SerialNumber", "serial_number", Text),
    ], ""));
    let modules = q("Win32_PhysicalMemory", &[
        ("Capacity", "capacity_bytes", Number), ("Speed", "speed", Number),
        ("ConfiguredClockSpeed", "configured_speed", Number), ("Manufacturer", "manufacturer", Text),
        ("PartNumber", "model", Text), ("DeviceLocator", "slot", Text),
    ], "");
    let disks = q("Win32_DiskDrive", &[
        ("Index", "index", Number), ("Model", "model", Text), ("SerialNumber", "serial_number", Text),
        ("Size", "capacity_bytes", Number), ("InterfaceType", "interface_type", Text),
        ("MediaType", "media_type", Text),
    ], "");
    let gpus = q("Win32_VideoController", &[
        ("Name", "model", Text), ("DriverVersion", "driver_version", Text),
    ], "");
    let os = first(q("Win32_OperatingSystem", &[
        ("Caption", "name", Text), ("OSArchitecture", "architecture", Text),
        ("OSLanguage", "language", Number),
    ], ""));
    // Query status only; never retrieve a product key or modify licensing.
    // Exclude add-on SKUs so a licensed add-on is not mistaken for an
    // activated base Windows installation.
    let license = q("SoftwareLicensingProduct", &[("LicenseStatus", "status", Number)],
        " WHERE ApplicationID='55c92734-d682-4d71-983e-d6ec3f16059f' AND PartialProductKey IS NOT NULL AND LicenseIsAddon=FALSE");
    let activated = license.and_then(activation_status);
    drop(connection);

    let model = pick(&cs["model"], registry_string(bios_reg.as_ref(), "SystemProductName"));
    let serial = product["serial_number"].as_str().or_else(|| bios["serial_number"].as_str())
        .or_else(|| enclosure["serial_number"].as_str());
    let board_value = json!({
        "manufacturer": pick(&board["manufacturer"], registry_string(bios_reg.as_ref(), "BaseBoardManufacturer")),
        "model": pick(&board["model"], registry_string(bios_reg.as_ref(), "BaseBoardProduct")),
        "serial_number": board["serial_number"],
    });
    let mut os_name = registry_string(os_reg.as_ref(), "ProductName");
    if let Some(name) = os_name.as_mut() {
        let build = registry_string(os_reg.as_ref(), "CurrentBuildNumber")
            .and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        if build >= 22000 && name.starts_with("Windows 10") {
            *name = name.replacen("Windows 10", "Windows 11", 1);
        }
    }
    let snapshot = json!({
        "manufacturer": pick(&cs["manufacturer"], registry_string(bios_reg.as_ref(), "SystemManufacturer")),
        "model": model, "serial_number": serial,
        "hardware_uuid": product["hardware_uuid"].as_str().and_then(normalized_uuid),
        "device_type": device_type(&cs, &model),
        "chassis_asset_tag": enclosure["asset_tag"],
        "cpu_model": cpu_model, "cpu_physical_cores": (cpu_physical > 0).then_some(cpu_physical),
        "cpu_logical_cores": (cpu_logical > 0).then_some(cpu_logical),
        "memory_total_bytes": (memory > 0).then_some(memory), "memory_modules": modules,
        "physical_disks": disks, "gpus": gpus, "motherboard": board_value,
        "bios_version": pick(&bios["version"], registry_string(bios_reg.as_ref(), "BIOSVersion")),
        "os_name": pick(&os["name"], os_name), "os_edition": edition,
        "os_display_version": display, "os_install_date": install_date,
        "os_arch": os["architecture"], "os_language": os["language"],
        "os_activated": activated, "domain": cs["domain"], "domain_joined": cs["domain_joined"],
    });
    (snapshot, complete.get())
}

// Enumerate drive letters first, then query capacity only for fixed local
// drives. No opening physical disks, no WMI disk scan for changing free space.
fn collect_volumes() -> (Value, bool) {
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 { return (Value::Null, false); }
    let mut volumes = Vec::new();
    let mut complete = true;
    for i in 0..26 {
        if mask & (1u32 << i) == 0 { continue; }
        let letter = b'A' + i as u8;
        let path = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // DRIVE_FIXED = 3. Never request capacity of remote/removable media.
        if unsafe { GetDriveTypeW(PCWSTR(path.as_ptr())) } != 3 { continue; }
        let mut total = 0u64;
        let mut free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(PCWSTR(path.as_ptr()), Some(&mut free),
                Some(&mut total), None)
        }.is_ok() && total > 0 && free <= total;
        complete &= ok;
        volumes.push(json!({
            "mount": format!("{}:\\", char::from(letter)),
            "total_bytes": ok.then_some(total),
            "free_bytes": ok.then_some(free),
        }));
    }
    (json!(volumes), complete)
}

// The IP Helper API returns linked records and strings in the caller's
// buffer. Validate offsets and alignment before dereferencing any pointer.
const MAX_ADAPTER_BUFFER: usize = 1024 * 1024;

fn within_buffer<T>(base: *const u8, len: usize, ptr: *const T) -> bool {
    if ptr.is_null() || (ptr as usize) % std::mem::align_of::<T>() != 0 { return false; }
    (ptr as usize).checked_sub(base as usize)
        .and_then(|offset| offset.checked_add(std::mem::size_of::<T>()))
        .map_or(false, |end| end <= len)
}

fn bytes_within(base: *const u8, len: usize, ptr: *const u8, count: usize) -> bool {
    !ptr.is_null() && (ptr as usize).checked_sub(base as usize)
        .and_then(|offset| offset.checked_add(count)).map_or(false, |end| end <= len)
}

fn ip_from_sockaddr(bytes: &[u8]) -> Option<IpAddr> {
    let family = u16::from_ne_bytes([*bytes.first()?, *bytes.get(1)?]);
    let ip = match family {
        2 if bytes.len() >= 16 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(&bytes[4..8]).ok()?)),
        23 if bytes.len() >= 28 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&bytes[8..24]).ok()?)),
        _ => return None,
    };
    (!ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast()
        && ip != IpAddr::V4(Ipv4Addr::BROADCAST)).then_some(ip)
}

fn adapter_type(value: u32) -> String {
    match value {
        6 => "Ethernet".to_owned(),
        9 => "TokenRing".to_owned(),
        23 => "Ppp".to_owned(),
        24 => "Loopback".to_owned(),
        71 => "Wireless80211".to_owned(),
        131 => "Tunnel".to_owned(),
        243 => "Wwanpp".to_owned(),
        244 => "Wwanpp2".to_owned(),
        n => format!("Other({n})"),
    }
}

// Query only the local routing table; no UDP/ARP probe is required.
fn default_ipv4_route() -> Option<MIB_IPFORWARDROW> {
    let mut route = MIB_IPFORWARDROW::default();
    if unsafe { GetBestRoute(0, None, &mut route) } != 0
        || route.dwForwardMask != 0 || route.dwForwardDest != 0 {
        return None;
    }
    Some(route)
}

fn default_ipv4_gateway() -> Option<String> {
    let route = default_ipv4_route()?;
    let ip = Ipv4Addr::from(route.dwForwardNextHop.to_ne_bytes());
    (!ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast()
        && ip != Ipv4Addr::BROADCAST).then(|| ip.to_string())
}

// Read only from the successful IP Helper call's live, bounded buffer.
fn adapter_model(base: *const u8, len: usize, ptr: *const u16) -> Option<String> {
    let mut value = Vec::new();
    for i in 0..=MAX_TEXT {
        let p = ptr.wrapping_add(i);
        if !within_buffer(base, len, p) { return None; }
        let ch = unsafe { *p };
        if ch == 0 {
            return text(&String::from_utf16_lossy(&value));
        }
        if i == MAX_TEXT { return None; }
        value.push(ch);
    }
    None
}

// AdapterName is normally the braced interface GUID. Only accept that exact
// format; never use an arbitrary adapter name as a registry path.
fn adapter_guid(base: *const u8, len: usize, ptr: *const u8) -> Option<String> {
    const GUID_LEN: usize = 38;
    if !bytes_within(base, len, ptr, GUID_LEN + 1) { return None; }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, GUID_LEN + 1) };
    if bytes[0] != b'{' || bytes[GUID_LEN - 1] != b'}' || bytes[GUID_LEN] != 0 {
        return None;
    }
    let value = std::str::from_utf8(&bytes[1..GUID_LEN - 1]).ok()?;
    normalized_uuid(value).map(|guid| format!("{{{guid}}}"))
}

fn bounded_device_string(buffer: &[u16], size_bytes: u32) -> Option<String> {
    let size = size_bytes as usize;
    if size < 2 || size % 2 != 0 || size / 2 > buffer.len() { return None; }
    let units = &buffer[..size / 2];
    if units.last() != Some(&0) || units[..units.len() - 1].contains(&0) {
        return None;
    }
    String::from_utf16(&units[..units.len() - 1]).ok()
}

// Resolve the exact interface's PnP instance via its connection registry key,
// then use the documented device manufacturer property. Do not infer a
// manufacturer from the MAC prefix, description, or driver provider.
fn adapter_manufacturer(guid: &str) -> Option<String> {
    use winapi::um::cfgmgr32::{
        CM_Get_DevNode_Registry_PropertyW, CM_Locate_DevNodeW,
        CM_DRP_MFG, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
    };
    use windows::Win32::System::Registry::{HKEY, REG_SZ, REG_VALUE_TYPE, RegQueryValueExW};
    let key = registry_key(&format!(
        r"SYSTEM\CurrentControlSet\Control\Network\{{4d36e972-e325-11ce-bfc1-08002be10318}}\{guid}\Connection"
    ))?;
    // Fixed stack buffers; a missing/non-string/oversize value is unknown,
    // not a reason to fail the IP/MAC inventory.
    let name: Vec<u16> = "PnpInstanceID".encode_utf16().chain(Some(0)).collect();
    let mut instance = [0u16; 512];
    let mut size = std::mem::size_of_val(&instance) as u32;
    let mut kind = REG_VALUE_TYPE::default();
    let status = unsafe {
        RegQueryValueExW(HKEY(key.raw_handle() as _), PCWSTR(name.as_ptr()), None,
            Some(&mut kind), Some(instance.as_mut_ptr().cast()), Some(&mut size))
    };
    if status.0 != 0 || kind != REG_SZ {
        return None;
    }
    let instance_id = bounded_device_string(&instance, size)?;
    if instance_id.is_empty() || instance_id.chars().any(char::is_control) {
        return None;
    }
    let mut device_id: Vec<u16> = instance_id.encode_utf16().chain(Some(0)).collect();
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, device_id.as_mut_ptr(), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
        return None;
    }
    let mut manufacturer = [0u16; MAX_TEXT + 1];
    let mut size = std::mem::size_of_val(&manufacturer) as u32;
    let mut kind = 0;
    let status = unsafe {
        CM_Get_DevNode_Registry_PropertyW(node, CM_DRP_MFG, &mut kind,
            manufacturer.as_mut_ptr().cast(), &mut size, 0)
    };
    if status != CR_SUCCESS || kind != REG_SZ.0 { return None; }
    let value = bounded_device_string(&manufacturer, size)?;
    // Do not expose unresolved indirect resource strings as manufacturer names.
    if value.trim_start().starts_with('@') { return None; }
    text(&value)
}

fn collect_adapters(active_only: bool) -> Option<Vec<Value>> {
    // Windows recommends an initial 15 KiB buffer; cap growth and retries.
    let mut size = 15 * 1024u32;
    let mut buffer = Vec::<u64>::new();
    let mut success = false;
    for _ in 0..3 {
        if size == 0 || size as usize > MAX_ADAPTER_BUFFER { return None; }
        buffer.resize((size as usize + 7) / 8, 0);
        let mut capacity = (buffer.len() * 8) as u32;
        let code = unsafe {
            // AF_UNSPEC; skip anycast/multicast/DNS. No external connection.
            GetAdaptersAddresses(0, GET_ADAPTERS_ADDRESSES_FLAGS(0x2 | 0x4 | 0x8),
                None, Some(buffer.as_mut_ptr().cast()), &mut capacity)
        };
        if code == 0 { success = true; break; }
        if code == 232 { return Some(Vec::new()); } // ERROR_NO_DATA
        if code != 111 { return None; } // ERROR_BUFFER_OVERFLOW
        size = capacity;
    }
    if !success { return None; }

    let base = buffer.as_ptr().cast::<u8>();
    let len = buffer.len() * 8;
    let mut ptr = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    let mut adapters = Vec::new();
    let mut seen = 0usize;
    while !ptr.is_null() {
        seen += 1;
        if seen > MAX_ROWS || !within_buffer(base, len, ptr) { return None; }
        // All pointers originate from a successful local API call and must
        // remain within its live, aligned buffer.
        let row = unsafe { &*ptr };
        let header = unsafe { row.Anonymous1.Anonymous };
        if (header.Length as usize) < std::mem::size_of::<IP_ADAPTER_ADDRESSES_LH>() {
            return None;
        }
        ptr = row.Next;
        if row.IfType == 24 || (active_only && row.OperStatus.0 != 1) { continue; }

        let index = header.IfIndex;
        let index = if index == 0 { row.Ipv6IfIndex } else { index };
        let mut name = Vec::new();
        for i in 0..MAX_TEXT {
            let p = row.FriendlyName.0.wrapping_add(i);
            if !within_buffer(base, len, p) { break; }
            let ch = unsafe { *p };
            if ch == 0 { break; }
            name.push(ch);
        }
        let name = text(&String::from_utf16_lossy(&name));
        let mac = if row.PhysicalAddressLength == 6 {
            let bytes = &row.PhysicalAddress[..6];
            if bytes.iter().all(|b| *b == 0) || bytes.iter().all(|b| *b == 255) {
                None
            } else {
                Some(bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"))
            }
        } else { None };

        let mut ipv4 = Vec::new();
        let mut ipv6 = Vec::new();
        let mut unicast = row.FirstUnicastAddress as *const IP_ADAPTER_UNICAST_ADDRESS_LH;
        let mut address_count = 0;
        while !unicast.is_null() {
            address_count += 1;
            // Abort malformed/cyclic/excessive lists rather than silently
            // labeling a truncated list as a complete observation.
            if address_count > 2 * MAX_ROWS || !within_buffer(base, len, unicast) {
                return None;
            }
            let item = unsafe { &*unicast };
            unicast = item.Next;
            let address: &SOCKET_ADDRESS = &item.Address;
            let count = usize::try_from(address.iSockaddrLength).ok()?;
            let bytes = address.lpSockaddr.cast::<u8>();
            if !bytes_within(base, len, bytes, count) || count > 128 {
                return None;
            }
            let bytes = unsafe { std::slice::from_raw_parts(bytes, count) };
            match ip_from_sockaddr(bytes) {
                Some(IpAddr::V4(ip)) => ipv4.push(ip.to_string()),
                Some(IpAddr::V6(ip)) => ipv6.push(ip.to_string()),
                None => {}
            }
        }
        ipv4.sort(); ipv4.dedup(); ipv6.sort(); ipv6.dedup();
        if ipv4.len() > MAX_ROWS || ipv6.len() > MAX_ROWS { return None; }
        if ipv4.is_empty() && ipv6.is_empty() && mac.is_none() { continue; }
        let mut adapter = json!({
            "index": index, "name": name, "type": adapter_type(row.IfType),
            "mac_address": mac, "ipv4": ipv4, "ipv6": ipv6,
        });
        // Only enrich the daily asset inventory (or an existing forced refresh).
        // The five-minute telemetry path must retain its exact fields and cost.
        if !active_only {
            adapter["model"] = json!(adapter_model(base, len, row.Description.0));
            adapter["manufacturer"] = json!(adapter_guid(base, len, row.AdapterName.0)
                .and_then(|guid| adapter_manufacturer(&guid)));
        }
        adapters.push(adapter);
    }
    adapters.sort_by_cached_key(|v| v.to_string());
    Some(adapters)
}

// Reuse the same local-only adapter table for R10's single IP/MAC pair.
pub(crate) fn telemetry_adapters() -> (Option<u32>, Vec<Value>) {
    let index = default_ipv4_route().map(|route| route.dwForwardIfIndex);
    (index, collect_adapters(true).unwrap_or_default())
}

fn collect_dynamic() -> Snapshot {
    let (volumes, complete) = collect_volumes();
    let adapters = collect_adapters(false);
    let complete = complete && adapters.is_some();
    (json!({
        "volumes": volumes,
        "network_adapters": adapters,
        "default_gateway": default_ipv4_gateway(),
    }), complete)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adapter_identity_and_model_are_bounded() {
        let guid = b"{12345678-1234-1234-1234-123456789ABC}\0";
        let base = guid.as_ptr();
        assert_eq!(adapter_guid(base, guid.len(), base).as_deref(),
            Some("{12345678-1234-1234-1234-123456789abc}"));
        assert_eq!(adapter_guid(base, guid.len() - 1, base), None);
        assert_eq!(adapter_guid(base, guid.len(), base.wrapping_add(1)), None);
        assert_eq!(adapter_guid(base, guid.len(), std::ptr::null()), None);
        let invalid = b"{12345678-1234-1234-1234-12345678/abc}\0";
        assert_eq!(adapter_guid(invalid.as_ptr(), invalid.len(), invalid.as_ptr()), None);
        let name: Vec<u16> = "Intel(R) Ethernet".encode_utf16().chain(Some(0)).collect();
        let base = name.as_ptr().cast::<u8>();
        let len = name.len() * 2;
        assert_eq!(adapter_model(base, len, name.as_ptr()).as_deref(), Some("Intel(R) Ethernet"));
        assert_eq!(adapter_model(base, len - 2, name.as_ptr()), None);
        assert_eq!(adapter_model(base, len, std::ptr::null()), None);
        assert_eq!(adapter_model(base, len, base.wrapping_add(1).cast()), None);
        assert_eq!(bounded_device_string(&[65, 0], 4).as_deref(), Some("A"));
        assert_eq!(bounded_device_string(&[65, 0], 3), None);
        assert_eq!(bounded_device_string(&[65, 0], 6), None);
        assert_eq!(bounded_device_string(&[65, 0, 66, 0], 8), None);
        assert_eq!(bounded_device_string(&[65, 66], 4), None);
    }

    #[test]
    fn placeholder_and_uuid_normalization() {
        assert_eq!(text(" To Be Filled By O.E.M. "), None);
        assert_eq!(text("  ABC-42  "), Some("ABC-42".into()));
        assert_eq!(normalized_uuid("FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF"), None);
        assert_eq!(normalized_uuid("not-a-uuid"), None);
        assert_eq!(normalized_uuid("12345678-ABCD-1234-ABCD-1234567890AB").as_deref(),
            Some("12345678-abcd-1234-abcd-1234567890ab"));
    }
    #[test]
    fn snapshot_only_marks_changes_and_ack_clears_pending() {
        let mut state = AssetInventory::default();
        assert!(!state.needs_upload());
        state.pending |= replace_if_changed(&mut state.hardware.snapshot, json!({"model":"A"}));
        assert!(state.needs_upload());
        let mut target = json!({"version":"1.5.3", "id":"123"});
        state.append_to(&mut target);
        assert_eq!(target["id"], "123");
        assert_eq!(target["asset_inventory"]["hardware"]["model"], "A");
        assert!(target["asset_inventory"]["dynamic"].is_null());
        state.uploaded();
        assert!(!replace_if_changed(&mut state.hardware.snapshot, json!({"model":"A"})));
        assert!(replace_if_changed(&mut state.hardware.snapshot, json!({"model":"B"})));
    }
    #[test]
    fn refresh_throttled_and_sections_bounded() {
        let now = Instant::now();
        assert!(due(None, now, STATIC_INTERVAL));
        assert!(!due(Some(now), now, FORCE_INTERVAL));
        assert!(due(Some(now), now + FORCE_INTERVAL, FORCE_INTERVAL));
        let (value, bytes) = bounded_section(json!({"data":"x".repeat(MAX_SECTION_BYTES)}));
        assert!(value.is_null());
        assert_eq!(bytes, b"null");
        let (value, bytes) = bounded_section(json!({"model":"A"}));
        assert_eq!(bytes, serde_json::to_vec(&value).unwrap());
    }

    #[test]
    fn daily_dynamic_refresh_preserves_force_and_failure_intervals() {
        let now = Instant::now();
        let mut state = Collector::default();
        assert_eq!(STATIC_INTERVAL, Duration::from_secs(86400));
        assert_eq!(DYNAMIC_INTERVAL, Duration::from_secs(86400));
        assert_eq!(FORCE_INTERVAL, Duration::from_secs(60));
        assert_eq!(FAILED_STATIC_INTERVAL, Duration::from_secs(3600));
        assert_eq!(FAILED_DYNAMIC_INTERVAL, Duration::from_secs(600));
        assert!(state.can_start(now, false));
        state.last_started = Some(now);
        assert!(state.record_result_at(now, Some((json!({"network_adapters":[]}), true)),
            100, DYNAMIC_INTERVAL, FAILED_DYNAMIC_INTERVAL));
        assert!(!state.can_start(now + Duration::from_secs(600), false));
        assert!(!state.can_start(now + Duration::from_secs(86399), false));
        assert!(state.can_start(now + DYNAMIC_INTERVAL, false));
        assert!(!state.can_start(now + Duration::from_secs(59), true));
        assert!(state.can_start(now + FORCE_INTERVAL, true));

        let failed_at = now + FORCE_INTERVAL;
        state.last_started = Some(failed_at);
        assert!(!state.record_result_at(failed_at, None, 200, DYNAMIC_INTERVAL, FAILED_DYNAMIC_INTERVAL));
        assert!(!state.can_start(failed_at + FORCE_INTERVAL, true));
        assert!(!state.can_start(failed_at + Duration::from_secs(599), false));
        assert!(state.can_start(failed_at + FAILED_DYNAMIC_INTERVAL, false));
        assert_eq!(state.snapshot, Some(json!({"network_adapters":[]})));
    }

    #[test]
    fn failed_worker_keeps_snapshot_and_backs_off_even_if_forced() {
        let now = Instant::now();
        let mut state = Collector::default();
        state.snapshot = Some(json!({"model":"A"}));
        assert!(!state.record_result(now, None, STATIC_INTERVAL, FAILED_STATIC_INTERVAL));
        assert_eq!(state.snapshot, Some(json!({"model":"A"})));
        assert!(!state.can_start(now + FORCE_INTERVAL, true));
        assert!(state.can_start(now + FAILED_STATIC_INTERVAL, false));
    }

    #[test]
    fn partial_observation_retries_without_claiming_fresh_values() {
        let now = Instant::now();
        let mut state = Collector::default();
        assert!(state.record_result(now, Some((json!({"serial_number":null}), false)),
            STATIC_INTERVAL, FAILED_STATIC_INTERVAL));
        assert_eq!(state.snapshot, Some(json!({"serial_number":null})));
        assert!(!state.can_start(now + FORCE_INTERVAL, true));
        assert!(state.can_start(now + FAILED_STATIC_INTERVAL, false));
    }

    #[test]
    fn activation_rejects_unknown_and_unlicensed_statuses() {
        assert_eq!(activation_status(vec![]), None);
        assert_eq!(activation_status(vec![json!({"status": null}), json!({"status": 0})]), None);
        assert_eq!(activation_status(vec![json!({"status": 6})]), Some(false));
        assert_eq!(activation_status(vec![json!({"status": 1})]), Some(true));
    }

    #[test]
    fn bounded_socket_address_decoding() {
        assert_eq!(ip_from_sockaddr(&[]), None);
        assert_eq!(ip_from_sockaddr(&[2, 0, 0, 0, 10]), None);
        let mut v4 = [0u8; 16];
        v4[0..2].copy_from_slice(&2u16.to_ne_bytes());
        v4[4..8].copy_from_slice(&[10, 1, 2, 3]);
        assert_eq!(ip_from_sockaddr(&v4), Some("10.1.2.3".parse().unwrap()));
        v4[4..8].copy_from_slice(&[127, 0, 0, 1]);
        assert_eq!(ip_from_sockaddr(&v4), None);
    }

    #[test]
    fn native_local_inventory_smoke() {
        let (volumes, _) = collect_volumes();
        assert!(volumes.is_array(), "local volume enumeration unavailable");
        let adapters = collect_adapters(false).expect("local adapter enumeration failed");
        for adapter in &adapters {
            for field in ["model", "manufacturer"] {
                let value = adapter.get(field).expect("missing adapter metadata field");
                assert!(value.is_null() || value.is_string());
            }
        }
        for adapter in collect_adapters(true).expect("local active adapter enumeration failed") {
            assert!(adapter.get("model").is_none() && adapter.get("manufacturer").is_none());
        }
        let conn = connect_wmi().expect("local WMI connection unavailable");
        let rows = query(Some(&conn.service), "Win32_OperatingSystem",
            &[("Caption", "name", Text)], "", Instant::now() + Duration::from_secs(20))
            .expect("local read-only WMI query failed");
        // Do not print actual device information in CI logs.
        assert!(rows.iter().any(|r| r["name"].as_str().is_some()),
            "local WMI returned no operating system caption");
    }

    #[test]
    fn freshness_changes_do_not_trigger_full_upload() {
        let now = Instant::now();
        let mut state = Collector::default();
        assert!(state.record_result_at(now, Some((json!({"model":"A"}), true)), 100, STATIC_INTERVAL, FAILED_STATIC_INTERVAL));
        assert!(!state.record_result_at(now, Some((json!({"model":"A"}), true)), 200, STATIC_INTERVAL, FAILED_STATIC_INTERVAL));
        assert_eq!(state.status()["collected_at"], 200);
        assert!(!state.record_result_at(now, None, 300, STATIC_INTERVAL, FAILED_STATIC_INTERVAL));
        assert_eq!(state.status()["last_success_at"], 200);
        let hash = state.status()["hash"].clone();
        assert_eq!(hash.as_str().unwrap().len(), 64);
        assert_eq!(state.status()["collected_at"], 200);
        assert_eq!(state.status()["status"], "failed");
        assert!(state.record_result_at(now, Some((json!({"model":"B"}), true)), 400, STATIC_INTERVAL, FAILED_STATIC_INTERVAL));
        assert_ne!(state.status()["hash"], hash);
    }

    #[test]
    fn append_does_not_panic_or_overwrite_non_object() {
        let mut state = AssetInventory::default();
        state.hardware.snapshot = Some(json!({"model":"A"}));
        let mut target = json!("unexpected");
        state.append_to(&mut target);
        assert_eq!(target, json!("unexpected"));
    }
}
