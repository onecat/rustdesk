# R11 focused change review

Scope: diff against R10 development head `f5981985a11cadc57f04907a1e4dc14d628ebc14`; only R11 asset collector, direct sysinfo integration, Windows features, CI and API/feature documentation. Stable remains R10 / 1025. No feature extension, no remote transport/authentication changes.

## Findings and corrections

| Priority | Finding | Correction |
|---|---|---|
| P1 | A stuck static WMI provider blocked subsequent dynamic inventory refresh; a failed worker could wait a full 24h before retry | Independent static/dynamic workers, each at most one in flight; poll only finished handles. Partial or failed attempts back off 1h/10min; forced refresh cannot bypass failure cooldown. Preserve previous snapshot if worker produces no result; explicit unknown on returned partial observation. |
| P1 | WMI treated temporary Next timeout as terminal failure and allowed one slow class to consume remaining shared budget | Correct WBEM_S_FALSE/WBEM_S_TIMEDOUT handling, per-class 8s/shared 60s enumeration budget, bounded Next waits, explicit proxy security. Native calls are not forcibly cancellable; a stuck group cannot spawn additional workers. |
| P1 | General disk discovery could query nonfixed media before filtering; inaccessible disks could look empty | GetLogicalDrives/GetDriveTypeW before GetDiskFreeSpaceExW, only fixed drive letters, null on failure, quotas documented. |
| P1 | Additional default gateway discovery library behavior could introduce redundant network/probe work | R11 uses local GetAdaptersAddresses/GetBestRoute instead, with 1 MiB allocation limit, 3 retries, bounds/alignment/record count validation, no additional active probes. R10 legacy behavior unchanged. |
| P2 | Windows activation classification could count an add-on SKU or treat incomplete statuses as unlicensed | Only base Windows license status, no key returned; unknown stays null. |
| P2 | Pending asset snapshot could cause repeated large ID_NOT_FOUND uploads every sync tick | Keep asset pending and apply existing 120s retry throttle only when new assets are pending. Original nonasset retry behavior unchanged. |
| P2 | Nonobject append could panic; placeholders/control characters and unbounded adapter results needed defensive handling | Guard target object, normalize/bound text, validate network buffer and array lengths; explicit null for failed/oversize results. |
| P2 | Existing workflow did not execute the new tests | Windows MSI workflow now gates packaging on targeted managed_assets::tests (nine tests, including local volume, IP Helper and WMI smoke test). |

Commits: `a65fb81d`, `49d4d5a1`, `aef90034`, `440761e6`, `eed6dfb5`, `26abf524`, `a34476e4`, `7743ad03`, `a6d14729`.

## AV/EDR compatibility

The new collector makes fixed, local, read-only WMI SELECT queries, reads limited registry keys, and calls supported local disk/network inventory APIs. No PowerShell/CMD/WMIC, Win32_Product, process creation/injection, WMI method execution or event persistence, credential retrieval, security-setting changes or additional active network probe. Existing R9/R10 restricted HTTPS Bearer API is unchanged. Legitimate read-only inventory and remote-support software can still be flagged by policy/behavior/reputation; source review cannot establish a clean scan. Do not disable AV, add blanket exclusions, obfuscate the binary or bypass controls. Validate the exact final MSI and installed binary with enabled/current Defender and enterprise AV/EDR under representative policies; use consistent trusted code signing and vendor false-positive submission if needed. No third-party upload of credential-bearing artifacts as part of this review.

References:
- https://learn.microsoft.com/en-us/windows/win32/wmisdk/example--getting-wmi-data-from-the-local-computer
- https://learn.microsoft.com/en-us/windows/win32/api/wbemcli/nf-wbemcli-ienumwbemclassobject-next
- https://learn.microsoft.com/previous-versions/windows/desktop/sppwmi/softwarelicensingproduct
- https://learn.microsoft.com/en-us/defender-endpoint/defender-endpoint-false-positives-negatives

## Recheck status

Remote readback confirmed original eight-file change scope before adding this review record; source version/build unchanged (R11/1026), asset payload appended exactly once to sysinfo and never to heartbeat, original heartbeat intervals and managed HTTPS destination restrictions retained, no new dependencies or secret exposure, R10 one-off promotion removed and explicit manual release gate preserved. Nine test functions are present and targeted Windows test gate is configured. These are source checks, not executed tests.

Original run #70 targets the superseded source and was still installing vcpkg dependencies during review. The final review commit requests a new test-only Windows build. Windows compilation, targeted tests, MSI, exact artifact AV scan, production API V1.2 interoperability and Windows 10/11/Server regression remain unverified until actual results are available. No claim of final Review pass or Stable release.

Known limitations: native provider calls can stall; at most one worker per group is retained. Windows crate binding signatures checked against available documentation, but exact locked-version compile is the definitive gate. Default gateway reports IPv4 only, not IPv6; volume query reports fixed drive letters and caller-visible quota-limited capacities; backend must preserve last-known values on null. Performance/AV impact needs measurement.