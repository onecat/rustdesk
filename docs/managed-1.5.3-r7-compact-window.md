# CatDesk 1.5.3-r7 / Build 1022

## Scope
- Retain the fixed Windows main-window policy. Start in compact overview mode at 860 × 550 logical pixels. After management authentication expand to 1000 × 660; manual, idle and Windows session locks restore the compact size. Fit both sizes to the active monitor work area using its DPI. Preserve the current position where possible; restore saved position on startup only. Serialize sizing requests and reapply the active mode after restoring a minimized window.
- Keep the four overview cards, typography and bottom check-update action. Reduce the dashboard outer padding from 16 to 12. Preserve scrolling for unusually constrained screens and long content.
- In remote connection, file transfer and terminal pages, use a full-width card with a shared 38-logical-pixel input and button height, 8-pixel gap and consistent input decoration/button styling. The buttons sit to the right of the input, with a vertical fallback only if the work area is too narrow. Remove repeated tool titles and explanatory text. Preserve native remote-ID autocomplete, peer list, menu actions, keyboard submission and launch handlers.
- No changes to Rust authentication, updater, service identities, independent remote windows, or production update manifest.

## Acceptance
- Build Windows x64 MSI and run the existing Dart analysis of all affected sources; confirm 1.5.3-r7/1022 metadata. Do not publish the test artifact.
- Validate ordinary startup at 860 × 550 and unlock at 1000 × 660; test manual/idle/session lock, minimizing during lock, restoring, rapid mode changes, reconnecting displays and 100/125/150 percent DPI.
- Confirm four complete overview cards at normal DPI with compact outer margins; scrolling remains available for constrained sizes and long OS strings.
- Verify remote ID/IP input, autocomplete, Enter, the connection button and dropdown; check recent/favorite/discovered peer operations. Verify file and terminal forms and busy/empty input states.
- Test light/dark themes, narrow work area fallback, management password, independent session window resizing and public footer update check. Stable stays on published Build 1016 pending approval.
