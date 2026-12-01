# CatDesk 1.5.3-r4 / Build 1019

## Scope

- Base: tested CI build 1.5.3-r3 / Build 1018.
- Retain remote access, device information, system status and runtime status cards; use compact theme-aware surfaces, padding, typography and metrics. Preserve IPv4:21118 and the actual random password with copy/rotate actions. Remove duplicate version/build and copy actions. Separate Windows edition from release/build suffix while preserving the original edition.
- Keep management unlock and protected navigation. The public update-check button does not ask for the CatDesk management password or open diagnostics. Both pages share one update-state controller and one pending manual request. Display available version, actual result and last check. Keep the existing native automatic update pipeline, SHA-256 verification, rollout, active-session install deferral and Windows elevation rules unchanged.
- Query actual Windows service-running state and the configured LAN discovery option. Unknown or unavailable states must not be reported as healthy. No authentication-policy, service-name, installer-identity, tray, or configuration-path changes.
- Retain second-resolution state compatibility; add millisecond precision and a process-local UI state cache if the shared state file cannot be written. The running binary's metadata overrides a previous build's stale metadata for display only. No changes to trusted update inputs.

## Acceptance checks

1. Windows x64 MSI builds with version 1.5.3-r4 / Build 1019; no release publication.
2. Ordinary user can check updates without management unlock, remains on the overview, sees progress and actual result/time; repeated clicks during a pending request are disabled. Test offline and slow connections, checks immediately after startup, and rapid consecutive checks.
3. Protected diagnostics and overview share the same state and pending request. Switching pages, locking or closing the window does not cause stale-widget callbacks.
4. Verify non-admin and admin installs, including read-only ProgramData state directory; native check must not report a fake success when manifest fetch fails. Local fallback display is process-scoped; persistence still depends on directory permissions.
5. Verify service running/stopped status and LAN discovery status. Check compact layout at normal DPI, 1024x768, narrow widths, and dark theme; avoid clipping the ID, password or endpoint.
6. Regression: management unlock, 10-minute auto-lock, Windows session lock, ID temporary-password authentication, IP direct fixed/temporary authentication, LAN discovery, upgrade path from published Build 1016 and test Build 1018, update verification and active-session deferral.
7. Do not publish until actual Windows acceptance; stable manifest stays on Build 1016.
