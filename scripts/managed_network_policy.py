"""Apply the pinned CatDesk network policy to the hbb_common submodule.

Run before cargo/build.py on Windows. Idempotent; refuse unknown upstream text.
Does not access the network or modify the upstream repository.
"""
import argparse
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SUB = ROOT / "libs" / "hbb_common"
EDITS = [
  [
    "src/config.rs",
    "pub const RENDEZVOUS_SERVERS: &[&str] = &[\"rs-ny.rustdesk.com\"];",
    "pub const RENDEZVOUS_SERVERS: &[&str] = &[\"rustdesk-server.catmak.name\"];"
  ],
  [
    "src/config.rs",
    "    pub fn get_rendezvous_server() -> String {\n        let mut rendezvous_server = EXE_RENDEZVOUS_SERVER.read().unwrap().clone();\n        if rendezvous_server.is_empty() {\n            rendezvous_server = Self::get_option(\"custom-rendezvous-server\");\n        }\n        if rendezvous_server.is_empty() {\n            rendezvous_server = PROD_RENDEZVOUS_SERVER.read().unwrap().clone();\n        }\n        if rendezvous_server.is_empty() {\n            rendezvous_server = CONFIG2.read().unwrap().rendezvous_server.clone();\n        }\n        if rendezvous_server.is_empty() {\n            rendezvous_server = Self::get_rendezvous_servers()\n                .drain(..)\n                .next()\n                .unwrap_or_default();\n        }\n        if !rendezvous_server.contains(':') {\n            rendezvous_server = format!(\"{rendezvous_server}:{RENDEZVOUS_PORT}\");\n        }\n        rendezvous_server\n    }\n\n    pub fn get_rendezvous_servers() -> Vec<String> {\n        let s = EXE_RENDEZVOUS_SERVER.read().unwrap().clone();\n        if !s.is_empty() {\n            return vec![s];\n        }\n        let s = Self::get_option(\"custom-rendezvous-server\");\n        if !s.is_empty() {\n            return vec![s];\n        }\n        let s = PROD_RENDEZVOUS_SERVER.read().unwrap().clone();\n        if !s.is_empty() {\n            return vec![s];\n        }\n        let serial_obsolute = CONFIG2.read().unwrap().serial > SERIAL;\n        if serial_obsolute {\n            let ss: Vec<String> = Self::get_option(\"rendezvous-servers\")\n                .split(',')\n                .filter(|x| x.contains('.'))\n                .map(|x| x.to_owned())\n                .collect();\n            if !ss.is_empty() {\n                return ss;\n            }\n        }\n        return RENDEZVOUS_SERVERS.iter().map(|x| x.to_string()).collect();\n    }\n\n",
    "    // CATDESK_NETWORK_POLICY: no upstream or filename-based fallback.\n    pub fn get_rendezvous_server() -> String {\n        \"rustdesk-server.catmak.name:21116\".to_owned()\n    }\n\n    pub fn get_rendezvous_servers() -> Vec<String> {\n        vec![\"rustdesk-server.catmak.name\".to_owned()]\n    }\n\n"
  ],
  [
    "src/webrtc.rs",
    "static DEFAULT_ICE_SERVERS: [&str; 4] = [\n    \"stun:stun.cloudflare.com:3478\",\n    \"stun:stun.l.google.com:19302\",\n    \"stun:stun.antisip.com:3478\",\n    \"stun:stun.nextcloud.com:443\",\n];",
    "// CATDESK_NETWORK_POLICY: no external STUN defaults.\nstatic DEFAULT_ICE_SERVERS: [&str; 0] = [];"
  ],
  [
    "src/webrtc.rs",
    "if !has_stun {",
    "if !has_stun && !DEFAULT_ICE_SERVERS.is_empty() {"
  ],
  [
    "src/socket_client.rs",
    "pub async fn query_nip_io(addr: &SocketAddr) -> ResultType<SocketAddr> {\n    tokio::net::lookup_host(format!(\"{}.nip.io:{}\", addr.ip(), addr.port()))\n        .await?\n        .find(|x| x.is_ipv6())\n        .context(\"Failed to get ipv6 from nip.io\")\n}\n\n#[inline]\npub fn ipv4_to_ipv6(addr: String, ipv4: bool) -> String {\n    if !ipv4 && crate::is_ipv4_str(&addr) {\n        if let Some(ip) = addr.split(':').next() {\n            return addr.replace(ip, &format!(\"{ip}.nip.io\"));\n        }\n    }\n    addr\n}\n\n",
    "pub async fn query_nip_io(_addr: &SocketAddr) -> ResultType<SocketAddr> {\n    // CATDESK_NETWORK_POLICY: fail closed; never resolve a third-party DNS alias.\n    anyhow::bail!(\"IPv4-to-IPv6 DNS alias conversion is disabled\")\n}\n\n#[inline]\npub fn ipv4_to_ipv6(addr: String, _ipv4: bool) -> String {\n    addr\n}\n\n"
  ],
  [
    "src/socket_client.rs",
    "        return Ok(Stream::WebRTC(\n            webrtc::WebRTCStream::new(&target.to_string(), false, ms_timeout).await?,\n        ));",
    "        anyhow::bail!(\"WebRTC endpoints are disabled\");"
  ],
  [
    "src/webrtc.rs",
    "        Self::parse_ice_servers(&config::Config::get_option(\n            config::keys::OPTION_ICE_SERVERS,\n        ))",
    "        // Managed builds do not accept a saved custom STUN/TURN list.\n        Vec::new()"
  ],
  [
    "src/websocket.rs",
    "    let relay_server = Config::get_option(OPTION_RELAY_SERVER);",
    "    let relay_server = \"rustdesk-relay.catmak.name\".to_owned();"
  ],
  [
    "src/websocket.rs",
    "        let api_server = Config::get_option(\"api-server\");\n        if api_server.starts_with(\"https\") {\n            \"wss\"\n        } else {\n            \"ws\"\n        }",
    "        // Managed private domain transport always uses TLS, even if an\n        // old persisted API option would have selected plaintext.\n        \"wss\""
  ],
  [
    "src/websocket.rs",
    "    let own_servers = [\n        EXE_RENDEZVOUS_SERVER.read().unwrap().clone(),\n        Config::get_option(\"custom-rendezvous-server\"),\n        PROD_RENDEZVOUS_SERVER.read().unwrap().clone(),\n        relay_server.to_owned(),\n    ];",
    "    let own_servers = [\n        \"rustdesk-server.catmak.name\".to_owned(),\n        \"rustdesk-relay.catmak.name\".to_owned(),\n    ];"
  ],
  [
    "src/websocket.rs",
    "fn websocket_port(host: &str, relay_server: &str) -> Option<u16> {",
    "fn websocket_port(host: &str, _relay_server: &str) -> Option<u16> {"
  ]
]

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    files = {}
    for path, old, new in EDITS:
        file = SUB / path
        text = files.get(file)
        if text is None:
            text = file.read_text(encoding="utf-8")
        if text.count(new) == 1 and old not in text:
            files[file] = text
            continue
        # Upgrade the previous exact generated WebRTC wording on a reused
        # build tree without loosening the pinned-source check.
        if path == "src/socket_client.rs" and "WebRTC endpoints are disabled" in new:
            legacy = new.replace("WebRTC endpoints are disabled", "WebRTC endpoints are disabled by CatDesk policy")
            if not args.check and text.count(legacy) == 1 and old not in text and new not in text:
                files[file] = text.replace(legacy, new, 1)
                continue
        if args.check or text.count(old) != 1:
            raise SystemExit(f"CatDesk network policy: unexpected source: {path}")
        files[file] = text.replace(old, new, 1)
    if not args.check:
        for file, text in files.items():
            if file.read_text(encoding="utf-8") != text:
                file.write_text(text, encoding="utf-8", newline="\n")
    print("CatDesk pinned network policy verified")

if __name__ == "__main__":
    main()
