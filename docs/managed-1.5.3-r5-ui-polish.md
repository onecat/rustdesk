# CatDesk 1.5.3-r5 / Build 1020

## Scope
- Fix the Windows main application window at 1000 × 660 logical pixels. On startup, fit it into the selected monitor's work area (including DPI scaling); preserve valid prior location but not previous width, height, or maximized state. Disable native resizing and maximizing, custom resize handles, and the main title-bar maximize button/double-click. Retain minimize and close. On compatible native Windows title bars the maximize control may be disabled rather than removed.
- Do not apply fixed-size policy to independent remote desktop, terminal, file-transfer, camera, connection manager, or installer windows. Protected settings/management pages remain accessible inside the fixed main window.
- Remove the redundant home-page refresh-status button. Existing periodic refresh, resume refresh, password refresh, and copying remain unchanged.
- Use one compact, right-aligned filled blue update-check button (144 × 38 logical pixels), with disabled busy state and progress indicator. Preserve ordinary-user access, actual update result/timestamp, and the shared diagnostic controller.
- Rename home-page latest-version label to Stable version. Do not alter the native update mechanism or authentication policy.

## Verification
- Windows x64 MSI build and Flutter analysis including all edited window/UI files.
- Test 1024 × 768 and 1920 × 1080 displays at 100%, 125%, and 150% DPI; verify initial placement, restore after prior maximized state, disconnected monitor, title bar, dragging/resizing, maximize via title bar/keyboard, minimize/restore, and visibility of cards or scroll on constrained screens.
- Test opening management settings/diagnostics and independent remote session windows; ensure remote session resizing/maximizing is unaffected.
- Test update button as ordinary user: no password or navigation, disabled while pending, correct Stable version/result/time. Verify automatic runtime/IP/system refresh, password copy/rotate, ID/IP authentication remain unchanged.
- Keep production Stable on the existing published build until approval.
