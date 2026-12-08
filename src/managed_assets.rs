//! Low-frequency, Windows-only asset inventory. No shell processes or live
//! performance sampling. A single bounded-in-flight collector is isolated
//! from the heartbeat and remote-session threads.
use serde_json::{json, Map, Value};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};
use hbb_common::{log, sysinfo::{Disks, System}};
use std::os::windows::ffi::OsStrExt;
use windows::{
    core::{BSTR, PCWSTR},
    Win32::{
        Storage::FileSystem::GetDriveTypeW,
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
                WBEM_FLAG_RETURN_IMMEDIATELY},
        },
    },
};

const STATIC_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const DYNAMIC_INTERVAL: Duration = Duration::from_secs(10 * 60);
const FORCE_INTERVAL: Duration = Duration::from_secs(60);
const MAX_ROWS: usize = 64;
const MAX_TEXT: usize = 256;
const MAX_SECTION_BYTES: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct AssetInventory {
    hardware: Option<Value>,
    dynamic: Option<Value>,
    last_static: Option<Instant>,
    last_dynamic: Option<Instant>,
    running: Option<Receiver<Collected>>,
    pending: bool,
    force: bool,
}

struct Collected {
    hardware: Option<Value>,
    dynamic: Value,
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

impl AssetInventory {
    pub(crate) fn request_refresh(&mut self) {
        self.force = true;
    }

    /// Never wait for a provider, never start another worker while one is alive.
    pub(crate) fn tick(&mut self) {
        if let Some(rx) = self.running.as_ref() {
            match rx.try_recv() {
                Ok(result) => {
                    self.running = None;
                    if let Some(hardware) = result.hardware {
                        self.pending |= replace_if_changed(&mut self.hardware, hardware);
                    }
                    self.pending |= replace_if_changed(&mut self.dynamic, result.dynamic);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.running = None;
                    log::warn!("CatDesk asset collector ended without a result");
                }
            }
        }
        let now = Instant::now();
        let force = std::mem::take(&mut self.force);
        let static_due = due(self.last_static, now, STATIC_INTERVAL)
            || (force && due(self.last_static, now, FORCE_INTERVAL));
        let dynamic_due = due(self.last_dynamic, now, DYNAMIC_INTERVAL)
            || (force && due(self.last_dynamic, now, FORCE_INTERVAL));
        if !static_due && !dynamic_due {
            return;
        }
        if static_due {
            self.last_static = Some(now);
        }
        self.last_dynamic = Some(now);
        let (tx, rx) = mpsc::sync_channel(1);
        match std::thread::Builder::new().name("catdesk-assets".to_owned()).spawn(move || {
            // Collect inexpensive changing fields before optional slow WMI.
            let dynamic = bounded_section(collect_dynamic());
            let hardware = static_due.then(|| bounded_section(collect_static()));
            let _ = tx.send(Collected { hardware, dynamic });
        }) {
            Ok(_) => self.running = Some(rx),
            Err(_) => log::warn!("CatDesk asset collector could not start"),
        }
    }

    pub(crate) fn needs_upload(&self) -> bool {
        self.pending
    }

    pub(crate) fn append_to(&self, target: &mut Value) {
        if self.hardware.is_none() && self.dynamic.is_none() {
            return;
        }
        target["asset_inventory"] = json!({
            "schema": 1,
            "hardware": self.hardware.as_ref(),
            "dynamic": self.dynamic.as_ref(),
        });
    }

    pub(crate) fn uploaded(&mut self) {
        self.pending = false;
    }
}

fn bounded_section(value: Value) -> Value {
    if serde_json::to_vec(&value).map_or(false, |v| v.len() <= MAX_SECTION_BYTES) {
        value
    } else {
        log::warn!("CatDesk asset section exceeded size limit");
        Value::Null
    }
}

fn text(value: &str) -> Option<String> {
    let value = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    if value.is_empty() || matches!(value.to_ascii_lowercase().as_str(),
        "unknown" | "none" | "n/a" | "not specified" | "not applicable" |
        "default string" | "to be filled by o.e.m." | "system serial number" |
        "system product name" | "system manufacturer" | "no asset tag") {
        return None;
    }
    Some(value.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect::<String>())
        .filter(|s| !s.is_empty())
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

fn connect_wmi() -> Option<(ComGuard, IWbemServices)> {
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
        Some((guard, service))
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
    if Instant::now() >= deadline { return None; }
    let service = service?;
    let columns = fields.iter().map(|f| f.0).collect::<Vec<_>>().join(",");
    let sql = format!("SELECT {columns} FROM {class}{filter}");
    unsafe {
        let enumerator = service.ExecQuery(&BSTR::from("WQL"), &BSTR::from(sql.as_str()),
            WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0),
            None::<&IWbemContext>).ok()?;
        let mut result = Vec::new();
        loop {
            if Instant::now() >= deadline { return None; }
            let mut rows: [Option<IWbemClassObject>; 1] = [None];
            let mut count = 0;
            let hr = enumerator.Next(2500, &mut rows, &mut count);
            if hr.is_err() { return None; }
            if count == 0 {
                if hr.0 == 1 { break; } // WBEM_S_FALSE: complete, not a timeout.
                return None;
            }
            if result.len() >= MAX_ROWS { return None; }
            let row = rows[0].take()?;
            let mut object = Map::new();
            for &(name, output, kind) in fields {
                object.insert(output.to_owned(), property(&row, name, kind));
            }
            result.push(Value::Object(object));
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
    if ["virtual machine", "vmware", "virtualbox", "qemu", "kvm"].iter().any(|s| model.contains(s)) {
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

fn collect_static() -> Value {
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

    // Explicit drop order: release the service before uninitializing COM.
    let connection = connect_wmi();
    let service = connection.as_ref().map(|(_, svc)| svc);
    let deadline = Instant::now() + Duration::from_secs(60);
    let q = |class: &str, fields: &[Field], filter: &str| query(service, class, fields, filter, deadline);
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
    let license = q("SoftwareLicensingProduct", &[("LicenseStatus", "status", Number)],
        " WHERE ApplicationID='55c92734-d682-4d71-983e-d6ec3f16059f' AND PartialProductKey IS NOT NULL");
    let activated = license.and_then(|rows| {
        let statuses = rows.iter().filter_map(|r| r["status"].as_u64()).collect::<Vec<_>>();
        if statuses.is_empty() { None } else { Some(statuses.contains(&1)) }
    });
    // Tuple fields drop in order, but the COM service must precede the guard.
    if let Some((guard, svc)) = connection {
        drop(svc);
        drop(guard);
    }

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
    json!({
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
    })
}

fn collect_dynamic() -> Value {
    let mut disks = Disks::new();
    disks.refresh_list();
    disks.refresh();
    let mut volumes = Vec::new();
    for disk in disks.list() {
        let path = disk.mount_point();
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // DRIVE_FIXED = 3. Exclude network and removable drives.
        if unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } != 3 { continue; }
        volumes.push(json!({
            "mount": path.to_string_lossy(), "total_bytes": disk.total_space(),
            "free_bytes": disk.available_space(),
        }));
        if volumes.len() > MAX_ROWS { break; }
    }
    volumes.sort_by_cached_key(|v| v.to_string());
    let volumes = (volumes.len() <= MAX_ROWS).then_some(volumes);
    let default_gateway = default_net::get_default_gateway().ok().map(|g| g.ip_addr.to_string());
    let mut adapters = Vec::new();
    for interface in default_net::get_interfaces() {
        let mut ipv4 = interface.ipv4.iter().map(|n| n.addr)
            .filter(|ip| !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast())
            .map(|ip| ip.to_string()).collect::<Vec<_>>();
        let mut ipv6 = interface.ipv6.iter().map(|n| n.addr)
            .filter(|ip| !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast())
            .map(|ip| ip.to_string()).collect::<Vec<_>>();
        ipv4.sort(); ipv4.dedup(); ipv6.sort(); ipv6.dedup();
        ipv4.truncate(MAX_ROWS); ipv6.truncate(MAX_ROWS);
        let mac = interface.mac_addr.map(|m| m.address()).filter(|s|
            s != "00:00:00:00:00:00" && !s.eq_ignore_ascii_case("ff:ff:ff:ff:ff:ff"));
        if ipv4.is_empty() && ipv6.is_empty() && mac.is_none() { continue; }
        adapters.push(json!({
            "index": interface.index, "name": interface.friendly_name.as_deref()
                .and_then(text).or_else(|| text(&interface.name)),
            "type": format!("{:?}", interface.if_type), "mac_address": mac,
            "ipv4": ipv4, "ipv6": ipv6,
        }));
        if adapters.len() > MAX_ROWS { break; }
    }
    adapters.sort_by_cached_key(|v| v.to_string());
    let adapters = (adapters.len() <= MAX_ROWS).then_some(adapters);
    json!({"volumes": volumes, "network_adapters": adapters, "default_gateway": default_gateway})
}

#[cfg(test)]
mod tests {
    use super::*;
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
        state.pending |= replace_if_changed(&mut state.hardware, json!({"model":"A"}));
        assert!(state.needs_upload());
        let mut target = json!({"version":"1.5.3", "id":"123"});
        state.append_to(&mut target);
        assert_eq!(target["id"], "123");
        assert_eq!(target["asset_inventory"]["hardware"]["model"], "A");
        assert!(target["asset_inventory"]["dynamic"].is_null());
        state.uploaded();
        assert!(!replace_if_changed(&mut state.hardware, json!({"model":"A"})));
        assert!(replace_if_changed(&mut state.hardware, json!({"model":"B"})));
    }
    #[test]
    fn refresh_throttled_and_sections_bounded() {
        let now = Instant::now();
        assert!(due(None, now, STATIC_INTERVAL));
        assert!(!due(Some(now), now, FORCE_INTERVAL));
        assert!(due(Some(now), now + FORCE_INTERVAL, FORCE_INTERVAL));
        assert!(bounded_section(json!({"data":"x".repeat(MAX_SECTION_BYTES)})).is_null());
    }
}
