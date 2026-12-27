# Hoek: 1.0 daily-driver safety acceptance

**Status: not passed.** Reviewed the development branch `dev/v3.0-source`
(workspace 0.5.0), including README `e70c7ce3`, ARCHITECTURE `1b928cb8`,
maintenance preflight `7c210515`, updater `df945a7a`, recovery journal
`b091b234`, and test-only IPC `fea42699`. The corrective recovery proposal is
a separate 0.5.2 source change. No installer or native process was started in
this review. CI is implementation evidence, not native desktop acceptance.

This checklist complements, rather than replaces, [desktop validation](VALIDATION.md),
[0.3.0 distribution gates](INTEGRATION_GATES_0_3.md),
[IPC design](IPC_READONLY.md), [packaging design](PACKAGING_V2.md) and
[release incident review](RELEASES.md). A lab run requires a separately approved
exact build, ordinary-user disposable Windows 10 and 11 desktops and normal
current Defender protections. Do not execute previously quarantined artifacts,
disable protection, or bypass the source-only build gate. Test fixtures can be
inert and separately reviewed before native mutation is allowed.

## P0: a restore-safe desktop, then installable artifacts

### 1. Window recovery proof (block daily use)

The recovery journal records only an intended owned mutation, keyed by HWND,
process creation identity and a per-window lifetime marker. Preserve this
identity and write-before-mutate discipline. The 0.5.0 emergency path derived
release from `matches_frame` (which can fall back to raw window bounds) and
missing DWM corner/cloak evidence. Unknown must not be interpreted as unowned.
Use the separate exact-evidence patch, independently review its integration,
and ensure ordinary Deactivate has equally conservative failure semantics.
Raw border-inclusive fallback may remain for ordinary layout, not recovery proof.

| Required case | Pass criterion |
| --- | --- |
| Missing/corrupt, locked, over-cap or unreadable recovery record; failed atomic journal write | No new unmanaged native mutation; existing record preserved. No destructive reset. |
| HWND recycled in same PID, PID reused, inaccessible identity | Known-stale claim retired without touching replacement; unknown kept pending. |
| DWM exact frame, cloak, normal placement or recorded corner query fails (also between observation and write) | No speculative restore or release; durable pending, visible reason, retry possible. Do not compare raw outer bounds with recorded visible frame. |
| User maximizes/moves/changes corner; known exact current state differs | Preserve confirmed user change; restore only still-owned independent property. |
| Minimized/hidden/cloaked after crash, or same-window manual restore then re-minimize | Keep ambiguous, do not unminimize/uncloak or switch desktop. User may restore normally and explicitly retry; closing normally makes identity stale. |
| Failure at each journal-commit / native request / acknowledgement boundary | A request success is not completion. Subsequent recover must not touch unrelated windows; incomplete operations remain pending. Acknowledged restoration or known identity loss may retire. Repeat recovery is safe. |

Fault-inject each failed observation and storage result at pure and native test
seams. Compare before/after geometry, show state, corner, desktop membership
and journal evidence. Record whether restoration was observed or left pending.
Non-atomic Win32 observations cannot prove immunity to all concurrent changes:
recheck owner and exact evidence immediately before each distinct write. This
is a cooperating-window-manager safety boundary, not a claim against arbitrary
same-user malicious code. No unattended crash recovery that guesses ownership.

### 2. Maintenance coordination and install rollback (block distribution)

`hoek-maintenance/src/lib.rs` currently admits only positively proven clean
absence, and explicitly says preflight is **not a lifetime lease**. It rejects
even a well-formed Idle record until exact installation identity/coordinator
exists. That refusal is correct for source-only; it is not servicing support.

Implement one cooperating per-user, cross-session lease covering admission,
deactivation, recovery, prepared servicing, actual verified installer child,
postconditions, rollback and explicit orphan repair. A session mutex or
one-time check is insufficient. Verify exact canonical installation identity
and profile, process creation and session, live owner, file identities,
recovery status and phase. A known busy owner or unverified marker denies.
Every mutating route must cooperate; prevent new activation while maintenance
is active. Deactivation of a running owned instance must remain able to unwind.
No service, elevation, process-name killing, forced reboot, or manual marker
deletion is acceptable.

**Pass criteria before any package is distributed:** simultaneously attempt
Startup, hub Activate, direct WM/panel, CLI recover and servicing from two
sessions of the same account. At most one compatible authority proceeds.
Test registered-path mismatch, reparse/remote root, stale lease, inaccessible
owner, timeout, cancellation, crash at every durable phase, corrupt record
and orphan child. Direct/silent setup, ARP uninstall, repair and rollback
cannot bypass the same preconditions. Exact uninstaller child completion,
not wrapper exit, is required. Compare complete old/new package inventory,
registration, one owned Hub shortcut, user's autostart choice, config and
update trust (byte-for-byte). Any pending window/taskbar/wallpaper recovery
blocks asset replacement or deletion. Failed transition leaves the previous
verified inventory or explicit recoverable pending, never assumed success.
Tested rollback does not automatically reactivate WM.

### 3. Update trust and provenance (block update installation/distribution)

`hoek-update/src/main.rs` rejects install/no-args before config, credential,
HTTP, payload or execution. Keep that refusal until coordinator and package
proof are complete. `trust-status` means a locally parseable configured trust
root, not an authenticated network connection or confirmed release.
`check` verifies signed v1 metadata and compares with the running binary
version; it does not prove actual installed version, current package bytes,
or persistent anti-rollback state. Schema-2 MSI/EXE manifest and verification
are currently test-only. No silent unsigned/v1 fallback for a v2 installation.

**Pass criteria:** use test-owned fixtures and a controlled local test service;
no real keys, credentials, or external upload. Offline status makes no network
or credential access. Explicit Check alone cannot invoke any setup, create
payload/staged executable, mutate a trust record or auto-activate WM. Missing,
unknown, weak, wrong or unapproved key; malformed/oversize signature/manifest;
schema, kind/arch/scope, host/repo/release/asset mismatch; inappropriate redirect,
stale version, previously accepted equal-version substitution and downgrade
against the **actual installed** version or durable high-water mark all deny
installation. Credentials never cross origin or appear in logs. Corrupt length,
hash, or package identity; altered staged file/reparse/renamed directory;
interrupted or cancelled download/maintenance/consent all deny execution.
Verified signed manifest binds exact bytes, artifact kind and family; secure
staging preserves verified file identity until the approved child opens it.
User confirms exact version/size and intended operation after verification.
Key enrollment/rotation/revocation is independently authenticated, not a key
from an untrusted release. Durable high-water/manifest digest update occurs only
after verified servicing result; test stale updater copies and interrupted
rollback explicitly. Authenticode and Ed25519 establish identity/integrity,
not safety.

Repeat source/dependency/artifact provenance and exact extracted-payload
review. Prior Defender finding remains open unless independently resolved.
Record SHA-256, exact commit and dependency lock, scan definition/date/result,
native lab results and authorized release decision. A clean compile, signed
artifact or new packaging format is not a substitute. Retain the protected
artifact-hash publication gate; no public staged binary uploads while the
source-only gate remains.

## P1: authenticated overview and status transport (block enabling endpoint)

`hoek-wm/src/lib.rs` registers `ipc_readonly` only with
`cfg(all(windows,test))`; 0.5.0 page assembly is a pure consumer model.
A compliant daily-driver build can omit IPC/overview; advertise it as
unavailable, not a functioning feature. Do not start a listener merely
because the native module linked or geometry assembly tests passed.

Before enabling a runtime endpoint, independent native tests on both target
OSes must establish the exact caller/server user, logon/session, medium
non-elevated token, live process creation identity, normal input desktop,
protected intended local DACL/ACE rights and first-instance pipe ownership.
Verify metadata on both endpoints; a pipe name/nonce or self-reported role
is not authentication. Reject wrong account/session/elevated/remote/secure
desktop peer, stale/exited/PID-reused peer, pre-created foreign server,
unavailable identities and broadened/unknown DACL. No remote listeners,
capture, titles, handles, process IDs, arbitrary action, keyboard data,
plugin code, arbitrary launch or privilege escalation.

Exercise fragmented/oversize/malformed frames, blocked read/write, busy pipe,
cancel, peer crash and reconnect. Bounded timeout and cancellation retire
native I/O or fail closed, retaining at most the documented bounded resources;
no runaway worker or retry loop. Test process-handle lifetime and race with
identity change. Record wall-clock bounds, handle/buffer count and service
availability after failures. Status/overview requests are read-only and
must not move/activate windows, change settings, or read screen content.
For every multi-page overview, require the same authenticated instance,
revision, order, monitor set and request range throughout; duplicate,
missing, mixed, stale, unavailable, >16-desktop page or >2048-tile full
snapshot is rejected, not filled from cached/synthetic geometry. Show only
verified opaque lifetime IDs and physical bounds; ambiguous or parked
geometry is unavailable. Test every disabled path as well.

## Reporting / priority

1. Close recovery correctness and collect native evidence with the desktop
   acceptance harness. Do not claim daily-driver safety while any restore
   ambiguity lacks an actionable user-safe recovery path.
2. Build the actual maintenance transaction and fault-inject its full lifecycle.
   Keep current distribution and install refusal until accepted.
3. Establish trusted signed update staging/consent/rollback and independent
   exact artifact review. Include install/uninstall/repair in the same gate.
4. Only then enable optional authenticated overview transport following the
   P1 tests. No endpoint or update install is necessary for pure layout CI.

Track every case by exact source SHA/build hash, Windows build/session/DPI,
fixture, expected result, actual result, evidence and residual state. Mark
`NOT RUN`, `FAIL`, `PENDING RECOVERY` or `PASS` independently; no arithmetic
sum of unit tests can convert the first three to PASS. Native 1.0 acceptance
is a release decision after these results and the separate desktop test
matrix, not a milestone version number.
