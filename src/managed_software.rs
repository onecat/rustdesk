//! Bounded, read-only uninstall registry inventory. No shell, filesystem
//! traversal, MSI repair, offline hive loading or user impersonation.
use hbb_common::{log, tokio};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, io, thread::JoinHandle, time::{Duration, Instant}};
use winreg::{enums::{HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY}, RegKey};
use windows::{core::PCWSTR, Win32::System::Registry::{HKEY, REG_VALUE_TYPE, REG_SZ,
    REG_EXPAND_SZ, REG_DWORD, RegQueryValueExW}};
use crate::hbbs_http::managed_api::{self, Response};

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const START_DELAY: Duration = Duration::from_secs(60);
const INTERVAL: Duration = Duration::from_secs(86400);
const FAILED_INTERVAL: Duration = Duration::from_secs(3600);
const UPLOAD_RETRY: Duration = Duration::from_secs(120);
const SCAN_BUDGET: Duration = Duration::from_secs(30);
const MAX_ITEMS: usize = 2048;
const MAX_KEYS: usize = 8192;
const MAX_HIVES: usize = 64;
const MAX_VALUE_BYTES: usize = 4096;
const MAX_PAYLOAD: usize = 1024 * 1024;
const MAX_LIST_BYTES: usize = MAX_PAYLOAD - 8192;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Item {
    name: String,
    version: Option<String>,
    publisher: Option<String>,
    install_date: Option<String>,
    install_location: Option<String>,
    estimated_size_kib: Option<u32>,
    registry_view: &'static str,
    scope: &'static str,
    product_code: Option<String>,
}

fn unix_now() -> i64 { chrono::Utc::now().timestamp() }
fn next_scan_delay(observed: bool) -> Duration {
    if observed { INTERVAL } else { FAILED_INTERVAL }
}
fn digest(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn install_date(value: &str) -> Option<String> {
    if value.len() != 8 || !value.bytes().all(|v| v.is_ascii_digit()) { return None; }
    chrono::NaiveDate::parse_from_str(value, "%Y%m%d").ok()
        .map(|date| date.format("%Y-%m-%d").to_string())
}

fn product_code(key: &str, msi: Option<u32>) -> Option<String> {
    if msi != Some(1) || !key.starts_with('{') || !key.ends_with('}') { return None; }
    let id = uuid::Uuid::parse_str(key).ok()?;
    if id.is_nil() { return None; }
    Some(id.hyphenated().to_string())
}

// One reusable scratch buffer per scan view; no per-value byte or UTF-16
// heap buffer. All registry value names are fixed short ASCII literals.
struct RegistryReader {
    buffer: [u8; MAX_VALUE_BYTES],
}

impl RegistryReader {
    fn raw(&mut self, key: &RegKey, name: &str) -> io::Result<Option<(REG_VALUE_TYPE, &[u8])>> {
        let mut wide_name = [0u16; 32];
        if !name.is_ascii() || name.len() >= wide_name.len() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "registry value name"));
        }
        for (dst, src) in wide_name.iter_mut().zip(name.bytes()) {
            *dst = u16::from(src);
        }
        let mut len = self.buffer.len() as u32;
        let mut kind = REG_VALUE_TYPE::default();
        let rc = unsafe {
            RegQueryValueExW(HKEY(key.raw_handle() as _), PCWSTR(wide_name.as_ptr()), None,
                Some(&mut kind), Some(self.buffer.as_mut_ptr()), Some(&mut len))
        };
        match rc.0 {
            0 if len as usize <= self.buffer.len() => Ok(Some((kind, &self.buffer[..len as usize]))),
            0 => Err(io::Error::new(io::ErrorKind::InvalidData, "registry value length")),
            2 => Ok(None),
            n => Err(io::Error::from_raw_os_error(n as i32)),
        }
    }

    fn string(&mut self, key: &RegKey, name: &str, max_chars: usize, complete: &mut bool) -> Option<String> {
        match self.raw(key, name) {
            Ok(Some((kind, bytes))) if kind == REG_SZ || kind == REG_EXPAND_SZ =>
                decode_string(bytes, max_chars, complete),
            Ok(None) => None,
            _ => { *complete = false; None }
        }
    }

    fn number(&mut self, key: &RegKey, name: &str, complete: &mut bool) -> Option<u32> {
        match self.raw(key, name) {
            Ok(Some((kind, bytes))) if kind == REG_DWORD && bytes.len() == 4 =>
                Some(u32::from_le_bytes(bytes.try_into().ok()?)),
            Ok(None) => None,
            _ => { *complete = false; None }
        }
    }
}

// Decode directly from the bounded byte buffer. Continue validating after
// the output limit, including malformed surrogate pairs and embedded NUL.
fn decode_string(bytes: &[u8], max_chars: usize, complete: &mut bool) -> Option<String> {
    if bytes.len() % 2 != 0 { *complete = false; return None; }
    let units = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let mut terminated = false;
    let mut result = String::new();
    let mut decoded = 0usize;
    let mut kept = 0usize;
    for ch in char::decode_utf16(units) {
        let Ok(ch) = ch else { *complete = false; return None; };
        if ch == '\0' { terminated = true; continue; }
        if terminated { *complete = false; return None; }
        decoded += 1;
        if !ch.is_control() && kept < max_chars {
            result.push(ch);
            kept += 1;
        }
    }
    if decoded > max_chars { *complete = false; }
    let trimmed = result.trim();
    if trimmed.is_empty() { return None; }
    if trimmed.len() != result.len() {
        // In-place trimming avoids a second String allocation.
        let start = trimmed.as_ptr() as usize - result.as_ptr() as usize;
        let end = start + trimmed.len();
        result.truncate(end);
        drop(result.drain(..start));
    }
    Some(result)
}

// Count the encoded bytes without allocating a temporary Vec for each row.
#[derive(Default)]
struct JsonSize(usize);
impl io::Write for JsonSize {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

#[derive(Default)]
struct Scan {
    rows: BTreeSet<Item>,
    visited: usize,
    bytes: usize,
    limited: bool,
}
impl Scan {
    fn insert(&mut self, item: Item) {
        if self.rows.contains(&item) { return; }
        let mut count = JsonSize::default();
        let size = serde_json::to_writer(&mut count, &item)
            .map(|_| count.0.saturating_add(1)).unwrap_or(MAX_PAYLOAD);
        if self.rows.len() >= MAX_ITEMS || self.bytes.saturating_add(size) > MAX_LIST_BYTES {
            self.limited = true;
            return;
        }
        self.bytes += size;
        self.rows.insert(item);
    }
}

fn scan_view(root: &RegKey, path: &str, flags: u32, scope: &'static str,
    view: &'static str, scan: &mut Scan, deadline: Instant) -> bool {
    if scan.limited || Instant::now() >= deadline { return false; }
    let root = match root.open_subkey_with_flags(path, KEY_ENUMERATE_SUB_KEYS | flags) {
        Ok(key) => key,
        Err(e) if e.raw_os_error() == Some(2) => return true,
        Err(_) => return false,
    };
    let mut complete = true;
    let mut reader = RegistryReader { buffer: [0u8; MAX_VALUE_BYTES] };
    for key in root.enum_keys() {
        if scan.visited >= MAX_KEYS || scan.limited || Instant::now() >= deadline {
            scan.limited = true;
            return false;
        }
        scan.visited += 1;
        let name = match key { Ok(name) => name, Err(_) => { complete = false; break; } };
        let entry = match root.open_subkey_with_flags(&name, KEY_QUERY_VALUE | flags) {
            Ok(key) => key, Err(_) => { complete = false; continue; }
        };
        let Some(display) = reader.string(&entry, "DisplayName", 256, &mut complete) else { continue; };
        let msi = reader.number(&entry, "WindowsInstaller", &mut complete);
        let date = reader.string(&entry, "InstallDate", 32, &mut complete);
        scan.insert(Item {
            name: display,
            version: reader.string(&entry, "DisplayVersion", 128, &mut complete),
            publisher: reader.string(&entry, "Publisher", 256, &mut complete),
            install_date: date.as_deref().and_then(install_date),
            install_location: reader.string(&entry, "InstallLocation", 512, &mut complete),
            estimated_size_kib: reader.number(&entry, "EstimatedSize", &mut complete),
            registry_view: view,
            scope,
            product_code: product_code(&name, msi),
        });
    }
    complete && !scan.limited
}

fn user_sid(value: &str) -> bool {
    let rest = value.strip_prefix("S-1-5-21-").or_else(|| value.strip_prefix("S-1-12-1-"));
    rest.map_or(false, |s| s.split('-').count() == 4
        && s.split('-').all(|n| !n.is_empty() && n.parse::<u32>().is_ok()))
}

struct Snapshot {
    collected_at: i64,
    complete: bool,
    hash: String,
    canonical: Box<str>,
}

#[derive(Serialize)]
struct Coverage {
    all_user_profiles: bool,
    limited: bool,
    loaded_user_hives: usize,
    loaded_users_complete: bool,
    machine_32: bool,
    machine_64: bool,
}

#[derive(Serialize)]
struct Inventory<'a> {
    complete: bool,
    coverage: Coverage,
    items: &'a BTreeSet<Item>,
}

fn collect() -> Option<Snapshot> {
    let deadline = Instant::now() + SCAN_BUDGET;
    let mut scan = Scan::default();
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let machine64 = scan_view(&machine, UNINSTALL, KEY_WOW64_64KEY, "machine", "64-bit", &mut scan, deadline);
    let machine32 = scan_view(&machine, UNINSTALL, KEY_WOW64_32KEY, "machine", "32-bit", &mut scan, deadline);
    let users = RegKey::predef(HKEY_USERS);
    let mut user_complete = true;
    let mut loaded_users = 0usize;
    // Only loaded ordinary user hives. The per-user SOFTWARE key is shared
    // on supported Windows versions. Never emit SID or load offline hives.
    for (index, sid) in users.enum_keys().enumerate() {
        if index >= MAX_KEYS || Instant::now() >= deadline || scan.limited {
            user_complete = false; break;
        }
        let sid = match sid { Ok(sid) => sid, Err(_) => { user_complete = false; break; } };
        if !user_sid(&sid) { continue; }
        if loaded_users >= MAX_HIVES { user_complete = false; break; }
        loaded_users += 1;
        // Open the hive itself first. A disappeared/inaccessible hive is
        // not the same as a present hive with no Uninstall key.
        match users.open_subkey_with_flags(&sid, KEY_ENUMERATE_SUB_KEYS | KEY_WOW64_64KEY) {
            Ok(hive) => {
                user_complete &= scan_view(&hive, UNINSTALL, KEY_WOW64_64KEY, "user", "shared", &mut scan, deadline);
            }
            Err(_) => user_complete = false,
        }
    }
    let complete = machine64 && machine32 && user_complete && !scan.limited;
    // A failed read of both machine views without usable observations is not
    // evidence of an empty machine. Keep the last snapshot and retry later.
    if !machine64 && !machine32 && scan.rows.is_empty() { return None; }
    // Serialize the sorted rows directly: no full serde_json::Value tree.
    let canonical = serde_json::to_string(&Inventory {
        complete,
        coverage: Coverage {
            machine_64: machine64,
            machine_32: machine32,
            loaded_users_complete: user_complete,
            loaded_user_hives: loaded_users,
            all_user_profiles: false,
            limited: scan.limited,
        },
        items: &scan.rows,
    }).ok()?.into_boxed_str();
    Some(Snapshot { collected_at: unix_now(), complete, hash: digest(canonical.as_bytes()), canonical })
}

fn upload_body(snapshot: &Snapshot, id: &str, uuid: &str) -> String {
    let mut header = json!({
        "schema": 1, "id": id, "uuid": uuid,
        "managed_version": crate::managed_config::MANAGED_VERSION,
        "managed_build": crate::managed_config::MANAGED_BUILD,
        "collected_at": snapshot.collected_at, "hash": snapshot.hash,
    }).to_string();
    // Header is a locally constructed JSON object, canonical is generated
    // exclusively by serde_json in collect(), never received from the server.
    header.pop();
    header.reserve(snapshot.canonical.len() + 14);
    header.push_str(",\"inventory\":");
    header.push_str(&snapshot.canonical);
    header.push('}');
    header
}

#[derive(Clone, PartialEq, Eq)]
struct UploadKey { url: String, id: String, uuid: String, hash: String }

pub(crate) struct SoftwareInventory {
    next_due: Instant,
    worker: Option<JoinHandle<Option<Snapshot>>>,
    snapshot: Option<Snapshot>,
    last_attempt_at: Option<i64>,
    last_success_at: Option<i64>,
    attempt_status: &'static str,
    acknowledged: Option<UploadKey>,
    acknowledged_at: Option<Instant>,
    uploading: Option<(UploadKey, tokio::task::JoinHandle<hbb_common::ResultType<Response>>)>,
    discard_upload_result: bool,
    upload_after: Option<Instant>,
}

impl Default for SoftwareInventory {
    fn default() -> Self {
        Self {
            next_due: Instant::now() + START_DELAY, worker: None, snapshot: None,
            last_attempt_at: None, last_success_at: None, attempt_status: "not_collected",
            acknowledged: None, acknowledged_at: None, uploading: None, discard_upload_result: false, upload_after: None,
        }
    }
}

impl SoftwareInventory {
    // Backend can request a cached retransmission, not a new registry scan.
    // Limit successful explicit resends to one per 24h; failure retry is separate.
    pub(crate) fn request_resend(&mut self) {
        if self.acknowledged_at.map_or(true, |at| at.elapsed() >= INTERVAL) {
            self.acknowledged = None;
        }
    }

    pub(crate) fn cancel_upload(&mut self) {
        if let Some((_, task)) = self.uploading.as_ref() {
            // Keep the handle until it finishes; never overlap a cancelled
            // upload with a replacement. Cancellation cannot retract bytes
            // already accepted by the server.
            self.discard_upload_result = true;
            task.abort();
        }
    }

    // Reuse the UUID from existing heartbeat/sysinfo requests; do not
    // fetch and encode it on every 3-second idle software poll.
    pub(crate) fn observe_uuid(&mut self, uuid: &str) {
        if self.acknowledged.as_ref().map_or(false, |key| key.uuid != uuid) {
            self.acknowledged = None;
        }
        if self.uploading.as_ref().map_or(false, |(key, _)| key.uuid != uuid) {
            self.cancel_upload();
        }
    }

    pub(crate) async fn tick(&mut self, url: &str, id: &str) {
        let now = Instant::now();
        if self.uploading.as_ref().map_or(false, |(key, _)|
            key.url != url || key.id != id) {
            self.cancel_upload();
        }
        if self.worker.as_ref().map_or(false, |w| w.is_finished()) {
            if let Some(worker) = self.worker.take() {
                let result = worker.join().ok().flatten();
                self.last_attempt_at = Some(result.as_ref().map_or_else(unix_now, |s| s.collected_at));
                let complete = result.as_ref().map_or(false, |s| s.complete);
                self.attempt_status = if complete { "complete" } else if result.is_some() { "partial" } else { "failed" };
                let observed = result.is_some();
                if let Some(result) = result {
                    if complete { self.last_success_at = Some(result.collected_at); }
                    self.snapshot = Some(result);
                }
                // A usable but partial list (e.g. unavailable user hive) still
                // follows the daily schedule; only a failed scan retries sooner.
                self.next_due = now + next_scan_delay(observed);
            }
        }
        // Only the local schedule may initiate a registry scan.
        if self.worker.is_none() && now >= self.next_due {
            match std::thread::Builder::new().name("catdesk-software".into()).spawn(collect) {
                Ok(worker) => self.worker = Some(worker),
                Err(_) => {
                    self.attempt_status = "failed";
                    self.last_attempt_at = Some(unix_now());
                    self.next_due = now + FAILED_INTERVAL;
                    log::warn!("CatDesk software inventory worker could not start");
                }
            }
        }

        // Await only a finished task; HTTP I/O runs on the existing runtime.
        if self.uploading.as_ref().map_or(false, |(_, task)| task.is_finished()) {
            if let Some((key, task)) = self.uploading.take() {
                let discard = std::mem::take(&mut self.discard_upload_result);
                match task.await {
                    // A completed request can race with cancellation. Never
                    // acknowledge the old identity or apply its retry state.
                    _ if discard => {},
                    Ok(Ok(response)) if (200..300).contains(&response.status)
                        && response.body == "SOFTWARE_UPDATED" => {
                        self.acknowledged = Some(key);
                        self.acknowledged_at = Some(Instant::now());
                        self.upload_after = None;
                    }
                    Ok(Ok(response)) => {
                        // Unsupported endpoint or permanent rejection: avoid hammering legacy backends.
                        let minimum = if matches!(response.status, 400 | 404 | 405 | 413 | 422) || (200..300).contains(&response.status) {
                            FAILED_INTERVAL
                        } else { UPLOAD_RETRY };
                        self.upload_after = Some(Instant::now() + response.retry_after.unwrap_or(minimum).max(minimum));
                        log::warn!("CatDesk software inventory upload rejected (HTTP {})", response.status);
                    }
                    Err(e) if e.is_cancelled() => {
                        // Intentional cancellation is not a transport failure.
                    }
                    _ => {
                        self.upload_after = Some(Instant::now() + UPLOAD_RETRY);
                        log::warn!("CatDesk software inventory upload failed");
                    }
                }
            }
        }
        if self.uploading.is_some() || self.upload_after.map_or(false, |at| now < at) || id.is_empty() {
            return;
        }
        let Some(snapshot) = self.snapshot.as_ref() else { return; };
        // The key stores the heartbeat URL. Compare borrowed strings on
        // the common acknowledged path; allocate only for a real upload.
        if self.acknowledged.as_ref().map_or(false, |key|
            key.url == url && key.id == id && key.hash == snapshot.hash) {
            return;
        }
        let Some(base) = url.strip_suffix("/api/heartbeat") else { return; };
        let uuid = crate::encode64(hbb_common::get_uuid());
        let key = UploadKey { url: url.to_owned(), id: id.to_owned(),
            uuid, hash: snapshot.hash.clone() };
        // The worker already serialized and hashed the inventory. Reuse its
        // exact JSON bytes instead of allocating a second full Value tree on
        // the heartbeat runtime.
        let body = upload_body(snapshot, id, &key.uuid);
        if body.len() > MAX_PAYLOAD {
            self.upload_after = Some(now + FAILED_INTERVAL);
            log::warn!("CatDesk software inventory payload exceeds size limit");
            return;
        }
        let endpoint = format!("{base}/api/inventory/software");
        self.uploading = Some((key, tokio::spawn(async move { managed_api::software_post(endpoint, body).await })));
    }

    pub(crate) fn status(&self) -> Value {
        let snapshot = self.snapshot.as_ref();
        json!({
            "collected_at": snapshot.map(|s| s.collected_at),
            "last_attempt_at": self.last_attempt_at,
            "last_success_at": self.last_success_at,
            "status": self.attempt_status,
            "hash": snapshot.map(|s| s.hash.as_str()),
            "complete": snapshot.map(|s| s.complete),
            "collecting": self.worker.is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_fields() {
        assert_eq!(install_date("20260228").as_deref(), Some("2026-02-28"));
        assert_eq!(install_date("20260230"), None);
        let bytes: Vec<u8> = " A\r\nB ".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut complete = true;
        assert_eq!(decode_string(&bytes, 32, &mut complete).as_deref(), Some("AB"));
        assert!(complete);
        assert!(product_code("{12345678-1234-1234-1234-123456789abc}", Some(1)).is_some());
        assert!(product_code("{12345678-1234-1234-1234-123456789abc}", None).is_none());
    }
    #[test]
    fn registry_decoder_preserves_limits_and_rejects_malformed_values() {
        let encode = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let mut complete = true;
        assert_eq!(decode_string(&encode("测试\0\0"), 10, &mut complete).as_deref(), Some("测试"));
        assert!(complete);
        assert_eq!(decode_string(&encode(" A B "), 3, &mut complete).as_deref(), Some("A"));
        assert!(!complete);
        for bytes in [vec![1], vec![0x00, 0xd8], encode("A\0B")] {
            let mut complete = true;
            assert!(decode_string(&bytes, 10, &mut complete).is_none());
            assert!(!complete);
        }
    }

    #[test]
    fn ordinary_loaded_user_hives_only() {
        assert!(user_sid("S-1-5-21-1-2-3-1001"));
        assert!(user_sid("S-1-12-1-1-2-3-4"));
        assert!(!user_sid("S-1-5-18"));
        assert!(!user_sid("S-1-5-21-1-2-3-1001_Classes"));
        assert!(!user_sid(".DEFAULT"));
    }
    #[test]
    fn resend_cannot_change_scan_schedule() {
        let mut state = SoftwareInventory::default();
        let due = state.next_due;
        state.request_resend();
        assert_eq!(state.next_due, due);
        state.acknowledged_at = Some(Instant::now());
        state.acknowledged = Some(UploadKey { url: "x".into(), id: "1".into(), uuid: "u".into(), hash: "h".into() });
        state.request_resend();
        assert!(state.acknowledged.is_some());
        assert_eq!(state.next_due, due);
    }
    #[test]
    fn uuid_observation_invalidates_ack_without_rescheduling_scan() {
        let mut state = SoftwareInventory::default();
        let due = state.next_due;
        state.acknowledged = Some(UploadKey { url: "x".into(), id: "1".into(), uuid: "old".into(), hash: "h".into() });
        state.observe_uuid("old");
        assert!(state.acknowledged.is_some());
        state.observe_uuid("new");
        assert!(state.acknowledged.is_none());
        assert_eq!(state.next_due, due);
    }

    #[test]
    fn daily_schedule_and_failed_retry_are_distinct() {
        assert_eq!(START_DELAY, Duration::from_secs(60));
        assert_eq!(next_scan_delay(true), Duration::from_secs(86400));
        assert_eq!(next_scan_delay(false), Duration::from_secs(3600));
        let mut state = SoftwareInventory::default();
        let due = state.next_due;
        for _ in 0..100 { state.request_resend(); }
        assert_eq!(state.next_due, due);
        assert!(state.worker.is_none());
    }

    #[test]
    fn duplicate_rows_and_size_limits_are_bounded() {
        let mut scan = Scan::default();
        let item = Item {
            name: "Example".to_owned(), version: None, publisher: None,
            install_date: None, install_location: None, estimated_size_kib: None,
            registry_view: "64-bit", scope: "machine", product_code: None,
        };
        scan.insert(item.clone());
        let bytes = scan.bytes;
        assert_eq!(bytes, serde_json::to_vec(&item).unwrap().len() + 1);
        scan.insert(item.clone());
        assert_eq!(scan.rows.len(), 1);
        assert_eq!(scan.bytes, bytes);
        scan.bytes = MAX_LIST_BYTES;
        let mut other = item;
        other.name = "Other".to_owned();
        scan.insert(other);
        assert!(scan.limited);
        assert_eq!(scan.rows.len(), 1);
    }

    #[test]
    fn upload_preserves_canonical_bytes_and_escapes_identity() {
        let canonical = json!({"items":[{"name":"测试 \"app\""}],"complete":true}).to_string().into_boxed_str();
        let snapshot = Snapshot { collected_at: 100, complete: true,
            hash: digest(canonical.as_bytes()), canonical };
        let body = upload_body(&snapshot, "id\"\\", "uuid");
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["id"], "id\"\\");
        assert_eq!(value["hash"], snapshot.hash);
        assert_eq!(value["inventory"].to_string(), snapshot.canonical.as_ref());
        assert!(body.ends_with(&format!(",\"inventory\":{}}}", snapshot.canonical)));
    }
    #[test]
    fn direct_serialization_preserves_inventory_schema_and_order() {
        let item = Item {
            name: "测试 App".to_owned(), version: Some("1.0".to_owned()),
            publisher: None, install_date: None, install_location: None,
            estimated_size_kib: None, registry_view: "64-bit", scope: "machine",
            product_code: None,
        };
        let mut rows = BTreeSet::new();
        rows.insert(item.clone());
        let mut second = item;
        second.name = "Other".to_owned();
        rows.insert(second);
        let inventory = Inventory {
            complete: true,
            coverage: Coverage {
                machine_64: true, machine_32: true, loaded_users_complete: true,
                loaded_user_hives: 0, all_user_profiles: false, limited: false,
            },
            items: &rows,
        };
        let encoded = serde_json::to_string(&inventory).unwrap();
        let data: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(data["items"], json!(&rows));
        assert_eq!(data["complete"], true);
        assert_eq!(data["coverage"]["all_user_profiles"], false);
        assert_eq!(data["coverage"]["machine_64"], true);
        assert_eq!(encoded, serde_json::to_string(&inventory).unwrap());
    }

    #[test]
    fn local_read_only_inventory_smoke() {
        let snapshot = collect().expect("local uninstall registry unavailable");
        assert_eq!(snapshot.hash, digest(snapshot.canonical.as_bytes()));
        assert!(snapshot.canonical.len() <= MAX_PAYLOAD);
        let data: Value = serde_json::from_str(&snapshot.canonical).unwrap();
        assert!(data["items"].as_array().unwrap().len() <= MAX_ITEMS);
    }
}
