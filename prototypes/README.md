# Isolated future-model QA, not Hoek runtime

This branch is source-only future research. These standalone Rust modules and
the MSI inventory prototype are **not linked into the active window manager**,
not installer build inputs, not production release artifacts, and not a
claim that the corresponding native behavior is implemented or safe.

The `qa-prototypes.yml` workflow runs only on `prototypes/**` pushes. It uses
Ubuntu 24.04, read-only repository permission, official actions/checkout
v4.2.2 (pinned commit
[11bd71901bbe5b1630ceea73d27597364c9af683](https://github.com/actions/checkout/commit/11bd71901bbe5b1630ceea73d27597364c9af683)),
with credentials persistence and submodules disabled. The Rust compiler is
pinned to 1.100.1, the previously verified 0.1.6 QA toolchain version.
On Linux each named standalone test target is compiled with `rustc --edition=2021 --test`
in a temporary directory, and its pure test binary is executed. The maintenance
harness exercises the policy and journal record model on Linux; the Windows
runner only compiles and links the same test target, without executing any of
its tests. The native lock fixtures require a verified ordinary disposable
Windows GUI account and are not run here.
The overview/IPC harness compiles the model, view, protocol, frame and pure
read-only dispatcher together without linking the native panel or core crate.
The widget harness compiles the schema and built-in data-only widget model.
Each underlying model's tests are counted only once. No actual pipe, runtime
listener, widget discovery, DLL, UI or desktop access is exercised.
The Python inventory tests use only the standard library. No application
code is executed against Windows; no installer or package is built and no
artifacts or releases are published. The schema-2 manifest test uses the
existing pinned workspace dependency lock (including ed25519-dalek/sha2 and
existing transitive dependencies); Cargo may obtain those exact locked crates
from their existing sources. No new dependency versions are introduced. A
prototype-only `hoek-update` lib target points at the pure parser and turns
automatic binaries off; the production updater is not built/run in this job,
and this manifest change must not be merged into a production branch. On this branch ordinary packaging CI is intentionally
skipped; retain its normal protection on actual development/release
branches and do not merge the branch-only skip change as a release policy.

## Scope of the checks

- `standalone/maintenance_policy.rs` and `maintenance_lock.rs`:
  maintenance coordination state transitions and bounded record codec; Linux
  pure tests only. Windows native helper FFI is compiled/linked but not run.
  No maintenance lease is wired into runtime, MSI, or NSIS servicing. No
  live interprocess lock ownership, nested transaction or rollback proof.
- `standalone/module_manifest.rs`: pure manifest metadata validation; no
  dynamic loading, sandbox or installed module.
- `standalone/protocol_model.rs`: pure version/role/response and state
  validation; no process transport, OS authentication or actual permissions.
- `standalone/wire_frame.rs`: pure framing rules; no live IPC transport.
- `standalone/read_only_ipc.rs`: pure one-shot status/overview dispatcher
  using exact supplied immutable snapshots; no native pipe, listener, OS
  authentication, production command dispatch or window capture.
- `standalone/widget_renderer.rs`: built-in data-only widget model and schema
  authorization/geometry checks. No plugin loader, native rendering or external
  packages.
- `standalone/overview_model.rs`: pure overview geometry/selection model;
  no UI, accessibility interaction, capture, or HWND manipulation.
- `standalone/overview_view.rs` and `overview_harness.rs`: pure overview view
  geometry, hit targets and selection against the exact standalone model; no
  native renderer, screenshots, window capture, input hooks or desktop changes.
- `standalone/manifest_v2.rs`: pure canonical signed-manifest parser and
  verifier, artifact metadata/version binding and payload hash checks; no
  credentials, downloads, signing private key, installed metadata probe or
  installer execution. The tests use public verification material only.
- [MSI inventory prototype](../installer/msi-prototype/README.md): pure
  source inventory only, no MSI/WiX executable.

No new third-party Rust/Python dependency versions or copied project code are
introduced by this test harness. The schema-2 parser uses the updater's
already-locked Ed25519 verification and SHA-256 crates; see the existing
crate lock and dependency license notices. The Rust toolchain is obtained through
official rustup; see [Rust license](https://www.rust-lang.org/policies/licenses)
and [checkout MIT license](https://github.com/actions/checkout/blob/v4.2.2/LICENSE).
The workflow references these tools and does not redistribute them. The
existing project dependency notices still apply to the unchanged base.
WiX, MSI, signing and update provenance remain subject to the separate
[packaging v2 design](../docs/PACKAGING_V2.md) and exact release-security gate.

Pure unit test results are useful evidence for subsequent development,
not Windows 10/11 live acceptance, native rollback, multi-session lock
proof, performance, Defender clearance, or release approval.
