# Final current source checkpoint — Hoek 0.5.3

**Status: source milestone only, not a released or installable product.**
The working source has progressed toward the planned 2.0/3.0 concepts.
Numeric workspace 0.5.3 remains experimental. Do not equate this with
having shipped stable 1.0, 2.0 or 3.0, or with a validated daily driver.

## Exact current evidence

- Development commit: `301de7cda77791984168aaf86e051b4a3ed91758`
  (0.5.3 reliability, modal focus follow-up and final test-only stress checkpoint).
- CI: `52170323107`, Linux **417** / Windows **451** tests
  passing, Windows release-profile source compile-check. The source-only
  packaging refusal passed. No installer smoke, Setup, portable ZIP,
  artifact upload, release, actual native desktop lab, or qualifying AV scan.
- Reliability baseline `adfc58df9aad1fd9c8bcf78cdaedd4d48a105e8e`, CI
  `52169176249`, and modal-only follow-up `7e3e8907cba9147e224434569530eea0e864e17d`,
  CI `52169683320`, each passed 405 Linux/439 Windows tests. The final
  checkpoint adds three test files and a test-only module registration, no
  production logic or dependency change. All 12 added deterministic stress
  tests pass on both platforms: configuration finite widget/schema/roundtrip
  and lock cases, layout invariants under bounded operation sequences, and
  panel subset/order, DPI/threshold, signed translation and invalid geometry.
  The corrected fuzz assertions require the intended ordinary zero-byte
  cooperative lock sentinel without accepting extra files or config corruption.
- Independent future prototype QA `f2a3c474f7194a3fb4fb4ef68ebfd0df950336b4`,
  run `52163578606`, passed 117 pure tests and MSVC maintenance test-harness
  compile/link only. These tests overlap later integrated sources; they are
  **not** to be added to the current workspace counts.

## What this source milestone represents

| Area | Source work present, with tests/compile evidence only |
| --- | --- |
| Window management / 0.1.x | Scrollable columns/stacks, keyboard navigation, native virtual-desktop bridge with build preflight, geometry and recovery modeling. |
| Desktop UI / 0.2.x | Optional per-monitor panels, theme presets, application search grid and pins, scaling and explicit Hotkeys edit. No DWM/Explorer replacement. |
| Servicing safety / 0.3.x | Shared maintenance admission guard/record model, source-only packaging refusal, updater install refusal, strict manifest-v2 tests. **Coordinator/transaction/rollback not complete; installation remains disabled.** |
| Toward 2.0 / 0.4.x | Per-monitor layout preferences, named Widths editor, overview model/view/native source and read-only IPC protocols. No verified live overview provider/listener or endpoint enabled. |
| Toward 3.0 / 0.5.x | Fixed five built-in widget descriptors and paint bridge, explicit TOML + typed widget preferences editor, pure overview page assembly/test-only publisher, tri-state recovery evidence fixes. No general plugin loader or stable SDK. |
| Reliability / 0.5.3 | Cooperative config writer lock, primary AppBar readiness checks, verified launcher/hub lifecycle controls, stale desktop observation invalidation and modal focus fixes. |

Tests establish the specific deterministic cases and successful compilation.
They do not establish native UI responsiveness, real HWND restoration,
real IPC peer/ACL behavior, all Windows builds, end-to-end update safety or
absence of malware. The synthetic performance baseline is algorithm-only;
a real resource saving versus ordinary Windows has not been measured.

## Stop adding speculative versions: next gates

Keep the unconditional [source-only integration gates](INTEGRATION_GATES_0_3.md)
and [release/lab readiness matrix](LAB_READINESS.md). The next useful evidence
must come from an appropriate reviewed lab, not a higher version number:

1. Authorized disposable ordinary-user Windows 10 and 11 GUI lab with verified
   exact source/test artifact, normal protections and synthetic/test-owned
   windows. Follow the [daily-driver native acceptance](DAILY_DRIVER_ACCEPTANCE.md)
   and [safety acceptance](DAILY_DRIVER_SAFETY.md) criteria. No lab script
   has been executed in this source-only run.
2. Actual maintenance coordinator, same-user/session identity/ACL and durable
   transaction/rollback validation before setup/upgrade/uninstall becomes
   eligible. No automatic reactivation or direct/silent route bypass.
3. Independent exact artifact security review with active current Defender
   protections; previous published 0.1.1-alpha.1 Wacatac detection remains
   unresolved. Do not run quarantined or cached files, disable protection,
   change exclusions or infer clearance from CI. A genuine approved
   Authenticode identity or Ed25519 update trust cannot substitute for this.
4. Only after owner approval and documented acceptance, revisit package and
   release gates for the exact reviewed bytes. No new binaries have been
   published by these source milestones.

This checkpoint is a useful candidate for lab preparation, not a promise of
a release date or a recommendation to install anything on the user's PC.
