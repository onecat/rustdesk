# R9/R10 focused retrospective review — integrated into R11

Scope: R8 tag managed-1.5.3-R8 to R10 tag managed-1.5.3-R10; R9 API authentication and R10 Windows telemetry plus immediate callers and build/test configuration. Fixes apply only to R11/1026, based on prior R11 review commit dd6f099eea95e421e556d5e890919b30037d411e. Do not modify R8/R9/R10 tags, artifacts, release assets or Stable.

## Findings and corrections

| ID | Severity | Finding / correction |
|---|---|---|
| R9-01 | P2 | Sync uses its own current-thread runtime and audit runs on server runtime. Separate cached clients/pools, cap idle sockets and idle time; avoid cross-runtime pooled socket lifetime risk. |
| R9-02 | P2 | Actual auth rejection and sync wrapper could add cooldown/jitter twice; cached rejection could restart minimum delay. Compute once at response and return remaining cooldown; cap at 900s. |
| R9-03 | P2 | Concurrent rejection could replace a longer active cooldown. Preserve maximum expiry. |
| R9-04 | P2 | Audit had only per-event 429 retry. Scope shared rate cooldown to sync or individual conn/file/alarm endpoint; preserve global 401/403 authentication cooldown. Audit rate limit does not directly pause heartbeat. |
| R9-05 | P2 | SOCKS5 destination DNS was local. Use socks5h with configured proxy. Verified locked reqwest 0.12.28 source: Proxy::basic_auth sets URL auth and SOCKS uses raw_auth; preserve existing auth API. |
| R9-06 | P1 | Nonempty 2xx audit response could be decoded and logged; escaped credentials might bypass literal token check. Windows managed audit logs fixed description only, non-2xx status only; retain original retry/ack semantics. |
| R9-07 | P3 | Response size enforced during reading only. Reject known Content-Length above existing 256 KiB cap before reading; keep streaming bound. |
| R9-08 | P2 | Existing API tests not run by MSI pipeline. Add focused CI test gate. |
| R10-01 | P2 | Default interface library path could perform unnecessary route/socket discovery. Reuse R11 local-only IP Helper adapter and route reader. |
| R10-02 | P2 | Fallback could select inactive adapter. Filter operationally up adapters for R10 telemetry; preserve R11 full inventory, deterministic same-adapter IP/MAC selection and unknown null. |
| R10-03 | P3 | Uptime instantiated System; use native GetTickCount64 milliseconds / 1000. |
| R10-04 | P2 | Generic map extend could overwrite legacy fields if names overlap. Insert only absent keys; collision regression test. |
| R10-05 | P2 | Existing telemetry/version tests were not CI gates. Include them and test route priority, no cross-adapter MAC, empty/invalid addresses. |

No new dependency or endpoint, no new device identifiers, no remote-control/protocol change. Existing R9/R10 accepted constraints remain: compiled shared API token is extractable, not per-device authentication; audit is bounded best effort and may be dropped after retries/cooldown; no anonymous fallback or raw TCP proxy for managed paths. R10 public stable continues to run its original code until a newer build is explicitly promoted.

## AV / EDR review

R9 changes are HTTPS authentication, response limits, connection reuse, retry and log hygiene. R10 collection uses documented local read-only IP Helper, registry and SCM status APIs, native uptime and existing install detection; no additional shell processes, script execution, credential collection, active network probe, process injection, security setting changes or AV bypass in this scope. Original remote support software and enterprise inventory can still be flagged by policy/reputation/behavior. No assurance of clean scan from source. Scan final MSI and installed executable locally under representative enabled Defender/EDR policies, preserve provenance, consider trusted publisher code signing and vendor false-positive submission; do not upload credential-bearing installer to public scanners or disable protection.

## Recheck

Readback/diff confirmed six exact HTTPS paths, strict TLS and no redirect/anonymous fallback, isolated pools, scoped rate limits, bounded response, fixed Windows audit errors, two R10 telemetry append sites and one R11 asset append site, unchanged 15s/3s heartbeat, existing 60s telemetry cache, R11/1026, no dependency change in this review, no secret-cache save and explicit manual release gate. Four targeted test suites configured (3 API + 3 telemetry + 2 Windows version + 9 asset = 17 test functions). Source checks only; not executed Windows tests. External API references checked against reqwest v0.12.28 source and Windows API docs; exact Windows compilation still required.

Original R10 MSI successfully built and published in #69; original R11 run #70 and prior review #71 do not validate these corrections. This commit requests fresh test-only Windows build. Full Review remains pending compilation, unit/native tests, real proxy/TLS/HTTP status and production API integration, Windows regression and final binary AV/EDR validation. No Stable change or historical tag modification.

Source correction commits: ac700f2c, 3783315c, 5ef4f256, 57e3742c, 371f5ca3, 46c67642, e141760f, 263fe1a7.
