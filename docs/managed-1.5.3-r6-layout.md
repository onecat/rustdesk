# CatDesk 1.5.3-r6 / Build 1021

## Scope
- Keep the fixed 1000 × 660 logical-pixel Windows main window and screen-work-area fitting from Build 1020.
- Compact overview cards and shared header/footer. Remove the large update button, combine channel/version into Stable version, and put a text-only check-update action beside the running version in the persistent footer. The shared controller remains available without management authentication. Show "无需更新" when the current build is newer than Stable.
- Show six left navigation items only after management unlock; highlight current page, keep manual lock, ten-minute idle lock and Windows session lock. Narrow windows use an icon-only rail; content has its own scrolling.
- Reuse the native connection page, input/ID formatter, autocomplete, peer history/favorites/discovery, connection-type menus and peer actions. Scope presentation changes to the managed connection page; replace the unhappy-face empty state with neutral device-list text, and remove the redundant online status widget there.
- Restyle file transfer and terminal launch forms, LAN search/filter/device cards, and diagnostics. Keep existing connection, discovery, WOL, diagnostics and update mechanisms. The persistent footer owns the update entry inside the management shell; standalone diagnostics retains its update button.
- Preserve existing fixed and random password policy, MSI identities, backend names, update scheduling, verified artifact handling and production Stable channel.

## Acceptance
1. Analyze all modified Dart sources and compile Windows MSI. Verify embedded version/build.
2. At 100%/125%/150% DPI and 1024x768/1920x1080, check overview card boundaries, footer, long Windows edition, copy/rotate controls; normal work areas should fit all four cards. Constrained work areas retain scrolling.
3. Check management unlock, six pages, selected navigation, manual/automatic/session lock, repeated transitions and narrow work areas.
4. Confirm existing ID/IP connections, recent/favorite/discovered device list, autocomplete, file transfer, terminal, LAN direct operations and WOL.
5. Test update text action while locked and unlocked, busy state, offline/slow checks, real last-check timestamp, higher-than-Stable status, and no duplicated status bar.
6. Test light/dark theme; no regression in independent remote windows. Publish only after user acceptance.
