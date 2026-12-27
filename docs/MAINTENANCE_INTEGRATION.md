# Maintenance integration: 0.3.x decision record (design only)

Status: **not integrated or released**. The tested pure policy and source-only
native lock are foundations, not proof that setup/upgrade/uninstall is safe.
Do not install current or prospective binaries on the user's PC, and do not
advance an artifact while the exact Defender finding and provenance remain
unresolved. This design never requests AV exceptions, elevation, services,
registry policy changes, a forced process exit, Explorer termination, or
automatic reactivation.

## Decision and smallest honest milestone

Use a **cooperating per-user NSIS generation first**. Keep the 0.2.x release
untouched. MSI/WiX is a later servicing adapter, not a way to acquire the
interlock. Existing 0.1/0.2 executables do not check the new guard, so neither
a mutex nor a flag in a new installer can make them participate. The first
0.3.0 implementation may be qualified for an exact fresh install and guarded
runtime/maintenance on a disposable VM, with no automatic legacy migration.
Do not advertise safe in-place upgrade or uninstall before the relevant staged
rollback and lifecycle tests pass.

The existing NSIS `STOP_ALL` (FindWindow + image path + WM_CLOSE + bounded wait)
and `RECOVER_PRIOR` are valuable graceful shutdown mechanisms but are not an
account-wide lease. They see only current-session windows, don't reserve the
next startup race, can miss a starting/background process, and the current
setup restarts previously active components after file replacement. A successful
`--deactivate`/ `--recover` exit is necessary but not sufficient. Current
NSIS `File`, registry, uninstall and shortcut steps are not transactional.
Never claim MSI-like rollback for that script.

## Lease protocol: two locks, one durable authority

Use a shared, small `hoek-maintenance` library for the policy/codec/journal
(now proposed in `crates/hoek-wm/src/maintenance_policy.rs` and
`maintenance_lock.rs`), not separate implementations in each EXE. Later move
those modules into the new library so WM, panel, launcher, updater and the
coordinator share identical semantics without linking a whole daemon.

Use **two permanent, fixed per-user lock files under verified LocalAppData/Hoek**:

1. Short state lock (`maintenance-v1.lock`): exclusive OS file sharing while
   opening and validating state, collecting fresh evidence, making a policy
   decision and committing the next record. Never delete the lock path. Do not
   hold it while waiting for another Hoek component or installer process.
2. Dedicated maintenance-owner lock (`maintenance-owner-v1.lock`): exclusive
   handle held by a verified staged outer coordinator for the complete
   operation, from before the durable maintenance reservation/deactivation
   until confirmed success/rollback/cancellation and state release. A separate
   file avoids deadlocking the installer or normal recovery on the state lock.
   Acquire it **under the state lock**, persist `Preparing`, then release the
   state lock. On acquire conflicts, I/O failure or ambiguous ownership, fail
   closed. Do not wait indefinitely. Never infer ownership from a busy file
   alone; the live lease identity is also checked.

The durable record remains authoritative after a crash releases the owner file
handle. `Preparing/Prepared/Executing` or incomplete/corrupt state continues to
deny activation across all user sessions. An owner lock busy while state is
Idle is an inconsistent observation; defer/deny admission, never invent a
success. No wall-clock expiry or deletion of a stale marker.

Every actor takes the state lock briefly, verifies exact installation and
generation, and checks its own role. Fresh readback after OS actions is
necessary: the pure policy does not prove process exit, path safety, package
identity or recovery status by itself. Maintain owner-lock-before-state-lock
ordering for steady owner operations; initial acquisition is the only
state-lock→try-owner-lock case and must be nonblocking. Thus two coordinators
cannot deadlock. A crashed coordinator cannot reactivate via a late installer.

The complete reservation includes user SID scope, installation location/family,
old/new exact reviewed payload identities, coordinator process PID, session,
creation FILETIME, verified canonical executable image path/digest, random
operation ID, phase, monotonically increasing generation, and **one bound
installer child at a time** (role, PID, session, creation FILETIME, exact
artifact/path/file identity, operation ID). An operation ID is correlation,
not a password or public installer authorization. Add the child binding and
servicing mode to the pure policy/record schema **before** first production
deployment; current v1 prototype has no child binding and must not be used as
if it has. Unknown/corrupt format blocks rather than resetting to Idle.

Use a staged, bounded outer `hoek-maintenance.exe` outside the target install.
The coordinator is not an installed EXE waiting on its own replacement. It may
use the signed package/updater's independently verified bytes and a reviewed
staging helper copied from a known release. No background service, hidden
watchdog, arbitrary command execution, self-injection or inherited credentials.
Exit once the exact transaction is resolved, or report pending recovery and
leave the durable marker. Status/explicit recovery can be launched from the
verified staged coordinator after an interrupted install, even if the install
directory itself is missing. Do not execute an unverified/quarantined old
binary as a recovery helper.

## Identity proofs and actual process inventory

- Derive the effective unelevated interactive user's binary SID through the
  actual process token; the prototype SID scope is first 16 bytes of
  SHA-256(binary SID). Reject impersonating/elevated/system/session-0 or unknown
  context. The lock lives in trusted `SHGetKnownFolderPath(LocalAppData)`,
  verified fixed disk with no reparse ancestors, no hard-linked marker,
  current-user owner. Native prototype checks owner and non-null DACL, but
  effective ACL review remains a deployment gate. No environment-controlled
  profile path or unchecked arbitrary MSI property.
- Resolve actual installation from verified product registration and exact
  owned artifacts. Independently validate canonical local directory, scope,
  volume, file identity, ancestors, ownership and effective permissions.
  Use an OS-verified normalized canonical location (e.g. handle-based
  GetFinalPathNameByHandleW) to derive the stable location digest. Bind it
  to family/user in the record; do not infer it from `$INSTDIR` or raw
  public property. Directory object IDs may change during a verified swap;
  store actual pre/post IDs in the operation-specific transaction record,
  while stable location key remains the intended canonical location.
- For NSIS use a declared stable family ID and a unique verified release ID
  per numeric version (not pretend a synthetic ID is an MSI ProductCode).
  For MSI use the actual UpgradeCode/ProductCode. `Release.payload_sha256`
  is the digest of a deterministic sorted exact extracted/installed-file
  inventory, including recovery assets, not the setup EXE/MSI file SHA.
  Package hash and installed payload manifest are separate evidence and
  must both be bound to the reviewed release. Unknown files in target
  directory block a whole-directory swap; never delete user/unowned files.
- Actual process scope: only known Hoek executable names/image paths from
  verified release inventories. Obtain public process/session enumeration
  (`CreateToolhelp32Snapshot` and/or WTS), inspect exact process image,
  creation time, actual SID and session through documented read-only APIs
  under bounded process-handle access. Never inspect input/screens or
  unrelated process contents. Other users' inaccessible processes are not
  Hoek; an inaccessible **candidate** Hoek process or unverified same-user
  session is a blocking unknown, not absent. In 0.3.0 restrict maintenance
  to a positively verified same-user single interactive session if broader
  cross-session enumeration/close cannot be proven. No remote-session
  shutdown attempts; user closes own other Hoek instances normally.
- Startup proof and servicing proof are distinct: a read-only Hub may be
  open while a runtime candidate activates, but that Hub's installed image
  cannot be left mapped during replacement. Extend policy evidence with
  separately verified all-installed-payload-process clearance. Never label
  a still-running Hub/launcher/updater as absent to satisfy the maintenance
  gate. A prospective starter is exactly one verified candidate process,
  not zero runtime processes. An executable which has started but hasn't
  yet acquired the state lock will either be detected or exit at its own
  admission gate; final file-lock checks still abort on mapped assets.

## Runtime integration (first actual implementation)

All before first mutation; the new shared library is the only writer of the
maintenance record. An ordinary lock read failure is a nonzero diagnostic.

- `hoek-wm/src/native.rs`: validate install key and actual candidate process
  identity, take state lock, reserve runtime, persist, release. This is
  earlier than controller/hook registration, window claim, wallpaper,
  taskbar or AppBar changes. A startup which is already active/starting,
  recovering, in maintenance or unknown cannot make native mutations.
- Normal `hoek-session.exe` and direct daemon route both use the same gate.
  The optional Startup shortcut must point to a cooperating route. All
  panel/launcher mutable child routes require exact live runtime reservation
  where they belong to the daemon, verified parent-child relationship,
  same installation and current state. Standalone panel (AppBar mutation)
  must either acquire a separate reviewed permitted reservation or be
  unavailable in maintenance-aware first version; do not leave a bypass.
- Hub read-only status can inspect existing journal while not servicing;
  Hub activation checks before spawn and daemon checks again. During
  maintenance installed GUI/launcher/update EXEs should exit/refuse activation,
  with the staged coordinator providing reliable status/recovery, so an
  executable is not helping overwrite itself. Launcher palette may not
  provide another AppBar/window-manager activation path.
- Deactivate/recovery retain their narrow same-install identity and graceful
  close behavior. They must **never wait on a lock held by maintenance** before
  restoring owned native window/shell state. If maintenance owns the record,
  shutdown restores normally and exits, leaving the reservation to the
  coordinator. If no maintenance, a separate verified observer can retire
  runtime only after its actual process has exited; a process cannot attest to
  its own exit. Crash or unresolved journal blocks startup and servicing.
- Explicit `--recover` can restore only previously owned state while activation
  is blocked. It does not grant maintenance file-write authority, delete the
  maintenance marker, create desktops or reveal ambiguous inactive windows.
  Use fresh window/taskbar/wallpaper and any future recovery families.
  Unknown or unresolved records remain blocking; report and let user act.

## Explicit servicing coordinator and NSIS child

Suggested state machine/API additions to the shared library (names provisional):

```text
begin_maintenance(plan, approval, fresh_evidence) -> Preparing + owner handle
observe_deactivated(all_sessions, processes, journals, old_release) -> Prepared
begin_transaction(approved_artifact, captured_baseline) -> Executing
bind_child(role, actual_process_handle, canonical_image, digest) -> persisted generation
authorize_nsis(role, verified_actual_requesting_installer, fresh_evidence) -> permit
record_progress(expected_generation, verified_step_outcome) -> next generation
finish_verified(outcome, installed_inventory, preservation) -> Idle
recover_abandoned(explicit_approval, verified former owner exit/outcome) -> Idle OR pending
```

These are not commands accepting an arbitrary caller-supplied PID/lease as
proof. Add NSIS-specific transaction correlation/roles; never fake an MSI
transaction with `MsiStep` just to reuse the existing pure tests. Before
any package mutation, independent guard validates actual bound child and live
outer owner/owner-lock, exact plan/installation, and all runtime/payload/journal
clearance. Child may never clear the outer lease. The only post-owner-death
mutation exception is a separately proven narrow rollback path (not forward
servicing); explicit abandoned recovery remains the authority.

**Launch sequence, all user-approved and bounded:**

1. Verify signed artifact and independently pinned trust; validate extracted
   inventory, old exact package, canonical path, user-owned staging area.
   Capture profile/recovery/trust, actual product registration, exact owned
   shortcut/autostart targets, and expected payload hashes. No log secrets.
2. Staged coordinator acquires owner + state locks and durably reserves
   `Preparing` **before** any shutdown. Graceful close only verified same-install
   components; wait on real process handles with bounded timeout and verify
   exit codes. Invoke verified old recovery only if supported and trusted.
   Re-enumerate; no unknown process/session, no pending recovery. Otherwise
   do not mutate payload, keep pending marker unless verified safe cancellation.
3. Persist `Prepared`, then `Executing` only from fresh proof. Spawn the
   exact reviewed staged installer process using a fixed command/args (no
   remote manifest command line). Retain its real process handle and bind
   PID/session/creation time/image identity in the durable record. Child's
   first action waits only a bounded time for independently validated binding
   then refuses to run if absent. No process suspension/injection needed.
4. NSIS guard **must independently prove the actual running installer caller**.
   Preferred prototype: extract the shared verified guard helper only into
   NSIS's unique plugin temp directory, invoke via direct `ExecWait`.
   Helper determines real parent from documented Toolhelp process entry,
   opens and checks its process creation time/SID/session/path/file identity
   against the coordinator-bound live child; reject PID reuse, unexpected
   ancestry or helper/artifact hash. Test that actual NSIS Unicode/x64 setup
   uses direct CreateProcess ancestry before adopting this method. If it
   cannot be reliably proved, use an in-process reviewed NSIS plugin or
   change orchestration; do **not** substitute a `/prepared` flag. The
   helper reads fresh guarded state. An operation ID/argument can correlate
   the request but is powerless without the verified parent/child proof.
   Verify the exact coordinator process from a live handle plus durable lease
   and owner sentinel, not just a filename. Threat model is cooperating
   same-user Hoek processes, not hostile same-user arbitrary code.
5. The child extracts reviewed payload into a unique, permitted staging
   directory, not overwriting the current installation. Before registry or
   shortcut changes, target asset changes, and removal steps, guard checks
   exact role/phase/generation again. Validate every return code; locked
   assets abort, never schedule replacement/deletion at reboot. No auto-start
   of upgraded/installed runtime. On any failure, only verified rollback
   or explicit recovery can release marker.
6. Coordinator waits for actual child termination and confirmed final
   outcome. Do not infer success from installer UI disappearance or wrapper
   process exit. Read actual product registration and inventory, shortcut
   state, preserved profile/trust, journals and no owned running payload
   processes. Commit final record only after proof, then release owner handle.

**Direct entry points:** direct setup/ARP uninstaller/silent path must not
perform servicing without the same prepared lease + child proof. A direct
setup may offer a separate explicit approved coordinator bootstrap or give
instructions; a raw command-line flag cannot grant maintenance.
For first version, support a single reviewed Hub/updater coordinated path for
upgrade/uninstall; direct unprepared setup/uninstall returns nonzero and
explains the required flow. If fresh direct install is offered, it must also
use coordinator or independently equivalent gate. Do not claim unattended
ARP/WinGet support yet.

NSIS uninstaller normally copies itself to a temporary EXE and relaunches.
That wrapper's exit is not the true uninstall completion. Evaluate a verified
staged copy outside the install directory with documented `_?=<install dir>`
to prevent the extra self-copy, bound to actual child PID and independently
validated target (not trusting `_?=` as authority). Only the coordinator
removes the original exact owned uninstall EXE after safe commit as appropriate.
If actual process behavior cannot be validated in inert tests, defer NSIS
uninstall integration rather than disable the guard.

## NSIS rollback: a separate requirement, not a pretend transaction

A direct file-overwrite NSIS upgrade cannot be labeled safe simply because
a guard was acquired. Proposed next step is a bounded staged swap for a
known exact inventory, with an explicit Hoek-owned transaction record:

1. Verify every old/new declared file, no unknown entries/reparse/links,
   same validated fixed local parent/volume, independently identified staging
   paths. Default LocalAppData path first; custom path only after identical
   ownership and path tests. User data is outside target directory, untouched.
2. Stage complete new payload and verified old recovery package/backup
   before removal. A two-directory rename (old→unique backup, new→canonical
   path) is **not an atomic swap**. Persist exact old/new directory identities
   and planned step before each no-clobber rename, hold maintenance across
   the gap, reject new starts. If using per-file instead, record and verify
   every replacement and rollback; never claim automatic rollback from NSIS.
3. Apply only exact per-user product registration and owned shortcut changes
   under independently checked role. Preserve exact baseline needed for
   rollback. No global PATH/security/system settings. If registration fails,
   restore verified old directory and registration/shortcut baseline, then
   verify old release. Don't recursively delete unknown files or other apps'
   entries. If any path/identity is ambiguous, leave both known assets and
   pending record; no destructive repair/reset.
4. Durable progress needs more than current gate phase. Extend the single
   guarded record (or transactionally equivalent schema) with bounded
   `Staged`, `OldBackedUp`, `NewInPlace`, `RegistrationVerified`,
   `OutcomeVerified` or rollback observations plus actual file/directory
   identities. Write-before-mutate, independently read back each action.
   Recover after crash based on actual identity, not stale progress alone.
   Final Idle must not contradict a separate incomplete transaction record.
   Cleanup only exact verified owned staging assets after their purpose ends.
5. Uninstall similarly preserves a verified copy/rollback path until product
   absence and preserved user data/journals are proved. No automatic profile
   purge, no false clean-uninstall result when a file remains in use.
   Keep the coordinator/recovery path outside replaced/removed directory.
6. A parent/coordinator crash after launch must not let child perform new
   forward mutations without proving live lease. It may do a proven rollback
   only if transaction role/ownership permits it. On uncertain outcome,
   keep durable marker and require explicit recovery; no auto-launch.

A fresh 0.3.0 inert/package install can exercise only staged extraction,
canonical commit and cancellation without old payload. In-place 0.3.1+
upgrade requires two verified maintenance-aware releases and full rollback
tests. Existing 0.2.x does not know the guard: block automatic overwrite,
leave existing recovery assets intact, and offer the separately reviewed
old-version deactivation/recovery/uninstall and fresh-install migration.
Do not claim this legacy bridge transactional or race-proof across old
startup routes. Keep 0.2.x usable until the actual bridge is qualified.

## Concrete source ownership / implementation sequence

| Owner/file | Proposed change (not implemented) |
| --- | --- |
| New `crates/hoek-maintenance/{Cargo.toml,src/lib.rs}` | Shared isolated policy/codec/lock, account owner-lock, native identity proofs; revise record before shipping. No package mutations. |
| New `src/transaction.rs` and coordinator binary | Explicit operation plan, captured baseline, exact child binding/roles, bounded launch/wait, staged payload/rollback journal, completion/abandoned recovery. Separate no-execution core from Windows adapters. |
| `hoek-wm/src/native.rs`, session start/quit/recovery | Admission before mutation; startup candidate/owned child checks, ordinary shutdown/recovery without deadlocking maintenance; no unverified retirement. |
| `hoek-panel/src/{shell,multi_host}.rs`, launcher Hub/palette, update CLI | Enforce exact active reservation or deny mutation, user-visible pending/blocked status, no hidden auto-start. Read-only status path outside target during maintenance. |
| `crates/hoek-update` (core manifest owner) | Verify signed package; separate canonical signed extracted-payload inventory and exact prior artifact. Stage helper outside target, handoff after explicit consent, wait for real completion rather than current spawn-and-return. Preserve v1 parser; no network downgrade for rollback. |
| `installer/hoek.nsi`, package scripts (build owner) | Split extraction and registered payload phase, embed reviewed guard helper, gate all direct/silent/uninstall routes, exact role/child check, no auto-restart or reboot replacement, preserve exact prior registration/shortcut state for rollback. |
| `docs/PACKAGING_V2.md`, `docs/VALIDATION.md` | Document actual contract/unsupported legacy paths and pending recovery. MSI later; no release claim until independent native/artifact gates. |

Do not wire new production runtime admission until the path/identity/lock
adapter has been independently reviewed; otherwise a malformed initial record
could lock out users. Use a staged diagnostic/inert fixture first.

## Verification plan and limits

Reliable build CI: pinned Rust/NSIS tools, pure state-machine and codec tests
on Linux and Windows; Windows compile/link of documented FFI; synthetic
inert installer/ordinary child process + private temporary directory, never
the real Hoek profile/desktop or user data. Hosted Windows runners may run
elevated; production helper must refuse that. Test low-level file primitives
with a strictly test-only synthetic directory if necessary, not a production
allow-elevation flag. Explicitly mark actual ordinary-user token/lock/UI
qualification NOT RUN when CI cannot establish it.

Required tests before next phase:

- Concurrent account state-lock/owner-lock, startup racing preparation,
  candidate starts just before scan, two coordinators, other same-user session
  inaccessible; all fail closed or converge without deleting marker.
- Wrong SID/session/path/family/release/generation, corrupted or missing
  initialized record, stale owner PID with different creation time, invalid
  child or installer role, wrong package hash, direct/silent NSIS bypass
  attempt, unexpected parent ancestry, child before binding, child wrapper
  exits while real uninstall still runs. No servicing on failed proof.
- Inert payload extraction/swap, occupied target, locked file, unexpected
  file, stage substitution, no-clobber rename, deterministic injected failure
  at every progress boundary, cancel, crash between renames, coordinator
  dies while child alive, child dies, rollback exact baseline; explicitly
  confirm no reboot replacement. Recovery never ages a marker out.
- Real reviewed artifacts only, disposable standard-user Windows 10/11 VM:
  native GUI QA, true deactivation, all recovery journals, actual ARP
  wrapper/shortcuts/registration, startup/race behavior, controlled crash
  and rollback, profile/trust byte preservation. Separate multi-session
  verification. Existing security/Defender artifact gate precedes execution.
  No automated tests on a production user's Windows session.

MSI remains 0.3.x later: per-user major-upgrade execute sequence independently
verifies the preexisting lease in both outer and nested old product removal.
Do not assume deferred action scheduling establishes parent lease; no public
MSI property or UI check alone. Actual MSI impersonation/service identity,
transaction-correlation and rollback proof are unresolved by this NSIS
design (current native helper deliberately rejects impersonation/elevation).
Test inert MSI fixture before any real payload, per PACKAGING_V2.

References (documented public APIs, not a substitute for real qualification):
[Process enumeration](https://learn.microsoft.com/windows/win32/toolhelp/taking-a-snapshot-and-viewing-processes),
[GetProcessTimes](https://learn.microsoft.com/windows/win32/api/processthreadsapi/nf-processthreadsapi-getprocesstimes),
[QueryFullProcessImageNameW](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-queryfullprocessimagenamew),
[WTS process enumeration](https://learn.microsoft.com/windows/win32/api/wtsapi32/nf-wtsapi32-wtsenumerateprocessesexw),
[GetFinalPathNameByHandleW](https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-getfinalpathnamebyhandlew),
[CreateFileW sharing](https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-createfilew),
[MoveFileExW](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-movefileexw),
[NSIS command-line and installer/uninstaller behavior](https://nsis.sourceforge.io/Docs/Chapter4.html).
