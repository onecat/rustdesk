# CatDesk 1.5.3-r3 / Build 1018

## Scope

- Brand the Windows managed main window and tray tooltip as CatDesk, keeping the RustDesk executable, Windows service, MSI upgrade identity, configuration paths, release tag naming, fixed-password material, management password, server endpoints and stable update URL unchanged.
- Keep four dashboard cards: remote access, device information, system status and runtime status. Put remote access first; use highlighted fields with copy/rotate controls for ID, random access password and the combined IPv4:21118 endpoint. Do not include a connection-explanation block or separate port row. Display the server status and version/build in the footer.
- Keep remote-control, file-transfer, terminal, LAN and diagnostic screens behind existing management-password verification. Use a compact management menu instead of the segmented tab bar; keep ten-minute auto-lock and session-lock behavior. The home update button opens the protected diagnostics page rather than bypassing its controls.
- Preserve existing icons and theme support. No new branding assets or installer identity migration in this candidate.

## Password policy

- On Windows CatDesk, enable native temporary and permanent password support and set temporary-password length to eight characters. Use the server's actual IPC-synchronized password; never generate a separate UI-only password.
- For ordinary ID connections (P2P or relay), do not accept permanent passwords, including the optional locked-screen/logon fallback. For the local TCP direct-access listener only, retain both native password types.
- Carry a trusted listener-origin flag through ConnectionMeta. Default is ordinary ID connection; only the dedicated direct-access listener sets the flag. Do not trust LoginRequest.username or the peer's IP for password-type authorization.
- Scope recent-session keys to the connection entry, including their existing temporary-password and 2FA cache semantics. Preserve native password hashing, replay protection, failure handling, and explicit separately authorized local/session operations; no change to 2FA or approval-token protocols.
- Existing native temporary-password rotation behavior is preserved. The fixed password is not displayed or copied by the dashboard. Keep MSI REMOTE_PASSWORD and ADMIN_PASSWORD compatibility.
- Important: TCP 21118 may be reachable from non-LAN networks if forwarded or exposed. Restrict its reachability to authorized networks using the existing firewall/network policy. This candidate changes which passwords are accepted, not who can reach the listener.

## Test plan

1. Build Windows x64 MSI and verify version/build metadata; do not publish until approved.
2. Verify clean installation and upgrade from the published 1016 and candidate 1017; fixed password, service, settings and MSI identity must survive.
3. Test ID P2P and forced Relay with correct/current temporary password (allow), fixed password (deny) and incorrect password (deny). Repeat while locked or logged out. Verify ID client cannot opt into the IP policy by changing its login username.
4. Test actual IP:21118 connection with both fixed and temporary passwords, and incorrect password (deny); test desktop, file transfer and terminal. Verify credential and 2FA session reuse across different connection origins does not occur.
5. Check visible eight-character password, rotate, copy, automatic refresh after successful login and no placeholder copying. Test admin unlock, compact menu, ten-minute lock and session lock.
6. Verify re-opening via desktop shortcut, tray, URI and --connect reaches the existing CatDesk main window. Test remote session taskbar and tray functionality unchanged.
7. Verify four cards, single-column fallback, combined IP:port field, no connection-explanation text, narrow window layout, dark theme, resource values and offline state.
8. Re-test the Build 1017 manual update check fix and confirm Stable remains on Build 1016 until explicit approval.

The candidate is not a production release. CI compilation and actual Windows acceptance are separate gates.
