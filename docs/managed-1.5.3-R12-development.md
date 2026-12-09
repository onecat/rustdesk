# CatDesk 1.5.3-R12 / Build 1027 — candidate implementation

Baseline: R11 build #72 succeeded (Windows targeted tests, Rust/Flutter build and MSI). R11 was not promoted to Stable. R12 starts from 3ae354fbf6f7a3b7ad122de76e0d708418b9cc0e. Stable remains R10.

Scope: software inventory (SW-01–05), AST-09 freshness, dashboard UI-01/UI-02 deferred fixes, API V1.3. User clarified software collection should remain daily: no 10-minute force-scan interval. Startup delay 60s; usable complete or partial scan next after 24h; wholly failed scan retry 1h; explicit backend request only cached resend (24h success limit), never advance scan schedule. Failed upload retries cache, not scan. Retain original 15s/3s heartbeats, R11 hardware/dynamic collection cadence and auth protection. No new dependency, no production backend change.

Source readback: bounded read-only uninstall registry, loaded user hives only, no scripts, max 2048 items/1MiB payload, one collector and one async upload, strict acknowledgment, separate software 429 cooldown, timestamps independent of content change. UI 10s period unchanged; show/focus/restore/resume notifications coalesced and disk timestamp only resets for actual disk refresh. API V1.3 documents scope and null/partial semantics.

Verification: source checks completed; five focused CI suites configured (22 test functions across R9–R12). This commit triggers a test-only Windows MSI workflow. Windows compilation and test execution, actual software inventory coverage, UI regression, performance, Defender/enterprise EDR and production API V1.3 interoperability are NOT verified yet. No release approval or change to Stable. See CATDESK_API_V1.3.md and managed-pending-fixes.md.

Decisions/limitations: software registry coverage limited to machine and currently loaded ordinary user profiles; no Store/MSIX, portable apps, offline hives, updates/drivers or license keys. Partial observations never justify deletion; cached data and successful upload timestamps are distinct. A client-side hash is a change identifier, not an authentication credential. Backend must implement the new endpoint and optional heartbeat status handling before promotion.
