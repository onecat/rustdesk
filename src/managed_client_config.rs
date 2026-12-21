//! CatDesk V1.4 heartbeat configuration candidate.
//! Only fixed, low-risk user display defaults are writable. The service must
//! not write a logged-in user's profile as SYSTEM; that adapter is not yet enabled.
use hbb_common::{
    config::{self, Config, UserDefaultConfig},
    toml,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
};
use hbb_common::tokio::{task::{self, JoinHandle}};

const MAX_REQUEST: usize = 8 * 1024;
const MAX_OPTIONS: usize = 32;
const MAX_PREFS_FILE: u64 = 256 * 1024;
const DISPLAY_KEYS: &[&str] = &["view_style", "scroll_style", "image_quality"];
const READ_ONLY_KEYS: &[&str] = &[
    "display_scope", "tcp_punch_enabled", "udp_punch_enabled", "ipv6_punch_enabled",
    "disable_udp", "use_websocket", "id_registration_transport", "webrtc_enabled",
    "id_server", "relay_server", "api_server", "managed_auto_update_enabled",
];

// Serialize the GUI's existing load/set operation and the on-demand worker
// within the portable main process. Never claim cross-process locking.
pub(crate) static DISPLAY_CONFIG_LOCK: Mutex<()> = Mutex::new(());

fn valid_value(key: &str, value: &str) -> bool {
    match key {
        "view_style" => matches!(value, "adaptive" | "original"),
        "scroll_style" => matches!(value, "scrollauto" | "scrolledge" | "scrollbar"),
        "image_quality" => matches!(value, "balanced" | "best" | "low"),
        _ => false,
    }
}

fn request_id(value: &Value) -> Option<&str> {
    let id = value.get("request_id")?.as_str()?;
    (!id.is_empty() && id.len() <= 64 &&
        id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
        .then_some(id)
}

fn failure(id: &str, error: &'static str, field: Option<&str>, actual: Option<Value>) -> Value {
    let mut result = json!({"request_id": id, "success": false, "error": error});
    if let Some(field) = field {
        result["failed_option"] = json!(field);
    }
    if let Some(actual) = actual {
        result["options"] = actual;
    }
    result
}

struct SetRequest {
    id: String,
    options: BTreeMap<String, String>,
}

fn parse_set(value: &Value) -> Option<Result<SetRequest, Value>> {
    let id = request_id(value)?;
    let invalid = || failure(id, "invalid_request", None, None);
    if value.as_object().map(|v| v.len()) != Some(2)
        || serde_json::to_vec(value).map_or(true, |v| v.len() > MAX_REQUEST)
    {
        return Some(Err(invalid()));
    }
    let Some(options) = value.get("options").and_then(Value::as_object) else {
        return Some(Err(invalid()));
    };
    if options.is_empty() || options.len() > MAX_OPTIONS {
        return Some(Err(invalid()));
    }
    let mut parsed = BTreeMap::new();
    for (key, raw) in options {
        if READ_ONLY_KEYS.contains(&key.as_str()) {
            return Some(Err(failure(id, "locked_option", Some(key), None)));
        }
        if !DISPLAY_KEYS.contains(&key.as_str()) {
            // Do not echo attacker-controlled unknown keys or values.
            return Some(Err(failure(id, "unsupported_option", None, None)));
        }
        let Some(v) = raw.as_str().filter(|v| valid_value(key, v)) else {
            return Some(Err(failure(id, "invalid_value", Some(key), None)));
        };
        parsed.insert(key.clone(), v.to_owned());
    }
    Some(Ok(SetRequest { id: id.to_owned(), options: parsed }))
}

fn user_path() -> Option<PathBuf> {
    // A service or elevated process must not derive a different user's path
    // from environment variables or rewrite a user-owned file as SYSTEM.
    if crate::platform::is_installed() || !crate::is_main()
        || crate::platform::is_root()
        || crate::platform::is_elevated(None).unwrap_or(true)
    {
        return None;
    }
    let base = Config::file();
    if !base.is_absolute() || base.extension()?.to_str()? != "toml" {
        return None;
    }
    let name = base.file_stem()?.to_str()?;
    Some(base.with_file_name(format!("{name}_default.toml")))
}

type ReadError = ();
fn read_display(path: &Path) -> Result<(toml::Value, UserDefaultConfig), ReadError> {
    let mut text = String::new();
    match File::open(path) {
        Ok(file) => {
            let metadata = file.metadata().map_err(|_| ())?;
            if !metadata.is_file() || metadata.len() > MAX_PREFS_FILE {
                return Err(());
            }
            file.take(MAX_PREFS_FILE + 1).read_to_string(&mut text).map_err(|_| ())?;
            if text.len() as u64 > MAX_PREFS_FILE {
                return Err(());
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok((toml::Value::Table(Default::default()), UserDefaultConfig::default()));
        }
        Err(_) => return Err(()),
    }
    let raw: toml::Value = toml::from_str(&text).map_err(|_| ())?;
    let config: UserDefaultConfig = raw.clone().try_into().map_err(|_| ())?;
    // Upstream deserializers accept malformed option values by dropping them.
    // Refuse such files instead of silently replacing or losing settings.
    if let Some(options) = raw.get("options") {
        let table = options.as_table().ok_or(())?;
        if table.values().any(|v| !v.is_str()) {
            return Err(());
        }
    }
    Ok((raw, config))
}

fn actual_options(config: &UserDefaultConfig, keys: impl Iterator<Item = impl AsRef<str>>) -> Value {
    Value::Object(keys.map(|key| {
        let key = key.as_ref();
        (key.to_owned(), json!(config.get(key)))
    }).collect())
}

fn changes(config: &UserDefaultConfig, options: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    options.iter().filter(|(key, value)| config.get(key) != **value)
        .map(|(key, value)| (key.clone(), value.clone())).collect()
}

// Use the bytes checked against MAX_PREFS_FILE, rather than serializing
// with a different TOML version in confy. Like the existing config writer,
// replace using a same-directory temporary file; always clean up our own
// temporary file on failure, including cancellation and a failed rename.
fn write_display(path: &Path, bytes: &[u8], still_allowed: impl Fn() -> bool) -> io::Result<()> {
    if bytes.len() as u64 > MAX_PREFS_FILE {
        return Err(io::Error::new(ErrorKind::InvalidData, "display configuration too large"));
    }
    let parent = path.parent().ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "missing parent"))?;
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".catdesk-config-{}.tmp", hbb_common::uuid::Uuid::new_v4()));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&temp)?;
    // Construct the cleanup guard only after create_new succeeds. A path
    // collision must not remove another writer's file.
    struct Cleanup(Option<PathBuf>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Some(path) = &self.0 { let _ = fs::remove_file(path); }
        }
    }
    let mut cleanup = Cleanup(Some(temp));
    let written = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    written?;
    if !still_allowed() {
        return Err(io::Error::new(ErrorKind::Interrupted, "configuration change cancelled"));
    }
    fs::rename(cleanup.0.as_ref().ok_or_else(|| io::Error::new(ErrorKind::Other, "missing temporary file"))?, path)?;
    // Disarm after rename; the old name is no longer owned by us.
    cleanup.0 = None;
    Ok(())
}

fn apply_at(path: &Path, request: &SetRequest, still_allowed: impl Fn() -> bool) -> Value {
    let id = &request.id;
    let Ok(_lock) = DISPLAY_CONFIG_LOCK.lock() else {
        return failure(id, "save_failed", None, None);
    };
    // Validate policy for every key before any write.
    if let Some(key) = request.options.keys().find(|key|
        config::OVERWRITE_DISPLAY_SETTINGS.read().unwrap().contains_key(key.as_str()))
    {
        return failure(id, "locked_option", Some(key), None);
    }
    if !still_allowed() {
        return failure(id, "permission_denied", None, None);
    }
    let Ok((mut raw, before)) = read_display(path) else {
        return failure(id, "save_failed", None, None);
    };
    let changed = changes(&before, &request.options);
    if !changed.is_empty() {
        let original = raw.clone();
        let Some(table) = raw.as_table_mut() else {
            return failure(id, "save_failed", None, None);
        };
        let Some(options) = table.entry("options".to_owned())
            .or_insert_with(|| toml::Value::Table(Default::default())).as_table_mut() else {
            return failure(id, "save_failed", None, None);
        };
        let defaults = config::DEFAULT_DISPLAY_SETTINGS.read().unwrap();
        for (key, value) in changed {
            if defaults.get(&key) == Some(&value) {
                options.remove(&key);
            } else {
                options.insert(key, toml::Value::String(value));
            }
        }
        drop(defaults);
        let Ok(encoded) = toml::to_string_pretty(&raw) else {
            return failure(id, "save_failed", None, None);
        };
        if encoded.len() as u64 > MAX_PREFS_FILE {
            return failure(id, "save_failed", None, None);
        }
        // The same-process GUI is serialized by DISPLAY_CONFIG_LOCK. A
        // separate process may also write preferences; detect a changed
        // source immediately before replacement rather than knowingly
        // overwriting its changes. This is not a cross-process CAS.
        if !still_allowed() {
            return failure(id, "permission_denied", None, None);
        }
        let Ok((latest, latest_config)) = read_display(path) else {
            return failure(id, "verify_failed", None, None);
        };
        if latest != original {
            return failure(id, "verify_failed", None, Some(actual_options(&latest_config, request.options.keys())));
        }
        if let Err(err) = write_display(path, encoded.as_bytes(), || {
            still_allowed() && read_display(path).map_or(false, |(latest, _)| latest == original)
        }) {
            let actual = read_display(path).ok()
                .map(|(_, v)| actual_options(&v, request.options.keys()));
            let code = if err.kind() == ErrorKind::Interrupted { "verify_failed" } else { "save_failed" };
            return failure(id, code, None, actual);
        }
    }
    // Read disk again, not only the previous in-memory object. A persisted
    // default does not change per-peer overrides or already running sessions.
    if !still_allowed() {
        return failure(id, "permission_denied", None, None);
    }
    let Ok((_, after)) = read_display(path) else {
        return failure(id, "verify_failed", None, None);
    };
    let actual = actual_options(&after, request.options.keys());
    if let Some(key) = request.options.iter()
        .find(|(key, value)| after.get(key) != **value).map(|(key, _)| key)
    {
        return failure(id, "verify_failed", Some(key), Some(actual));
    }
    json!({"request_id": id, "success": true, "options": actual})
}

fn snapshot(path: Option<&Path>) -> Value {
    let prefs = path.and_then(|path| {
        let _lock = DISPLAY_CONFIG_LOCK.lock().ok()?;
        read_display(path).ok().map(|(_, prefs)| prefs)
    });
    let mut out = Map::new();
    for key in DISPLAY_KEYS {
        out.insert((*key).to_owned(), prefs.as_ref().map_or(Value::Null, |p| json!(p.get(key))));
    }
    let user_available = prefs.is_some();
    out.insert("display_scope".to_owned(), json!(if user_available { "current_user_defaults" } else { "unavailable" }));
    // These local options describe the current user, not SYSTEM's profile.
    for (key, get) in [
        ("tcp_punch_enabled", crate::get_tcp_punch_enabled as fn() -> bool),
        ("udp_punch_enabled", crate::get_udp_punch_enabled),
        ("ipv6_punch_enabled", crate::get_ipv6_punch_enabled),
    ] {
        out.insert(key.to_owned(), if user_available { json!(get()) } else { Value::Null });
    }
    let ws = config::use_ws();
    let disable_udp = crate::is_udp_disabled();
    let transport = if ws { "wss" } else if disable_udp || Config::is_proxy()
        || (cfg!(debug_assertions) && option_env!("TEST_TCP").is_some()) { "tcp" } else { "udp" };
    out.insert("disable_udp".to_owned(), json!(disable_udp));
    out.insert("use_websocket".to_owned(), json!(ws));
    out.insert("id_registration_transport".to_owned(), json!(transport));
    out.insert("webrtc_enabled".to_owned(), json!(crate::get_webrtc_enabled()));
    out.insert("id_server".to_owned(), json!(Config::get_rendezvous_server()));
    out.insert("relay_server".to_owned(), json!(Config::get_option("relay-server")));
    let api = crate::common::get_api_server(String::new(), String::new());
    out.insert("api_server".to_owned(), if api.is_empty() { Value::Null } else { json!(api) });
    out.insert("managed_auto_update_enabled".to_owned(), json!(
        crate::managed_config::managed_updates_enabled()
            && crate::platform::is_installed()
            && crate::platform::is_msi_installed().unwrap_or(false)));
    Value::Object(out)
}

// Recheck on the worker itself, not just on the 15/3 second heartbeat.
// This is best-effort cancellation before writing; an already completed write
// is not rolled back, and an OS file call cannot be forcibly cancelled.
fn current_identity(expected: &(String, String, String)) -> bool {
    let api = crate::common::get_api_server(
        Config::get_option("api-server"), Config::get_option("custom-rendezvous-server"));
    !api.is_empty() && format!("{api}/api/heartbeat") == expected.0
        && Config::get_id() == expected.1
        && crate::encode64(hbb_common::get_uuid()) == expected.2
        && !config::option2bool("stop-service", &Config::get_option("stop-service"))
}

#[derive(Default)]
struct WorkOutput {
    result: Option<Value>,
    snapshot: Option<Value>,
}

struct Worker {
    handle: JoinHandle<WorkOutput>,
    cancelled: Arc<AtomicBool>,
    id: Option<String>,
}

#[derive(Default)]
pub(crate) struct ClientConfigState {
    identity: Option<(String, String, String)>,
    snapshot: Option<Value>,
    result: Option<Value>,
    last_ack: Option<String>,
    worker: Option<Worker>,
}

impl ClientConfigState {
    pub(crate) fn reset(&mut self) {
        self.identity = None;
        self.snapshot = None;
        self.result = None;
        self.last_ack = None;
        if let Some(worker) = &self.worker {
            worker.cancelled.store(true, Ordering::Release);
        }
        // Keep the handle until it finishes: never spawn unbounded workers.
    }

    pub(crate) fn observe_identity(&mut self, url: &str, id: &str, uuid: &str) {
        if !matches!(&self.identity, Some((u, i, d)) if u == url && i == id && d == uuid) {
            self.reset();
            self.identity = Some((url.to_owned(), id.to_owned(), uuid.to_owned()));
        }
    }

    pub(crate) fn observe_device(&mut self, url: &str, id: &str) {
        if self.identity.as_ref().is_some_and(|(u, i, _)| u != url || i != id) {
            self.reset();
        }
    }

    pub(crate) fn has_activity(&self, rsp: &HashMap<&str, Value>) -> bool {
        self.worker.is_some() || self.snapshot.is_some() || self.result.is_some() ||
            ["get_config", "set_config", "config_ack"].iter().any(|key| rsp.contains_key(key))
    }

    pub(crate) async fn collect(&mut self) {
        if !self.worker.as_ref().map_or(false, |w| w.handle.is_finished()) {
            return;
        }
        let Some(worker) = self.worker.take() else { return; };
        let output = worker.handle.await;
        if worker.cancelled.load(Ordering::Acquire) || self.identity.is_none() {
            return;
        }
        match output {
            Ok(output) => {
                if output.result.is_some() { self.result = output.result; }
                if output.snapshot.is_some() { self.snapshot = output.snapshot; }
            }
            Err(_) => {
                if let Some(id) = worker.id {
                    self.result = Some(failure(&id, "save_failed", None, None));
                }
            }
        }
    }

    pub(crate) fn append(&self, heartbeat: &mut Value) {
        if let Some(value) = &self.snapshot {
            heartbeat["client_config"] = value.clone();
        }
        if let Some(value) = &self.result {
            heartbeat["config_result"] = value.clone();
        }
    }

    pub(crate) fn on_response(&mut self, rsp: &mut HashMap<&str, Value>) {
        if self.identity.is_none() {
            return;
        }
        // The loop calls this only for a successfully decoded response to the
        // heartbeat that contained these results; HTTP failure retains them.
        if let Some(ack) = rsp.remove("config_ack").as_ref().and_then(Value::as_str) {
            if self.result.as_ref().and_then(request_id) == Some(ack) {
                self.result = None;
                self.last_ack = Some(ack.to_owned());
            }
        }
        let get = match rsp.remove("get_config") {
            Some(Value::Bool(true)) => true,
            None | Some(Value::Bool(false)) => {
                // Absence or explicit false in a valid response acknowledges a read.
                self.snapshot = None;
                false
            }
            // Malformed control fields cannot acknowledge a previously sent result.
            Some(_) => false,
        };
        let set = rsp.remove("set_config");
        if self.worker.is_some() {
            return;
        }
        let mut request = None;
        if self.result.is_none() {
            if let Some(value) = set.as_ref() {
                if request_id(value).is_some() && request_id(value) != self.last_ack.as_deref() {
                    match parse_set(value) {
                        Some(Ok(v)) => request = Some(v),
                        Some(Err(v)) => self.result = Some(v),
                        None => {}
                    }
                }
            }
        }
        let read = get && (self.snapshot.is_none() || request.is_some());
        if read && request.is_some() {
            // A read accompanying a write must not retransmit an old snapshot
            // while that write is still pending. Return the post-write values.
            self.snapshot = None;
        }
        if request.is_none() && !read {
            return;
        }
        let Some(expected) = self.identity.clone() else { return; };
        let id = request.as_ref().map(|r| r.id.clone());
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel = cancelled.clone();
        let handle = task::spawn_blocking(move || {
            let allowed = || {
                if cancel.load(Ordering::Acquire) || !current_identity(&expected) {
                    cancel.store(true, Ordering::Release);
                    false
                } else {
                    true
                }
            };
            if !allowed() {
                return WorkOutput::default();
            }
            let path = user_path();
            let result = request.map(|request| {
                match path.as_deref() {
                    Some(path) => apply_at(path, &request, &allowed),
                    None => failure(&request.id, "permission_denied", None, None),
                }
            });
            let snapshot = (read && allowed()).then(|| snapshot(path.as_deref()));
            if !allowed() {
                return WorkOutput::default();
            }
            WorkOutput { result, snapshot }
        });
        self.worker = Some(Worker { handle, cancelled, id });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_entire_batch_and_limits() {
        let ok = json!({"request_id":"10001","options":{"scroll_style":"scrollauto","view_style":"adaptive","image_quality":"low"}});
        assert!(matches!(parse_set(&ok), Some(Ok(_))));
        for (key, value, code) in [
            ("view_style", json!("bad"), "invalid_value"),
            ("view_style", json!(true), "invalid_value"),
            ("image_quality", json!("custom"), "invalid_value"),
            ("disable_udp", json!(true), "locked_option"),
            ("password", json!("secret"), "unsupported_option"),
        ] {
            let mut bad = ok.clone();
            bad["options"][key] = value;
            let Some(Err(result)) = parse_set(&bad) else { panic!("invalid option accepted"); };
            assert_eq!(result["error"], code);
            assert_eq!(result["success"], false);
        }
        let bad = json!({"request_id":"10001","options":{"view_style":"a".repeat(MAX_REQUEST)}});
        assert!(matches!(parse_set(&bad), Some(Err(_))));
        assert!(parse_set(&json!({"request_id":"../bad","options":{}})).is_none());
        assert!(matches!(parse_set(&json!({"request_id":"a","options":{}})), Some(Err(_))));
    }

    #[test]
    fn ack_identity_and_duplicate_are_bounded() {
        let mut state = ClientConfigState::default();
        state.observe_identity("url", "id", "uuid");
        state.result = Some(json!({"request_id":"a","success":true}));
        state.snapshot = Some(json!({"view_style":"adaptive"}));
        let mut hb = json!({});
        state.append(&mut hb);
        assert_eq!(hb["config_result"]["request_id"], "a");
        state.on_response(&mut HashMap::from([("config_ack",json!("wrong")),("get_config",json!(true))]));
        assert!(state.result.is_some());
        assert!(state.snapshot.is_some());
        state.on_response(&mut HashMap::from([
            ("config_ack",json!("a")),
            ("set_config",json!({"request_id":"a","options":{"view_style":"adaptive"}}))
        ]));
        assert!(state.result.is_none());
        assert!(state.snapshot.is_none());
        assert!(state.worker.is_none());
        state.result = Some(json!({"request_id":"b","success":true}));
        state.observe_identity("url", "id", "new-uuid");
        assert!(state.result.is_none());
        assert!(state.last_ack.is_none());
    }

    #[test]
    fn verified_batch_write_noop_and_failed_read() {
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
        }
        let temp = Temp(std::env::temp_dir().join(format!("catdesk-config-test-{}", hbb_common::uuid::Uuid::new_v4())));
        std::fs::create_dir(&temp.0).unwrap();
        let path = temp.0.join("test.toml");
        std::fs::write(&path, "[options]\nview_style = \"original\"\nscroll_style = \"scrollbar\"\nother = \"keep\"\n").unwrap();
        let Some(Ok(req)) = parse_set(&json!({"request_id":"a","options":{"view_style":"adaptive","scroll_style":"scrollauto"}})) else { panic!("parse"); };
        let result = apply_at(&path, &req, || true);
        assert_eq!(result["success"], true);
        assert_eq!(result["options"]["view_style"], "adaptive");
        assert_eq!(result["options"]["scroll_style"], "scrollauto");
        let first = std::fs::read(&path).unwrap();
        let (raw, cfg) = read_display(&path).unwrap();
        assert_eq!(raw["options"]["other"].as_str(), Some("keep"));
        assert!(changes(&cfg, &req.options).is_empty());
        assert_eq!(apply_at(&path, &req, || true)["success"], true);
        assert_eq!(std::fs::read(&path).unwrap(), first);
        std::fs::write(&path, "invalid TOML [").unwrap();
        assert_eq!(apply_at(&path, &req, || true)["error"], "save_failed");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "invalid TOML [");
        std::fs::write(&path, "[options]\nview_style = 123\n").unwrap();
        assert_eq!(apply_at(&path, &req, || true)["error"], "save_failed");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[options]\nview_style = 123\n");
        std::fs::write(&path, "x".repeat(MAX_PREFS_FILE as usize + 1)).unwrap();
        assert_eq!(apply_at(&path, &req, || true)["error"], "save_failed");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_PREFS_FILE + 1);
    }

    #[test]
    fn pending_failure_is_retransmitted_and_identity_change_clears_it() {
        let mut state = ClientConfigState::default();
        state.observe_identity("url", "a", "uuid");
        state.on_response(&mut HashMap::from([
            ("set_config", json!({"request_id":"a","options":{"view_style":false}})),
        ]));
        let mut hb = json!({});
        state.append(&mut hb);
        assert_eq!(hb["config_result"]["error"], "invalid_value");
        let original = hb["config_result"].clone();
        // Backend retry or premature next request cannot replace pending result.
        state.on_response(&mut HashMap::from([
            ("set_config", json!({"request_id":"b","options":{"view_style":"adaptive"}})),
        ]));
        let mut retry = json!({});
        state.append(&mut retry);
        assert_eq!(retry["config_result"], original);
        state.observe_device("url", "different");
        let mut hb = json!({});
        state.append(&mut hb);
        assert_eq!(hb, json!({}));
        assert!(state.identity.is_none());
    }

    #[test]
    fn malformed_read_flag_does_not_ack_snapshot() {
        let mut state = ClientConfigState::default();
        state.observe_identity("url", "id", "uuid");
        state.snapshot = Some(json!({"view_style":"adaptive"}));
        state.on_response(&mut HashMap::from([("get_config", json!("false"))]));
        assert!(state.snapshot.is_some());
        state.on_response(&mut HashMap::from([("get_config", json!(false))]));
        assert!(state.snapshot.is_none());
    }

    #[test]
    fn write_failure_and_cancel_clean_up_temporary_files() {
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let temp = Temp(std::env::temp_dir().join(format!("catdesk-write-test-{}", hbb_common::uuid::Uuid::new_v4())));
        fs::create_dir(&temp.0).unwrap();
        let target = temp.0.join("prefs.toml");
        fs::write(&target, b"old").unwrap();
        let error = write_display(&target, b"new", || false).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Interrupted);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
        fs::remove_file(&target).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(write_display(&target, b"new", || true).is_err());
        assert!(target.is_dir());
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
    }

    #[test]
    fn canceled_work_never_writes() {
        let path = std::env::temp_dir().join(format!("catdesk-cancel-test-{}.toml", hbb_common::uuid::Uuid::new_v4()));
        let Some(Ok(req)) = parse_set(&json!({"request_id":"a","options":{"view_style":"adaptive"}})) else { panic!("parse"); };
        assert_eq!(apply_at(&path, &req, || false)["error"], "permission_denied");
        assert!(!path.exists());
    }
}
