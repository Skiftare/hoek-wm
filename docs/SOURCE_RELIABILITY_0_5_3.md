# Hoek 0.5.3 reliability source follow-up

**Experimental source only**, continuing the [0.5.x source milestone](SOURCE_MILESTONE_3.md).
This is a narrow correctness follow-up, not a feature release, stable API,
daily-driver claim, installer candidate or new distribution path. The
unconditional [0.3.0 source-only gate](INTEGRATION_GATES_0_3.md) and exact
artifact review requirement remain unchanged.

## Reviewed scope

The audit identified several remaining reliability edges. This increment
is restricted to prospective corrections and tests for those edges; verify
the final integrated source before marking each as fixed:

- **Cooperating configuration writers:** all Hoek editor Apply paths share
  one persistent zero-byte `.hoek-config-write.lock` in the verified parent
  directory. An ordinary OS `File::try_lock` is held across stale-snapshot
  validation and atomic commit; contention, unsafe/malformed lock identity
  or write failure returns an error, not a clobber. Do not remove the lock
  path or treat its existence alone as ownership. This coordinates cooperating
  Hoek writers, not hostile same-user programs or arbitrary manual editors.
  No new dependency is required; the standard API is stable since Rust 1.89,
  and both verified 0.5.2 hosted toolchains used Rust 1.100.1.
- **Primary panel readiness and modal interactions:** don't delay or claim
  AppBar/controller readiness based on an unverified modal interaction.
  Keep native taskbar/restore obligations until actual ownership and
  readiness are confirmed; any uncertain state remains fail-closed.
- **Hub controls:** keep explicit activation and read-only update check
  distinct; status and enabled/disabled controls must reflect the actual
  maintenance/runtime state. Opening the hub must not activate a session,
  start automatic update checks, or permit installing an update without
  the reviewed coordinator.
- **Rapid native desktop return:** stale or ambiguous desktop observations
  must not be used as if fresh after a rapid switch away and back. Use
  bounded validation/reconciliation and keep native state/recovery pending
  when observation is insufficient. No simulated desktop, forced switch,
  or destructive journal clearing.

No new GUI feature, plugin loading, installer, live IPC endpoint or release
is implied. Compile checks and model/helper tests do not establish native
AppBar behavior, real virtual-desktop switching, interprocess lock properties
on all filesystems, or successful restoration.

## Source evidence and remaining lab gate

The last completed 0.5.2 code commit
`9c3cadb64b1e60e0bf017339591ea5b24b0cf603` (CI 52167036682) and doc/lab-fixture
follow-up `b1e7b39db1fe31c27da92ad9c9f9ebcb4170af3a` (CI 52167544283) both
passed **397 Linux / 429 Windows tests**, release-profile source compile
checking and source-only packaging refusal. Rust source was unchanged in
that doc/fixture follow-up; no lab script was executed. This was the prior baseline. The 0.5.3 reliability baseline and modal focus
follow-up each passed 405 Linux/439 Windows tests. The final test-only
checkpoint `301de7cda77791984168aaf86e051b4a3ed91758` (CI 52170323107) passed
**417 Linux / 451 Windows tests**, all 12 new bounded stress tests, and
release-profile source compile-check. These are source/test results, not
native reliability or lab proof. See [final evidence](FINAL_SOURCE_CHECKPOINT.md).

Keep the [consolidated lab evidence matrix](LAB_READINESS.md) and detailed
[desktop acceptance](DAILY_DRIVER_ACCEPTANCE.md) /
[safety acceptance](DAILY_DRIVER_SAFETY.md) as the hard next gate.
Ordinary-user disposable Windows 10 and 11 native GUI, real cross-process
maintenance/rollback, measured real performance, exact artifact provenance
and independent Defender review remain unverified. No installer is built
or executed; external submissions, signing and publication require separate
approval and the actual gate evidence.

The next useful milestone is authorized lab evidence, not another version
number.
