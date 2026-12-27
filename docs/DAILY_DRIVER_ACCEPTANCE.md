# Daily-driver acceptance: native desktop, monitor and recovery failures

**Target:** the exact reviewed 0.5.x source candidate (0.5.0 source CI was
reported green: 377 Linux / 406 Windows tests). This checklist and fixtures
are source-only; **no interactive Windows result is established**. See
[NATIVE_GUI_QA.md](NATIVE_GUI_QA.md) for the broad matrix. This supplement
concentrates on the user's actual hard failures: selecting a real workspace
9, no artificial hidden desktop/background, work-area/AppBar restoration,
reserved Win-key conflict, and safe Deactivate/Recover across Explorer restart.

## Entry gates, evidence and blockers

1. **Disposable Windows 10 and Windows 11 standard-user VM only**, separate
   clean snapshots for each supported OS build and profile. No personal
   accounts/files, remote work session, actual user PC or other applications
   being controlled. A verified artifact, exact source commit/hash and
   independent security/Defender assessment must precede any execution.
   A source CI result does not qualify an installer or a live binary. If
   prior detection/provenance is unresolved, stop and mark all cases
   NOT RUN. Never disable/exclude Defender, unblock a file or bypass policy.
2. Current maintenance-aware source deliberately blocks installer/updater
   launch until the full account transaction is implemented. Do not invent
   flags or use an unreviewed archive to get around that. Run GUI
   qualification only when an independently authorized, reviewed, supported
   VM build path exists. If activation reports an initialized/corrupt/busy
   maintenance record, note BLOCKED; **preserve all markers** and use the
   reviewed recovery route; no deletion/reset. Do not claim daily-driver
   readiness from a candidate that cannot be safely installed/removed.
3. Record exact commit, all executable/artifact hashes, OS edition/build/UBR,
   architecture, security review, VM/display configuration and manual key
   forwarding. Test actual native backend result; an unsupported Windows
   revision must fail before shell/window mutation and is BLOCKED, never
   replaced with artificial workspaces. Real OS desktop enumeration cannot
   be proved by the public per-window membership API alone.
4. Evidence statuses: PASS (specific assertion observed), FAIL (required
   behavior disproved), BLOCKED (cannot establish prerequisite/evidence),
   NOT RUN. Mark each scenario separately by OS build/profile/topology. Any
   FAIL or unresolved BLOCKED in a required safety scenario prevents a daily
   driver recommendation. No screenshot/screen capture, click automation,
   key injection, key logging, arbitrary-window enumeration or user content.
   Operator actions below are manual on synthetic windows. The fixtures only
   write local test logs, not network. Do not upload raw HWND/PID/desktop
   GUIDs; they belong only to synthetic trace files. Report the test result
   and redacted relevant rows.
5. The included scripts are **unexecuted proposed Windows fixtures** until a
   disposable VM smoke test confirms syntax/API behavior. Windows CI may
   compile source without satisfying interactive/unelevated VM requirements.
   No scripts change system settings, create desktops or move windows. The
   optional conflict holder mutates only one temporary ordinary hotkey
   registration in its own visible process (test stimulus, not a read
   assertion). No hooks. All comparisons are bounded and non-invasive.

## Fixtures and commands

Use the existing `scripts/qa-native-desktops.ps1` for one ordinary visible
dummy window per process. Label **A** (stationary on D1), **B9** (created
on actual D9), **Move** (test send-to-desktop), **Min** (intentional user
minimize), **Pin** (Task View pinned), and **M2** (second-monitor fixture).
No actual app or document. Start Windows PowerShell with a normal permitted
execution policy; no policy bypass. Use the VM's ordinary test shortcuts
or separate consoles; minimize any test consoles before Hoek activation
and confirm they aren't additional visible tiles. For switch evidence keep
A a fully visible, non-parked tile (ideally the only eligible visible tile
on D1), not an off-camera intentionally parked column.

```powershell
powershell.exe -NoProfile -STA -File .\scripts\qa-native-desktops.ps1 -DisposableVm -Label A -X 100 -Y 140
powershell.exe -NoProfile -STA -File .\scripts\qa-native-desktops.ps1 -DisposableVm -Label B9 -X 120 -Y 180
```

The example positions must be inside the actual monitor; launch B9
**later, while genuine D9 is active**, not beside A in D1. The fixture
prints a unique local CSV name. Its **Record own state** button forces a
manual marker. Count manual markers in each fixture from 1. Sampling only
observes its own HWND; logs show public native GUID/membership, DWM cloak,
normal placement and observed iconic state. They do not prove the absence
of animation between samples. If a VM throttles inactive fixture sampling,
wait on the other real desktop long enough or mark BLOCKED.

New read-only utilities (source only):

- `scripts/qa-assert-native-fixture.ps1`: compares exact named own-fixture
  CSVs in the fixture temp folder, validates one identity and bounded
  marker interval, prints only redacted result. No live OS/window queries.
  Requires public membership/cloak/placement query success; unknown is
  BLOCKED. Distinct B9 GUID alone does not establish slot number/count.
- `scripts/qa-workarea.ps1`: one-shot public GDI monitor/work rectangles
  (signed physical coordinates via restored thread DPI context) and global
  native taskbar auto-hide bit via read-only ABM_GETSTATE. Two equal
  observations required; no AppBar registration, taskbar state modification,
  device serials/names or arbitrary HWND queries. Compare baseline topology
  and work areas exactly, or assert inward panel reservation at the
  configured edge. Native taskbar visibility/Explorer readiness remains a
  manual observation: ABM_GETSTATE zero can be normal; no claim of shell
  integrity from this bit alone.
- `scripts/qa-hotkey-conflict.ps1`: optional deterministic test stimulus;
  one temporary standard registration Win+Ctrl+Shift+F11, own visible
  fixture, no WM_HOTKEY handling or telemetry. Win+L/security chords/F12
  are not used; if Windows refuses this fixture chord, BLOCKED, don't
  override the OS. Close fixture normally to release. No global hook.

Every evidence file remains under `%TEMP%\Hoek-native-qa`. Use the printed
**filename**, not a path, in comparison scripts. Exit 0 means only the
specified narrow assertions passed or a snapshot was recorded; comparison
exit 1 FAIL, 2 BLOCKED. An unexpected script exception also blocks test
evidence. Compare physical work areas after restoring the same display
topology/scaling, not from incomparable hotplug configurations.

## DD1 — real 1→9 selection; no fake desktops or hidden A

Required on one-monitor clean Win10 and Win11, Stock profile first.

1. With Hoek inactive, open native **Win+Tab Task View**. Arrange exactly
   one real desktop D1 by using Windows' normal controls on the disposable
   VM only (no deletion of any real user's desktop). Use native desktop
   wallpaper and taskbar baseline, no Hoek wallpaper/taskbar replacement.
   Start synthetic A in D1, click Record (A marker 1, baseline original).
   Observe A normal/unminimized.
2. Activate Hoek through the reviewed normal route. Confirm native backend
   verified, actual workspace 1/1 and effective hotkeys in Hub, not just
   configured names. Wait for A's visible layout to settle and click
   Record again (A marker 2, **switch baseline**).
3. Press effective Hoek **workspace-9** manually. For Stock, try Win+9
   only if actually reported registered; if OS reserved pinned-taskbar
   chord, use reported fallback, not a simulated key. Exact Win+9 routing
   is a separate capability result. User's feature requires actual
   workspace 9 selection, and a fallback is not proof exact key works.
   Expect creation of missing genuine 2…9 and activation of D9, if supported.
4. Open native Win+Tab (RWin in logical LWin mode), count exactly nine real
   desktops, confirm actual active D9 and original D1/A still in D1.
   Before starting B9, D9 must be empty with native Explorer wallpaper,
   taskbar and real Task View; no fake desktop overlay, hidden copies of
   A, minimize-all imitation, or replacement background. Compare Hoek
   reported 9/9 with Windows Task View. Stay D9 for at least 2 seconds.
   If adapter fails, honest diagnostic/no fake geometry is safety PASS,
   but actual workspace-9 capability FAIL/BLOCKED for that build.
5. Start B9 **on D9**, click Record (B9 marker 1). In native Task View
   select D1, wait for A to settle, click Record (A marker 3).
   Run the narrow read-only trace assertion substituting printed log names:

```powershell
powershell.exe -NoProfile -File .\scripts\qa-assert-native-fixture.ps1 -DisposableVm -Case NativeSwitch -LogName A-1234-0123456789abcdef0123456789abcdef.csv -StartManual 2 -EndManual 3 -OtherLogName B9-1235-0123456789abcdef0123456789abcdef.csv -OtherManual 1
```

   It requires A's membership GUID unchanged, a real inactive shell-cloaked
   observation, no **observed** iconic/hidden transition or normal placement
   change, and B9's active distinct GUID within A's switch interval.
   Visual observation still covers possible sub-sample compositor behavior.
   Hoek is allowed native desktop animations, not minimize/unminimize
   imitation. If A was genuinely an intentionally parked column, the
   test was misconfigured; repeat with a fully visible single tile.
6. Repeat selecting 9: count remains 9, no extra fake/ninth replacement
   desktop, D1 GUID unchanged. Switch externally through native Win+Ctrl
   +arrows and Task View to a known empty slot; status should reflect real
   active index within the documented 1–2s active-only sampling fallback.
   No arbitrary focus on inactive windows. Add separate synthetic Move,
   use the effective Hoek send command, confirm actual membership in Task
   View and own fixture public query. Do not use Move/A for stationary
   assertion simultaneously.
7. With A/B9 managed and an empty native slot active, deactivate. Native
   desktop catalog itself should remain user-owned; Hoek must not delete
   the 9 desks on exit. Manually return to D1, confirm A original
   geometry/visibility; Record (marker 4). If topology and DPI unchanged,
   compare baseline to post-deactivation:

```powershell
powershell.exe -NoProfile -File .\scripts\qa-assert-native-fixture.ps1 -DisposableVm -Case RestorePlacement -LogName <A-fixture-filename> -StartManual 1 -EndManual 4
```

   Replace angle-bracket placeholder with actual filename. Do the same for
   B9, taking its original placement baseline before management if possible.
   Min and Pin require separate manual cases: preserve intentional
   minimization/pin and actual native membership; avoid forcing them visible.
   If Hoek reports ambiguous pending restore, do not pretend restored.

**Pass gate:** native Task View independently shows true 9 and active 9,
real A/B9 memberships distinct, no fake background or observed A minimize,
native navigation works, truthful effective shortcuts, deactivation restores
provably owned original geometry without deleting native desktops. Exact
Win+9 routing is recorded separately from fallback success.

## DD2 — monitor work areas, AppBars, topology and restoration

Use a separate clean VM snapshot, two monitors same DPI, then mixed DPI
(100%/150% as supported) and negative-origin arrangement. Scope all,
panel enabled bottom, native taskbars kept (`desktop.replace_taskbar=false`).
Use exact supplied config copy, no user monitor overrides in the first
controlled run; all outputs enabled at same edge. Record manual topology
and scaling. Set the VM's normal native taskbar preference before baseline;
do not change it during test.

1. Inactive, both native taskbars visible as configured and Explorer ready.
   Record A and M2 own original geometry (manual markers). Capture baseline:

```powershell
powershell.exe -NoProfile -File .\scripts\qa-workarea.ps1 -DisposableVm -Label baseline
```

2. Activate Hoek. Confirm exactly one visible Hoek bar per enabled monitor
   in scope all (one owning panel host), taskbars unchanged, no tile covering
   a reserved bar. Capture and assert accepted work-area reservation:

```powershell
powershell.exe -NoProfile -File .\scripts\qa-workarea.ps1 -DisposableVm -Label active -Expectation ReservedBottom -Coverage all -BaselineName <baseline-filename>
```

   Use ReservedTop only for a separately configured top case. This controlled
   assertion expects extra inward reservation on the given edge, no change
   to other work-area edges or native auto-hide bit, not an exact requested
   pixel height where Explorer might negotiate a different rect.
3. Switch real desktops from Win+Tab across both monitors. Both bars should
   show the same genuine active workspace while tile geometry remains local
   to actual output. No duplicate bars/overlap, no native taskbar hiding.
4. Manually change primary display, disconnect/reconnect secondary in
   VM/Windows Display Settings, change scaling/resolution, with synthetic
   windows only. Capture separate Snapshot evidence after each stable
   topology; do not compare against different-monitor baseline. Observe no
   stale reservations on removed output, expected exactly one eligible bar
   on reattached output, correct signed work-area geometry, no off-monitor
   unsafe positioning. If host cannot support a topology, graceful reported
   close with native desktop usable is safety PASS but functional FAIL;
   never count it as multi-monitor daily-driver PASS.
5. Restore original monitor topology **and scaling**, deactivate normally
   via Hub. Confirm all Hoek bars disappear and host/manager have exited
   (operator may inspect exact Hoek process names in Task Manager; never
   terminate broad process classes). Compare baseline:

```powershell
powershell.exe -NoProfile -File .\scripts\qa-workarea.ps1 -DisposableVm -Label restored -Expectation Restored -BaselineName <baseline-filename>
```

   Monitor bounds/primary difference is BLOCKED (restore baseline first),
   changed work rectangle or native auto-hide bit is FAIL. Log A/M2 post-
   deactivation markers and compare their own baseline normal geometry
   with RestorePlacement only when unchanged topology/DPI and no user move.
   On changed topology, safe visible placement or explicit pending recovery
   is required, not blind restoration to vanished display coordinates.
   Check Hoek's native AppBar/taskbar/wallpaper/window journal diagnostics:
   no silent claim of success with unresolved recovery.

**Pass gate:** every enabled bar has real reservation, all reservations
removed before native geometry restoration, taskbar preference unchanged,
no orphan secondary panel after deactivation, hotplug safely handled. Test
exact scope/config separately; don't enable all-scope native taskbar
replacement (invalid combination).

## DD3 — Win-key routing and collision, truthful fallback

1. Inactive with clean maintenance state. Using the exact reviewed binaries,
   invoke `hoek-wm.exe --check-hotkeys --config <lab-config>` in an ordinary
   console, not while another Hoek manager is active. The probe must release
   every temporary registration and not change native work area/fixtures.
   Compare workarea/fixture evidence if concerned. Record requested/effective
   chord and Win32 result; OS registration acceptance alone is not proof of
   real routing. In Stock test actual Win+D, Win+Enter, Win+arrows and
   Win+digit behavior individually; if 1409, actual configured/built-in
   fallback must be reported. Do not call a fallback exact Win-key success.
2. For deterministic ordinary conflict (optional controlled fixture), copy
   exact shipped `config.example.toml` to a disposable lab config, select
   Stock, replace the existing `focus-left` entry (do not duplicate table):

```toml
focus-left = "Win+Ctrl+Shift+F11"
```

   Keep independent safe quit. Launch the one-chord fixture manually
   in a second ordinary PowerShell process:

```powershell
powershell.exe -NoProfile -STA -File .\scripts\qa-hotkey-conflict.ps1 -DisposableVm
```

   Wait for visible reservation text. **Do not press the conflict chord.**
   Probe `--check-hotkeys --config <lab-config>`. Observe custom collision
   (expected Win32 1409 where standard registration conflicts), actual
   unavailable custom binding, no silently invented built-in fallback. If
   activating with the custom chord occupied, ordinary emergency quit must
   remain usable and other available actions truthful; no modal fault loop.
   Close fixture normally. Repeat inactive probe; either the requested
   chord is now available or independently preexisting OS/app conflict
   remains and must be honestly reported. Fixture cannot prove live routing.
3. Verify manual Stock Win+L native lock, Win+Tab Task View and unselected
   native shortcuts; don't map secure chords. Separately test optional
   Hoek LWin profile only after explicit opt-in; its selected LWin is
   intentionally no longer ordinary native Win. Use real RWin+L or Start
   Lock. F24 profile requires actual hardware/remap signal, not generated
   input. Test physical selected modifier + Hoek digits/arrows/D/Enter,
   release/repeat and native RWin/F24 behavior; if no physical key mark
   BLOCKED. Ctrl+Alt+Del manually only; do not automate security screens.
4. Deactivate and close fixture. Native keys should be available exactly as
   baseline; no background keyboard process or stale registration. Test
   rerun once. Never modify OS policy, registry, driver or inject a masking
   key to "prove" an exact reserved Win shortcut.

**Pass gate:** actual available routing matches reported status; actual
unavailable stock chord has honest tested fallback or specific reason;
explicit custom conflict not silently rewritten; lock/secure shortcuts
remain native, all temporary registrations released.

## DD4 — Explorer restart, Deactivate and explicit Recover

Separate snapshot. First run in native-taskbar-kept multi monitor setting.
Actual Explorer restart is a disruptive **manual fault stimulus** requiring
explicit lab authorization and an already verified artifact. No script
terminates Explorer. Use Windows Task Manager's normal **Windows Explorer →
Restart** operation on the disposable VM, not End Task/kill commands,
services, registry or restarting the user's real shell. If ordinary Restart
is unavailable, mark BLOCKED; do not force termination.

1. Record baseline workarea/AutoHide and synthetic fixtures' original
   Placement, activate Hoek and verify DD2 active reservation. Record
   actual native desktop catalog and active workspace through Task View.
2. With fixtures only, manually restart Explorer. Wait for native taskbar
   and Task View to return, visually verify actual Explorer shell ready
   before sampling. Run one-shot active snapshot/ReservedBottom as in DD2.
   No duplicate owners/AppBars, no stale work-area reservation, no fake
   desktop catalog/forced inactive-window display. Native taskbar preference
   unchanged. A keep-native panel should re-establish exactly one bar per
   enabled output; if safe reported shutdown is the supported fallback,
   distinguish **safety PASS** (baseline/usable shell) from **continuity
   FAIL** (daily-driver feature did not survive restart). Never force re-hide
   a newly created Explorer taskbar.
3. Deactivate Hoek normally. Even if panel already exited, recovery path
   must not orphan a secondary bar or leave workarea changed. Wait exact
   owned host/manager exit; compare DD2 baseline workarea + A/M2 original
   placement, unchanged topology. Check native desktop list/membership
   unchanged by deactivation and no Hoek-induced minimize left.
4. With Hoek inactive and **no live maintenance owner/invalid initialized
   interlock**, invoke exact installed reviewed sibling
   `hoek-session.exe --recover` manually. No active manager or panel may be
   forced closed based on another install's class/PID. On a clean exit,
   recovery should be idempotent and leave baseline intact. Re-run
   workarea comparison. If a genuine pending owned journal exists, record
   exact local diagnostic, manually restore/show the known synthetic
   window or close it normally, then rerun recovery only as documented.
   Missing exact DWM frame, uncertain cloak/corner, stale HWND reuse or
   inaccessible inactive geometry must not be reported as restored or
   discarded on uncertainty. A journal still pending is not PASS.
5. Do not deliberately crash real/reviewed components merely to fabricate a
   pending journal in this acceptance run. Deterministic missing-DWM-query,
   recycled HWND/ownership-token, cloak/corner uncertainty and ignored
   restore are separate source-level fault tests; if no genuine pending
   recovery encountered, mark pending-journal fault scenario NOT RUN
   rather than claim coverage. Optional explicitly approved single-monitor
   taskbar replacement test uses previous QA qualification first: Explorer
   restart may require safe session stop, restore original native taskbar
   and no forced hiding of new Explorer generation; scope all replacement
   remains prohibited. No forced process termination.
6. Reactivate only after verified clean recovery and explicit operator
   action. Confirm no stale claims, AppBars, hotkeys or phantom desktop
   slots. End with Deactivate and baseline comparison, revert disposable VM
   snapshot if any unresolved failure.

**Pass gate:** actual native shell usable after restart, workarea/AutoHide
baseline restored after Deactivate, recovery idempotent when clean and
fails closed on ambiguity, no orphan panels/claimed HWNDs or automatic
reactivation, no fake native catalog. Record continuity and restoration
separately. Test on each declared supported OS build.

## Source fixture validation before qualification

The scripts are proposed and have not been executed. On authorized ordinary
VM only, first validate fixture behavior without Hoek: own window opens,
manual log markers appear, compare known identical work-area snapshots
(Restored should pass), intentionally compare a different display topology
(BLOCKED, no mutation), change a synthetic JSON/CSV **copy** to malformed
schema (BLOCKED; no read outside fixture folder), and exercise optional
hotkey holder + normal close with no keyboard input. Validate the trace
assertion using a real native Task View switch baseline:
- Stable A normal geometry, A GUID constant, inactive shell-cloaked row,
  B9 active distinct GUID in interval → narrow PASS.
- Missing membership/cloak HRESULT, no inactive observation, missing manual
  marker, changed topology → BLOCKED.
- A becomes iconic/hidden, GUID changes, normal frame changes, or second
  fixture same native desktop → FAIL for stationary switch case.

These preliminary cases do not qualify Hoek or establish automatic GUI
coverage. Hosted source CI is not an interactive VM result.

## Evidence template

```text
Candidate exact source/build/artifact SHA:
Security/Defender review status:
Windows build / architecture / backend / VM:
Profile, requested→effective chord and Win32 conflict:
Native Task View count and active slot (manual):
Topology bounds/scaling/primary and native taskbar baseline:
Case DD1/DD2/DD3/DD4:
Assertion result PASS|FAIL|BLOCKED|NOT RUN:
Continuity vs safety / exact local diagnostics:
Synthetic fixture evidence (redacted local markers and workarea filename):
Post-deactivate/recovery state:
Outstanding blockers:
```

Public references: [native Task View](https://support.microsoft.com/en-us/windows/experience/how-to-multitask-in-windows),
[IVirtualDesktopManager public membership](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-ivirtualdesktopmanager),
[EnumDisplayMonitors](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-enumdisplaymonitors),
[GetMonitorInfoW](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-getmonitorinfow),
[SetThreadDpiAwarenessContext](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setthreaddpiawarenesscontext),
[ABM_GETSTATE](https://learn.microsoft.com/windows/win32/shell/abm-getstate),
[RegisterHotKey](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-registerhotkey).
