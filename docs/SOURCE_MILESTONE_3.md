# Working source milestone toward Hoek 3.0

Branch: experimental source development toward 3.0; numeric workspace
version **0.5.2**. This is not a released product, a stable API/SDK, a
production-ready desktop or an installer candidate. The earlier 0.3.0
source-only distribution gates remain unconditional.

## First fixed built-in widget slice

The intended first panel paint integration accepts **only the compiled-in
Hoek widget pack**, independently validated against the trusted built-in
module policy. It is not a general plugin or manifest loader.

- Five bounded, read-only widgets: real native workspace summary,
  managed-window count, controller health, local clock and battery status.
  Missing, invalid, stale or unverified manager facts are unavailable, not
  fabricated or revived from old values. Unknown battery/clock data is
  represented explicitly. No unsupported CPU/memory metrics are invented.
- Inputs are existing typed local panel observations. No additional polling
  timer, screen/text capture, remote query, arbitrary executable, DLL,
  network or filesystem plugin discovery. Only approved compiled-in
  descriptors receive capabilities. A manifest cannot grant its own trust.
- The panel bridge derives a bounded draw plan from the existing paint and
  resize events, preserving the hosted workspace pills, caption and date
  where their validated slots fit. Apps and Deactivate hit targets are
  reserved; widgets cannot overlap or commandeer them. DPI/geometry failure
  draws no unsafe widgets rather than guessing layout.
- Source-only native paint wiring may compile and pass pure model/bridge
  tests; it still needs real display, high-DPI, resizing, interaction,
  accessibility, performance and recovery testing. No new public plugin SDK,
  runtime IPC endpoint, third-party module installation or scripting is
  enabled. The pure overview page assembler and test-only snapshot publisher are
  separate source models; they validate exact snapshot/instance/revision
  behavior without starting a native IPC listener or exposing handles.
  They are evidence for future work, not permission to activate a server.

Do not infer a 3.0 stable release from this deliberately narrow slice.
The broader modularity roadmap still needs independently authenticated
runtime state, actual isolation and lifecycle checks, versioned interfaces,
accessibility, compatibility and benchmarks.

## 0.5.1 built-in preferences (TOML only)

The panel stays disabled by default. When an explicitly enabled bottom
panel is used in the future reviewed runtime, the optional
`[panel].widgets` list represents only the fixed built-in descriptors:

```toml
[panel]
enabled = true
edge = "bottom"
widgets = ["workspaces", "controller", "managed_count", "clock", "battery"]
```

Omitting `widgets` preserves the old default registry order. Reorder only
within existing groups (left: workspaces; center: managed_count/controller;
right: battery/clock), or omit descriptors. An empty list suppresses the
built-in strip including workspace pills; host Apps, Deactivate, focused
caption and date remain separate as available. Unknown IDs, duplicates
and cross-group ordering are rejected, not silently rearranged. The top
panel remains the previous legacy rendering path. In the 0.5.1 source slice custom selection is
TOML-only; it adds no GUI editor, plugin loader or live configuration
mutation. These are source capabilities, not permission to start an
unreviewed runtime.

## 0.5.2 source follow-up

Scope for this source increment: typed built-in widget configuration
editing and the corresponding limited modal UI, plus narrowly reviewed
safety/recovery corrections. Editing uses explicit Apply and the existing
atomic/conflict-preserving configuration path; it does not activate or
restart a session. No plugin loader, arbitrary executable, free-form
manifest trust, remote endpoint or live runtime mutation is part of the
widget editor. Record exact integrated tests and review outcome before
claiming this source slice works, and keep actual GUI/recovery lab tests
marked NOT RUN until separately authorized.

## Evidence and gate

The current development source remains under
[0.3.0 source-only integration gates](INTEGRATION_GATES_0_3.md). The previous
[2.0 source milestone](SOURCE_MILESTONE_2.md) describes the overview and IPC
development scope. Source CI runs only tests and release-profile compile
checking; the setup/portable packaging scripts, direct NSIS authoring,
installer smoke and release jobs are blocked. No signing key, external
service, updater launch or binary distribution is part of this milestone.
The earlier Defender detection still requires exact-artifact independent
review with normal protections.

Standard source checks:

```text
cargo test --workspace --locked
cargo check --workspace --all-targets --release --locked
```

Prior completed 0.4.1 source commit `40658cbc4b094c36d1712957b574eab1c152f94d`
passed 341 Linux and 370 Windows tests including Widths UI helper tests,
source-only guard checks and release-profile compile checking. This is a
baseline, not a 0.5.0 result. The 0.5.0 source commit `1740467aa6dc6dd7877d73c8f099aac058e35c70` passed
377 Linux and 406 Windows tests, including built-in widget bridge and
pure page/publisher tests, and source compile checking. The 0.5.1 source
commit `db5c5ae96a4e5c77dff171233aecaa06c6d5beab` passed 388 Linux/417
Windows tests, including the TOML widget preferences and their consumer.
The exact 0.5.2 source commit `9c3cadb64b1e60e0bf017339591ea5b24b0cf603`
passed 397 Linux and 429 Windows tests (CI 52167036682), including the typed
widget modal and eight recovery codec/evidence tests; release-profile source
compile checking passed. This is source evidence only: actual widget GUI,
native restoration, servicing and Defender review are not run or cleared. Native panel rendering and widget interaction must be tested
on ordinary-user disposable Windows 10 and Windows 11 desktops with real
multi-monitor/DPI/hotplug and restoration cases. Actual maintenance
coordinator/rollback, artifact provenance and Defender review remain
required before distribution. No installer is built or executed here.
