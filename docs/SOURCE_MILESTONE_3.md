# Working source milestone toward Hoek 3.0

Branch: experimental source development toward 3.0; numeric workspace
version **0.5.0**. This is not a released product, a stable API/SDK, a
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
baseline, not a 0.5.0 result. Record the exact 0.5.0 commit and CI results
separately from prior prototype test counts. Native panel rendering and widget interaction must be tested
on ordinary-user disposable Windows 10 and Windows 11 desktops with real
multi-monitor/DPI/hotplug and restoration cases. Actual maintenance
coordinator/rollback, artifact provenance and Defender review remain
required before distribution. No installer is built or executed here.
