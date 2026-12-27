# Working source milestone toward Hoek 2.0

Branch: `dev/v2.0-source`; numeric workspace version: **0.4.0 (experimental)**.
This is development source toward the 2.0 roadmap, not a released 1.0, 2.0
or 3.0 product, not an installer candidate and not a production-ready desktop.

## Scope

- Per-monitor layout preferences and preset resolution: explicit defaults,
  stable monitor identity (not a volatile display ordinal), per-monitor
  layout and width settings, and explicit configuration edits. Unknown or
  ambiguous monitor identity is not a verified match. Preserve user choices;
  applying a configuration does not silently change a running session.
  The source wiring, geometry and migration tests must agree before a
  runtime compatibility claim. Earlier Phase A panels preserve the native
  taskbar when the multi-monitor configuration requires it.
- Overview: pure model/view and native renderer/window source, plus planned
  hub entry. Compile/test evidence is not a live overview. A verified
  runtime snapshot/provider, native focus and actual desktop behavior must
  be established separately; do not present synthetic or missing window
  data as a real overview.
- Read-only IPC: pure frame/protocol/dispatch validation and native named
  pipe helper source compile/test only. The native module is not a
  production listener or endpoint while runtime integration is dormant.
  No public service, remote control, window-content capture or arbitrary
  command interface is enabled by these prototypes.
- The module/schema and future renderer/widget work toward 3.0 remains
  separate prototype evidence unless explicitly integrated into another
  source milestone. No stable plugin ABI, installer, update or compatibility
  promise follows from those tests.

The last completed 0.3.0 source-only commit
`492e4281222735a3eeebba4e9550799abcbb9802` passed 255 Linux and 269 Windows
tests and a release-profile source compile check. Offline updater refusal
and package-blocker fixtures passed. That is a prior source baseline, **not**
a test result for this 0.4.0 milestone. Record exact 0.4.0 CI separately.

## Inherited distribution gate

The unconditional [0.3.0 source-only gates](INTEGRATION_GATES_0_3.md)
remain in effect in this branch, including their diagnostic wording.
The normal source workflow compiles and tests, but setup, portable ZIP,
installer smoke and release creation are blocked before producing any
package or executing an installer. The existing updater's install path
refuses without an authenticated maintenance coordinator; no new signed
update transport, MSI/WinGet or release is enabled. No bypass or alternative
packaging path.

Source validation on supported development environments:

```text
cargo test --workspace --locked
cargo check --workspace --all-targets --release --locked
```

No actual desktop activation, installer execution or published binary is
required by these checks.

## Still required

Actual disposable ordinary-user Windows 10 and 11 GUI/monitor/DPI/hotplug
acceptance, native virtual desktops and restoration, real IPC peer and
session identity/ACL tests, complete verified maintenance/rollback,
measured real desktop performance, exact artifact provenance and independent
Defender review with normal protections. The previous quarantine is not
resolved merely by source or unit-test progress. No stable release or
binary distribution until the independent gates are met and the owner
authorizes the release.
