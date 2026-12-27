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
Each named standalone test target is compiled with `rustc --edition=2021 --test`
in a temporary output directory and its pure test binary is executed.
The overview harness compiles the model and view together, without linking the
native panel or core crate.
The Python inventory tests use only the standard library. No application
code is executed against Windows, no installer or package is built, no
dependency graph is fetched for these models, and no artifacts or releases
are published. On this branch ordinary packaging CI is intentionally
skipped; retain its normal protection on actual development/release
branches and do not merge the branch-only skip change as a release policy.

## Scope of the checks

- `standalone/maintenance_policy.rs`: pure maintenance coordination state
  transitions; no runtime lock ownership, MSI execute sequence or rollback
  implementation.
- `standalone/module_manifest.rs`: pure manifest metadata validation; no
  dynamic loading, sandbox or installed module.
- `standalone/protocol_model.rs`: pure version/role/response and state
  validation; no process transport, OS authentication or actual permissions.
- `standalone/wire_frame.rs`: pure framing rules; no live IPC transport.
- `standalone/overview_model.rs`: pure overview geometry/selection model;
  no UI, accessibility interaction, capture, or HWND manipulation.
- `standalone/overview_view.rs` and `overview_harness.rs`: pure overview view
  geometry, hit targets and selection against the exact standalone model; no
  native renderer, screenshots, window capture, input hooks or desktop changes.
- [MSI inventory prototype](../installer/msi-prototype/README.md): pure
  source inventory only, no MSI/WiX executable.

No new third-party Rust/Python dependencies or copied project code are
introduced by this test harness. The Rust toolchain is obtained through
official rustup; see [Rust license](https://www.rust-lang.org/policies/licenses)
and [checkout MIT license](https://github.com/actions/checkout/blob/v4.2.2/LICENSE).
The workflow references these tools and does not redistribute them. The
existing project dependency notices still apply to the unchanged base.
WiX, MSI, signing and update provenance remain subject to the separate
[packaging v2 design](../docs/PACKAGING_V2.md) and exact release-security gate.

Pure unit test results are useful evidence for subsequent development,
not Windows 10/11 live acceptance, native rollback, multi-session lock
proof, performance, Defender clearance, or release approval.
