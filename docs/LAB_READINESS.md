# Release and lab readiness (consolidated evidence, not execution instructions)

Hoek remains **source-only**. The development source now contains experimental
work toward 3.0, not a released 1.0/2.0/3.0 desktop. The unconditional
[0.3.0 distribution gate](INTEGRATION_GATES_0_3.md) remains in force: no new
Setup, portable package, installer smoke, release or binary upload. Do not
remove it to obtain a test artifact, run archived/quarantined builds, or
weaken Defender. The historical [release reference](RELEASES.md) and
[validation plan](VALIDATION.md) are not instructions to execute the current
source branch.

## Evidence already available

| Evidence | Status and limitation |
| --- | --- |
| 0.1.1-alpha.1 public Setup | Defender reported `Trojan:Script/Wacatac.C!ml`, SHA-256 `b79bbe3ccdb99b63a172150e14573ff88c35994fdaade122a419c6a4a42e3595`. Source/payload comparison establishes provenance, not safety. No completed Microsoft adjudication or clearance. |
| 0.1.3/0.1.4 candidate builds | Publication blocked pending exact independent review. Attempted hosted Windows Defender preflight was unsuitable (exclusions and/or inactive real-time protection); no qualifying scan of the candidate. A green build is not antivirus evidence. |
| 0.2.x older setup fixtures | Routine Windows CI compiled and exercised limited installer recovery smoke on hosted runners, including rejection of unsafe replacement/removal. This was not an ordinary-user Win10/11 desktop, multi-session lock/rollback, or clean AV sign-off. |
| 0.3.0 source-only | Exact `492e4281222735a3eeebba4e9550799abcbb9802`, CI 52162505240, 255 Linux/269 Windows tests. Source blocker and actual inert updater-refusal tests passed; no new package. |
| 0.4.x experimental 2.x sources | 0.4.0 exact `aaf6321ba51e2fcfb7d3eaa270d44517743b9e34`, CI 52163856761, 341/369; 0.4.1 Widths `40658cbc4b094c36d1712957b574eab1c152f94d`, CI 52164960358, 341/370. Pure model/helpers and source compile checked, not live overview or IPC. |
| 0.5.0 experimental 3.x sources | Exact `1740467aa6dc6dd7877d73c8f099aac058e35c70`, CI 52165470633, 377 Linux/406 Windows tests, fixed-widget paint source and pure page/publisher tests. No real panel rendering or endpoint exercised. |
| 0.5.1 source preferences | Exact `db5c5ae96a4e5c77dff171233aecaa06c6d5beab`, CI 52166207592, 388 Linux/417 Windows tests, including built-in widget configuration/consumer geometry. Release-profile source compile check passed. No installer, native GUI or AV result. |
| 0.5.2 typed widgets/recovery source | Exact `9c3cadb64b1e60e0bf017339591ea5b24b0cf603`, CI 52167036682, 397 Linux/429 Windows tests. Typed editor/modal helper and recovery codec/evidence tests pass, including ambiguous/unknown observations retained; release-profile source compile-check passed. No actual GUI or native restoration/AV result. |
| 0.5.3 final reliability and stress source | Exact `301de7cda77791984168aaf86e051b4a3ed91758`, CI 52170323107, 417 Linux/451 Windows tests and release-profile source check. All 12 added test-only stress fixtures pass, no production changes from modal-green predecessor. See [final source evidence](FINAL_SOURCE_CHECKPOINT.md). No native GUI, servicing lab or AV result. |
| Separate future models | Prototype branch exact `f2a3c474f7194a3fb4fb4ef68ebfd0df950336b4`, CI 52163578606, 117 pure tests and MSVC maintenance harness compile/link only. Native lock lab fixtures were not executed. |

The only numerical [performance baseline](PERFORMANCE_BASELINE.md) is a
synthetic pure geometry microbenchmark. It is not Windows resource usage,
native GUI latency or a ThinkPad battery/power result.

## Minimum future acceptance matrix

The detailed native desktop/keyboard/AppBar/recovery protocol is in
[DAILY_DRIVER_ACCEPTANCE.md](DAILY_DRIVER_ACCEPTANCE.md); the detailed
maintenance/update/ACL/abandoned-operation safety criteria are in
[DAILY_DRIVER_SAFETY.md](DAILY_DRIVER_SAFETY.md). Their lab fixtures remain
unexecuted on this source-only branch. Use those exact case definitions with
[compatibility](COMPATIBILITY.md),
[native desktop limitations](NATIVE_DESKTOPS.md) and the
[maintenance/servicing design](INTEGRATION_GATES_0_3.md).
This matrix consolidates **required evidence**, not permission to run tests.
For a local source-built candidate (not a package), see the separate
[manual VM lab evidence route](LOCAL_TEST_CANDIDATE.md). It retains the
independent review and security prerequisites; package preflight is unchanged.

| Gate | Pass condition | Status |
| --- | --- | --- |
| Source and dependency identity | Exact commit, lock, verified toolchain and dependency provenance; source checks pass without packaging. No runtime path bypasses the intended fail-closed checks. | Source evidence available; independent final review still required. |
| Controlled Windows GUI lab | Disposable ordinary-user validated Win10 x64 and Win11 x64 snapshots (not hosted Server CI or the user's PC), synthetic/test-owned windows. Verified normal activation and Deactivate/Recover, native virtual desktops, hotkey reservation/conflicts, DPI/negative coordinates/hotplug, AppBar/taskbar/wallpaper restoration, pinned/overview/widgets and actual app compatibility. Record recoverable visible state before/after. | NOT RUN. |
| Runtime maintenance/IPC | Verified SID/session/local path/ACL/file identity, cooperative locks and durable records, stale/ambiguous state denies mutation. Correct normal exit/abandon recovery; actual scoped peer identity and bounded transport if IPC is eventually enabled. No hidden or remote service. | NOT RUN; source-only/prototype checks are not native proof. |
| Safe servicing and rollback | Independently verified staged coordinator, actual installer child and transaction progress, all direct/silent/unprepared/refused routes, ordinary-user fresh/update/uninstall cases and injected crash/failure with exact rollback. Preserve config/trust/profile/owned shortcuts and unresolved journals; no auto-reactivation/reboot replacement. | NOT IMPLEMENTED/NOT RUN. Do not enable NSIS/MSI/WinGet. |
| Exact artifact security | Independently reconstruct/review proposed payload/installer provenance and exact post-build SHA-256(s). On a separate trusted VM verify active current Defender protections and normal policies, no relevant exclusions, record actual definitions/date and exact scan outcomes. Check embedded/extracted payload as well as wrapper. Any detection, no qualifying scanner or ambiguity blocks execution/distribution. | BLOCKED: prior detection unresolved; no qualifying exact scan. |
| Release identity and update trust | Independently trusted owner-approved Ed25519 public key; exact signed version/artifact metadata and payload; actual installed identity and completed maintenance verified before updater launch. Genuine approved publisher/certificate if Authenticode is chosen, protected signing credentials and post-signing hashes. Signatures never replace AV or lab evidence. | NOT ENABLED; no keys/cert purchases or submissions assumed. |
| Final publication | Owner approves specific version and exact reviewed bytes after all applicable gates, protected environment records documented matching reviewed SHA pair. No earlier release overwrites; no staging artifacts uploaded while current source gate is closed. | BLOCKED. |

Use the [MSI v2 design](PACKAGING_V2.md) only after real coordinator and
rollback evidence; replacing the packaging format does not resolve a
malware finding. An independent exact-sample submission to
[Microsoft Security Intelligence](https://www.microsoft.com/en-us/wdsi/filesubmission)
requires the owner's permission and a verified exact sample; do not infer
a false positive from an ML detection name or a source audit. Await actual
analyst/updated-definition recheck where applicable. No user-private
information, credentials, signing keys or proprietary logs belong in a
submission.

## Evidence record for each authorized lab case

- Commit SHA, exact test-owned artifact SHA(s), compiler/lock and build log
  reference; if no artifact was reviewed, mark **BLOCKED**.
- Win10/Win11 edition/build/revision, ordinary-user non-elevated test
  context, VM/snapshot identifier, screen topology/DPI and relevant
  configuration (redact secrets), Defender version/definitions/protection
  status and scan decision where applicable.
- Case ID, expected outcome, observable before/after result, bounded
  timeouts/failure and actual restoration/rollback proof. An exit code alone
  is not proof of a restored desktop or package.
- Result `PASS / FAIL / BLOCKED / NOT RUN`, evidence/log reference, date,
  reviewer and any independently approved follow-up. Capture only
  synthetic/test-owned windows, no personal content or secret values.
  Stop at the first unexplained safety failure; do not clear a journal or
  alter security settings to force a pass.

The next useful deliverable is **lab readiness and actual authorized
evidence**, not additional release numbers. Until a suitable Windows lab
and reviewed artifact are available, report these gates as blocked or not
run. Keep all source-only restrictions in place.
