# CatDesk 1.5.3-R8 / Build 1023 — approved Stable release

Release approved by the user after testing Build 1022 (1.5.3-r7). The application source changes in this release are limited to version/build constants. Preserve the approved Build 1022 UI, fixed window modes, connection and authentication policies, service/installer identities, and existing update mechanism.

The release workflow builds the exact new version, validates the MSI metadata, source commit, SHA-256 and size, verifies the published Release assets against the built artifact, then promotes Stable at 100% rollout without mandatory installation. Prior immutable releases remain available. If the build or artifact checks fail, the Stable promotion step must not run. The uppercase R8 suffix is intentional. MSI revision: 30001023.

Release publication is conditional on the explicitly approved release commit or explicit manual dispatch with publish_release enabled; ordinary commits do not promote Stable.
