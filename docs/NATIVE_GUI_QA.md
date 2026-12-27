# Native desktop and monitor GUI qualification (manual, not CI)

**Scope:** Hoek 0.1.5 native virtual desktops and opt-in logical modifier; 0.2 Phase A multi-monitor panel host. This is a proposed interactive test protocol, not a record of successful interactive testing. Unit tests, MSVC metadata compilation and silent installer smoke tests do not establish any of these results.

## Entry and exit gates

- An isolated, disposable Windows VM only: non-admin test account, no personal files, accounts, credentials or sensitive applications; network disconnected after provisioning if practical. Take a powered-off snapshot before installation. Use a fresh clone for each Windows release/build, and for each keyboard/profile test that requires changed settings. Do not run these tests on a production desktop.
- Identify the exact source commit, installer/binary SHA-256, signing status, Windows edition/version/build/UBR, desktop backend support result, hypervisor, display topology, scaling, and initial taskbar settings. Require the exact artifact to pass the project's security/Defender review and obtain explicit VM test authorization. If Defender alerts or an artifact's integrity is uncertain, **stop**; record the detection and restore the snapshot. Do not disable Defender, create exclusions, unblock a file or bypass execution policy.
- Record a baseline with Hoek inactive, before enabling auto-start, replacement, wallpaper or custom keyboard capture. Keep native taskbar settings unchanged for Phase A. Do not use any other tiling manager or global hotkey service during the controlled baseline; note any pre-existing global registration conflicts instead of changing system settings.
- Keyboard actions below are carried out by the tester using the actual VM keyboard (or ordinary hypervisor keyboard forwarding); no injected key sequences, global keyboard QA hooks or key logging. Explicitly verify that the hypervisor forwards the Windows key rather than intercepting it on the host. Do not attempt UAC/secure desktop automation. Keep one immediate recovery route available through VM snapshot/revert.
- Evidence per case: `PASS`, `FAIL`, `BLOCKED` or `NOT RUN`; profile; precise manual action and observed result; exact time; optional screenshot of **synthetic test windows only**; relevant local fixture log rows. A failure is not made a success by a fallback, configuration change or unsupported backend. Redact host-specific paths and identifiers when sharing. Never use a user's real desktop as evidence.
- Exit via Hoek's **Deactivate**. If recovery is reported incomplete, follow the explicit local `--recover` procedure on the same installed copy with Hoek inactive. Ambiguous iconic or cloaked windows must be manually restored/shown (or closed normally) before retry; don't force another application's geometry. Record unresolved failure and revert the disposable VM. Never force-terminate Explorer or modify registry/security policies.

## Synthetic test fixtures

Use separate ordinary, resizable top-level dummy windows called **A**, **B**, **C**, **Pinned**, and **Min** (never real applications). Each should be a separate process, have an obvious large label, and start with a distinct visible position and dimensions. `scripts/qa-native-desktops.ps1` provides one such window per invocation and logs only placement/membership of its own HWND. The fixture is source-only and still requires a Windows smoke test before it is relied on. With execution already allowed by your test environment, open separate Windows PowerShell windows and run, for example:

```powershell
powershell.exe -NoProfile -STA -File .\scripts\qa-native-desktops.ps1 -DisposableVm -Label A -X 100 -Y 140
powershell.exe -NoProfile -STA -File .\scripts\qa-native-desktops.ps1 -DisposableVm -Label B -X 540 -Y 140
powershell.exe -NoProfile -STA -File .\scripts\qa-native-desktops.ps1 -DisposableVm -Label C -X 180 -Y 420
```

Choose positions within the actual monitor, not blindly the example coordinates. Keep the fixture processes open throughout each case. PowerShell consoles are not fixtures; minimize them **before** activating Hoek, or launch the fixtures through an approved ordinary test shortcut. Alternatively use distinct empty ordinary GUI test apps, with visual placement evidence only. No script is required to exercise the manual protocol.

Fixture logs are in a per-run file under `%TEMP%\Hoek-native-qa`; compare a fixture against its own pre-activation baseline. A public COM query can return an HRESULT or an unexpected GUID in some configurations. A GUID alone cannot prove a window is pinned; confirm pinned state in Task View. Compare `GetWindowPlacement` normal coordinates only on unchanged topology/DPI; these are workspace coordinates, not screen pixels. DWM cloaking when a desktop is inactive is different from minimizing. A read-only observation is not permission to move/show a window. An event/sample log helps detect persistent and observed transient state changes, but does not prove that no animation occurred between samples; visually observe every transition as well.

## Set-up and baseline

1. Keep Windows taskbar and Task View available. In Task View (Win+Tab) create three native virtual desktops: D1, D2, D3. Put A/B on D1, C/Pinned/Min on D2, leave D3 empty. Use Task View to move known fixtures, not a helper with private desktop COM. Mark `Pinned` **Show this window on all desktops** if that option exists; do not pin PowerShell globally. Minimize Min intentionally while Hoek is inactive. Record membership, placement, normal/minimized state, and native taskbar preference. Use Windows' own desktop switch as baseline; observe normal transition animations and status.
2. Activate Hoek in Stock mode with native workspace backend. Use the Hub/status to record requested/effective chords. If exact stock Win chord registration fails, activate its reported safe fallback (never assume the requested chord worked). Separately qualify `hoek_mod` and `f24_mod` only after opting in; F24 requires a genuine F24-producing device/key supported by test environment, otherwise mark that case BLOCKED. Ensure native emergency quit works before testing logical Mod.
3. For each case, wait for the UI to settle; allow at most 2 s for external Desktop status sampling on a normal idle VM. If VM startup/load makes timing unreliable, mark timing measurement BLOCKED, separately record correctness.

## Matrix A — native virtual desktops (run on each supported Windows 10 and 11 build)

| ID | Action | Required result |
|---|---|---|
| A1 | Activate on D1, inspect D2, return D1. | A/B tile as eligible on D1 only. C stays on D2; Min remains user-minimized; Pinned is not tiled/moved merely because visible on multiple desktops. Windows Task View still shows the real desktop count/order. |
| A2 | With A and B visible tiled in D1, switch D1→D2→D1 using native Win+Ctrl+arrows (RWin in logical LWin mode). Repeat 10 times at normal speed and visually inspect every transition. | Native desktop animation is acceptable; Hoek must not reproduce switches by minimize/unminimize. Previously visible, non-iconic A/B do not become iconic just because D1 is inactive; fixture state/placement is unchanged while inactive. Hoek does not force foreground or re-show inactive windows. Offscreen parked tiles are a separate case and may have Hoek-owned minimize behavior; don't conflate. |
| A3 | Switch from D2 to empty D3 using Win+Tab; return by native shortcut. | Real active index updates even when no foreground app/window event is available; empty desktop stays empty (no leaked windows). Panel reflects actual native workspace within 2 s, no fake slots. |
| A4 | Use effective Hoek workspace chord to select existing desktop 2 and then slot 5 (assuming exactly three initially). | Actual Explorer desktop selection confirmed in Win+Tab; if supported, create only missing slots 4 and 5, select D5. Existing desktop GUIDs/windows remain intact; no deletion/reindex of original desktops. If API unsupported/refuses, clear diagnostic and **no fake workspace or window hiding**. |
| A5 | While D1 active, focus A then effective send-to-workspace 2. | Exactly A moves to the real D2 via supported adapter, no unintended switch if command contract says stay; B stays D1, C/Pinned/Min untouched. Confirm via Win+Tab and fixture membership when visible. |
| A6 | In Task View rename/reorder desktops; create an additional empty desktop, then remove only that synthetic empty desktop. | Panel reports actual current index/count/order and updates after external change; tiling remains keyed to the actual desktop identity rather than shifted index. Hoek does not delete anything itself. |
| A7 | Toggle desktop through Task View while another window is in a user move/resize. | No stale geometry crosses desktop boundary; system-driven layout can resume only when actual current desktop and claimed window membership are proven. |
| A8 | On D2 restore Min manually, then minimize it while current; switch away and return. Run with `prevent_minimize=false`, then true. | False preserves user minimize. True applies only to proven current managed visible tile under configured policy; never unminimizes an inactive/returned/user-minimized window merely because of a desktop switch. |
| A9 | With A on D1 and C on D2 tiled, deactivate while D3 empty is active. | No forced switch/reveal on other desktops. On manual visit, formerly Hoek-owned windows restore original position/size where ownership is provable; user-owned movement/state preserved. Native taskbar remains as baseline. Inaccessible/ambiguous state is explicitly pending, not silently reported restored. |
| A10 | Re-activate after complete deactivation/recovery. | No stale hwnd claims, old layouts, phantom desktops or leftover hotkey registrations. Unsupported build stops before taskbar/wallpaper/window mutation; native desktop controls still work. |

If actual backend support is absent, mark A1–A9 blocked for that build, but still require fail-closed A10. Capture the precise error, build and architecture. Never claim that every Windows 10/11 revision is supported from testing only one.

## Matrix B — keyboard profiles and secure desktop

| ID | Action | Required result |
|---|---|---|
| B1 | Inactive, inspect native Win+L, Win+Tab, Win+arrows and Win+D from baseline. In a Stock-active session compare requested/effective keys. | Native lock and Task View remain usable. Unavailable reserved chords report their actual fallback; no hidden interference with unrelated keys. |
| B2 | Opt in to Hoek LWin profile. Test LeftWin + arrows/digits/D/Enter, repeat held key and release in either order. | Only configured exact logical chords act. No stuck key/extra action after release, and no repeated action from auto-repeat. LWin alone intentionally **does not behave as native Win** in this mode. |
| B3 | Test ordinary typing in own fixture text box; hold RWin and native RWin+Tab, RWin+Ctrl+arrow. Try unrelated ordinary modifier combinations. | No swallowed unmatched input, except deliberately selected LWin itself; native right Win remains usable. No private/real text typed into fixture. |
| B4 | Physically lock the VM using RWin+L, or the native Start menu Lock action; unlock manually. Optionally enter Ctrl+Alt+Del security screen manually, return. | Native lock/security screen works. No Hoek action executes on secure desktop. Opt-in logical session stops/fails closed when regular input desktop is lost, releases hook; no surprise action after unlock. Stock session pauses/resumes as designed, no native desktop switch falsely treated as lock. Never inject secure input. |
| B5 | Switch virtual desktops in logical profile using Hoek+digit and native RWin+Ctrl+arrow. | This is **not** a security desktop switch; logical session stays active. |
| B6 | Opt in to F24 profile, verify real F24 device. Repeat B2–B5 using F24 as modifier. | Both Win keys retain native behavior. F24-only profile does not invent an F24 signal or claim native reserved keys. |
| B7 | While an unrelated modifier is already held, activate logical session through ordinary UI, then release; perform one valid chord. Repeat with selected mod pre-held only if physically feasible. | No spurious startup action; pre-existing key-up is not swallowed if key-down was not owned. Normal chord works after release. |
| B8 | Normal Deactivate using Hub or independent native emergency quit. | All hook state and registered hotkeys released, both Win keys fully native again; no background keyboard service remains. |
| B9 | Simulated conflict with an already claimed ordinary shortcut in a controlled VM (optional). Use inactive `--check-hotkeys`. | Actual collisions are reported; registration probe releases temporary keys and never moves windows. Hook failure status is honest: effective stock/native fallback only where supported, custom logical binding unavailable rather than rewritten. OS may silently remove a low-level hook, so an installed status does **not** prove future delivery. |

For LWin logical profile, do not claim LWin+L can lock Windows: LWin is intentionally consumed. Use RWin+L or Start Lock. Test a real RWin key; laptops without one should qualify using F24 profile or mark RWin case blocked. Ctrl+Alt+Del is never remapped.

## Matrix C — monitor bars (0.2 Phase A; native taskbar kept)

Run at least **one-monitor**, **two-monitor same DPI**, **two-monitor mixed DPI** (100% + 150% or native supported equivalents), and **negative virtual desktop coordinate** topology. Use VM/hypervisor display configuration or Windows Settings by hand. Record initial work areas and final visually accepted AppBar locations.

| ID | Action | Required result |
|---|---|---|
| C1 | Enable scope=all, configure two displays, activate. | One panel host process, a visible bar on each enabled monitor, no duplicate primary host. Native taskbars remain unchanged on every monitor. Work area respects every successfully reserved bar; A/B/C fit monitor bounds without covering bars. |
| C2 | Switch D1↔D2 with fixtures on both monitors, external Win+Tab empty desktop. | Each panel reports one global native active workspace consistently; only per-monitor layout/placement varies. Actual bar geometry stable; no cross-desktop window leakage. |
| C3 | Change primary display in Windows Settings without unplugging monitors. | Stable host identity survives topology update, correct primary semantics and per-output bounds; no orphan AppBars, stale reservations or duplicate bars. Graceful fail-closed host shutdown is acceptable if explicitly reported, rather than silently abandoning bars. |
| C4 | Disconnect secondary display through hypervisor or Settings; then reattach and repeat. | Removed output's reservation/window is disposed. Surviving panel stays valid, or host exits cleanly. Re-attached monitor gets exactly one eligible bar. No forced native taskbar hide, no persistent work area changes, no arbitrary movement of user-controlled windows. |
| C5 | Change scaling/resolution in Windows Settings, including negative-origin topology. | Recompute geometry in actual monitor/work-area coordinates; correct DPI and panel size, no clipped controls, no bar drawn off-monitor. Original restore is judged on unchanged topology only; on changed topology no unsafe offscreen restoration. Pending recovery must be explicit. |
| C6 | Try configuration combining scope=all or additional panels with taskbar replacement. | Invalid combination rejected before native taskbar mutation. Single-monitor replacement remains separately gated (existing VM QA), not exercised by enabling all-scope. |
| C7 | Deactivate from current display while another display's panel is running. | All Hoek bars removed by one host shutdown, all owned AppBar reservations removed before managed geometry restore. Taskbar native preference unchanged. No orphan secondary-only host. |
| C8 | Controlled Hoek **panel-only** exit/crash using Task Manager on exact Hoek panel PID, after clean snapshot; with taskbars kept. | No lost native taskbar; all AppBars gone or explicitly recovered. A healthy daemon must not silently report an existing ready multi-bar host after it is gone. If layout requires recovery, report and deactivate. No force-killing Explorer or fixtures. |
| C9 | Controlled exact Hoek daemon exit/crash using Task Manager after clean snapshot (optional, approved fault-injection case only). | Panel attached to daemon exits/removes its own reservations. Restore via documented inactive recovery, identity-checked, with no mass show/unminimize on uncertainty. VM ends in a safe state or reports unresolved journal. Revert afterward. |

## Baseline resource and transition measurement

With same VM, baseline native desktop and then Hoek active, use Task Manager/Performance Monitor to record Hoek processes' CPU and working set over five idle minutes, during 10 manual switches and during two-display reconfiguration. Record VM load/build; fixture logger is test-only and uses its own 250 ms sample interval (exclude fixture CPU from Hoek totals). Check that idle native status sampling does not cause repeated geometry changes, flicker or persistent high CPU. Report observed distribution or samples, not a universal performance claim. Run without fixtures for the idle measurement if desired. Neither CI nor source review proves interactive latency.

## Evidence template

```text
Commit / artifact SHA256 / signing & Defender review:
Windows edition/version/build/UBR:
VM / architecture / monitors, coordinates,DPI:
Profile / backend / requested→effective chords:
Native taskbar baseline:
Case ID:
Result PASS|FAIL|BLOCKED|NOT RUN:
Observed behavior & timestamps:
Synthetic fixture evidence (local rows/frames):
Recovery / post-deactivation state:
```

Official API references: [IVirtualDesktopManager](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-ivirtualdesktopmanager), [GetWindowDesktopId](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-ivirtualdesktopmanager-getwindowdesktopid), [IsWindowOnCurrentVirtualDesktop](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-ivirtualdesktopmanager-iswindowoncurrentvirtualdesktop), [GetWindowPlacement](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-getwindowplacement), [DwmGetWindowAttribute](https://learn.microsoft.com/windows/win32/api/dwmapi/nf-dwmapi-dwmgetwindowattribute), [Windows Task View/virtual desktops](https://support.microsoft.com/en-us/windows/experience/how-to-multitask-in-windows). The fixture uses only public read-only APIs; real desktop creation/switching is performed by the tester/Hoek, not the QA harness.
