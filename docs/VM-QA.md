# Hoek — repeatable interactive Windows VM QA

**Safety gate:** this is a source-only, opt-in manual procedure. It is not a workaround for Windows Defender, and it does not mark a release clean. Do not execute Hoek, its installer or its updates while a detection is unresolved. Do not restore quarantined files, disable protection, alter exclusions, use a real user's desktop, or run these tests on an unreviewed build.

## Test environment and preflight

Prepare two fresh, disposable **Windows 10 x64 and Windows 11 x64 VMs** with snapshots and a sacrificial local account. Do not copy real accounts, browser profiles, documents, or credentials into either VM. Keep Defender running normally with current security intelligence. Review the exact product bytes independently before using them here, per [RELEASES](RELEASES.md). A successful CI smoke test or an identical SHA-256 by itself is **not** anti-malware clearance.

The test operator must know the 40-character source commit, the independently reviewed Setup and portable ZIP SHA-256 pair, and a non-personal review reference (e.g. internal QA issue ID and scan date/analyst case). Use the matching extracted portable build only after review. Do not trust a hash solely because the package contains it. Start with stock config or a separately documented isolated VM config; do not overwrite a real profile.

From the repo checkout, start Windows PowerShell or pwsh on the VM. Scripts are not part of the end-user release. Follow the normal VM's PowerShell execution policy; do not weaken that policy to run the test.

```powershell
.\scripts\qa-preflight.ps1 -ConfirmDisposableVm -ConfirmIndependentReview `
  -SetupPath C:\QA\Hoek-Setup.exe -ZipPath C:\QA\hoek-windows-x64.zip `
  -SourceCommit '<reviewed full commit SHA>' `
  -ReviewedSetupSha256 '<reviewed 64-digit hash>' `
  -ReviewedZipSha256 '<reviewed 64-digit hash>' `
  -ReviewReference '<non-personal review ticket/date>' `
  -ReportPath C:\QA\preflight.json

powershell.exe -STA -NoProfile -File .\scripts\qa-desktop.ps1 `
  -ConfirmDisposableVm -ConfirmReviewedArtifacts `
  -PreflightReport C:\QA\preflight.json -ReportPath C:\QA\desktop.ndjson
```

The preflight validates both file hashes, records source/version/Defender status and rejects stale definitions or inactive protection. It does **not** scan, validate the human's declaration, prove VM isolation, or launch any executable. Do not attach this report to a security submission without reviewing it. The report omits account name, other processes, file locations, and private window content. Use absolute paths on the disposable VM's fixed local drive; network/removable paths are rejected. Output files must not already exist. Rerun preflight for each build/VM.

## Interactive checkpoints

The second script creates two plain synthetic windows A/B and a control window. It never injects keystrokes, runs Hoek, launches the installer, writes taskbar/wallpaper settings, records screenshots, or reads application content. It samples only its own window rectangles/state, whether a dummy is foreground, current taskbar flags and a hash of the current wallpaper path (not pixels or raw path). It requires a fresh preflight (within 12 hours) and active Defender.

Select a checkpoint and click **Capture after delay**. During the four-second delay, manually use the actual hotkey/action being tested; do not click the control window again until sampling has finished. The control window will itself be tiled/parked; return to its workspace using the documented keys if it disappears. Use a single-monitor VM first; record display size and DPI manually. The control window's third column means the dummy windows may scroll off-screen according to policy; read the actual positions instead of expecting all columns onscreen at once.

| Checkpoint | Operator action and expected result |
|---|---|
| Baseline | Before opening reviewed Hoek, capture A and B visible and not minimized, after placing them separately and recording initial taskbar/wallpaper. A baseline can be taken only once per run. |
| Tiled | Manually start the reviewed build using its documented Start/CLI action. Confirm existing A/B and control arrange without blocking unrelated shell behavior; select Tiled and capture. |
| Focus-A and Focus-B | Align column order first. Arm the relevant checkpoint; use the documented focus hotkey to reach the intended dummy rather than clicking that window after the shortcut. Each measured observation should be True. |
| Workspace-2 | Arm checkpoint, then use Win+2 (or current configured binding) to switch from workspace 1 to 2. Verify A/B are no longer in the active workspace, even if parked rather than hidden. Return to workspace 1 manually so the control is visible again. |
| Workspace-1 | Arm checkpoint and switch 2→1 during sampling, or return to workspace 1 and capture. Verify correct restoration of visible dummy column/focus, no duplicate windows. |
| Minimize-A | With `layout.prevent_minimize=true`, arm capture, click Minimize on synthetic tiled A; it must not remain minimized when measured. If a custom configuration intentionally disables prevention, record alternate expectation rather than treating the boolean as policy-agnostic. Also test a floating window separately. |
| Deactivate-1 | While Hoek is active, arm capture, use Deactivate in the Hoek hub (Start → Hoek → Hoek), the enabled panel, or the documented emergency CLI while the VM is in workspace 1. Wait for normal restoration. If it takes longer than delay, recapture this step after completion. |
| Deactivate-2 | Repeat Deactivate when already inactive; expect no additional changes. Compare snapshot to baseline. |

The report provides limited automated observations for focus and minimize only, after human input; a manual click could cause the same foreground state, so it is not proof of correct hotkey delivery. The restoration check compares both dummy rectangles (default tolerance ±4 physical pixels), visibility, minimized state, taskbar state flags and wallpaper-path fingerprints to baseline. A failed/inconclusive comparison requires investigation, not suppressing checks or increasing tolerance until it passes. Path hashing cannot prove wallpaper image content, monitor-specific wallpaper restoration, or exact Explorer on-screen behavior. Record visual panel/taskbar behavior manually. On HiDPI, a rectangle mismatch may reflect DPI virtualization rather than actual failure; record scale and reproduce with matching settings.

## Additional manual matrix (run per available config)

1. Stock minimal config: native Windows taskbar stays untouched; Hoek panel disabled, no wallpaper replacement. Verify Win+arrows and Win+1…9 registration and fallback when Windows reserves them; native/third-party shortcuts not overridden silently. Check Win+Enter. Refer to [COMPATIBILITY](COMPATIBILITY.md) for precise current config and recovery commands.
2. Opt-in bottom panel: verify workspace status reflects actual workspaces. When enabling reversible taskbar auto-hide, first capture baseline, then check only one persistent panel, usable Windows auto-hide/edge interaction, working Start/menu/system tray. Deactivate restores original taskbar setting.
3. Opt-in bundled wallpaper: choose graphite/amber/monolith. Verify selected wallpaper appears; Deactivate restores prior user setting. Apply manual wallpaper/auto-hide change while session is active, if supported by current recovery design, and record whether it is deliberately preserved rather than overwritten.
4. Floating vs tiled and prevent-minimize enabled/disabled. Verify expected policy, internal workspace parking and fullscreen windows; close only your synthetic windows. Avoid elevated windows unless a disposable VM test explicitly covers that case.
5. Controlled crash/recovery: snapshot disposable VM first; use exact documented recovery procedure for test session. Record original settings, whether Hoek restores or offers safe explicit restoration, and whether a second recovery repeats without damage. Do not attempt on real desktop. No test script deliberately crashes/terminates Hoek.
6. Two monitor, disconnect/reconnect, Explorer restart, integrated-GPU performance, 100/125/150% DPI, actual VS Code/Zed/Firefox/Chrome in fresh profiles: separate manual test rows. Only report application/generic state from a sacrificial profile. No claims of compatibility or performance before execution.

## 0.1.4 acceptance: launcher chord + reversible native taskbar replacement

Run these cases only on a fresh, isolated Win10 x64 and Win11 x64 VM and only after the **exact 0.1.4 candidate's** independent review. This is a pending acceptance matrix, not a claim that the features have passed on either desktop OS. Perform each configuration on a fresh Hoek session with the synthetic QA windows; preserve the real Windows shell. Keep a second way to open the Hoek hub and its direct documented emergency CLI available before testing hidden taskbars.

### Win+D launcher

| Case | Expected, observable result |
|---|---|
| Baseline inactive | In the normal untouched desktop, verify native Win+D Show Desktop works on the synthetic windows; press it again to return. Record whether Windows/another app already owns this shortcut. |
| Stock active | Run `--check-hotkeys` while Hoek is inactive, then activate and inspect the hub's actual requested/registered chord status. Test Win+D manually rather than clicking Apps. If registered, it opens/focuses the Hoek launcher without an extra resident instance or a hidden native key interception. Record actual behavior and whether the system action also occurs unexpectedly. |
| RegisterHotKey conflict | If Windows rejects the stock Win+D registration with error 1409, the configured stock fallback is Mod+Space (default Mod=Win+Ctrl+Alt), only if the fallback does not conflict with requested or selected chords. Test that actual chord. The hub/check report must clearly identify fallback/conflict; no key injection and no hook to steal a reserved chord. Record exact registration outcome; do not claim Win+D works if only fallback works. |
| Custom keymap | Use a separate test config with a nonstock Mod/profile or explicit different launcher chord. Verify legacy/custom binding remains respected, no implicit rewriting of the user's config. Optional disabled/conflicting launcher binding must not falsely show as registered. Safe Deactivate remains available. |
| Repetition / focus | Open via actual registered chord, search for a harmless installed test shortcut, dismiss with Esc, and repeat 10 times. No duplicate window, no unwanted launch when dismissed, no stale focus on the launcher; check both with stock panel disabled and with opt-in lower panel. |
| Return to native desktop | Deactivate using hub/CLI, repeat Deactivate, and retest native Win+D. The Hoek chord must no longer be registered and native Show Desktop must work as before. If Windows itself changed its reservation during the test, report inconclusive rather than claiming release safety. |

Do not force a global shell chord through a hook, registry rewrite or key-injection helper merely to make this matrix green. Test real registration on both OS versions; native conflicts are legitimate, visible outcomes.

### Lower panel and actual taskbar hide

Test default, auto-hide compatibility mode and real hide separately. The Hoek AppBar is primary-monitor-only; it does not pretend to be a complete native system tray, notifications or Explorer replacement.

| Test configuration | Acceptance criteria |
|---|---|
| Default / stock | Panel disabled and `desktop.replace_taskbar=false`. Windows tray, Start, notifications, shell taskbar location/visibility and its auto-hide preference remain untouched. |
| Enabled bottom panel, not replacing | `[panel] enabled=true; edge="bottom"`, `[desktop] replace_taskbar=false`. Hoek renders a lower AppBar, only on the primary display, with real workspace status; native shell remains as configured. If both bars are visible by design, this mode is not full replacement. |
| Explicit legacy replacement | Enabled lower panel + `desktop.replace_taskbar=true; taskbar_mode="auto_hide"`. Existing supported reversible auto-hide behavior. Do not confuse transient edge reveal with a fully hidden native taskbar. Deactivate restores original auto-hide preference. |
| Explicit full hide | Enabled lower panel + `desktop.replace_taskbar=true; taskbar_mode="hide"`. Only after the Hoek lower AppBar is ready and recovery state prepared, the known native taskbar windows are hidden, not just auto-hidden, and the custom primary lower panel remains available. Move pointer to every screen edge and verify native taskbar does not pop back merely because of auto-hide. The normal Windows shell and Start remain usable through supported controls; unsupported native tray functions are not promised by Hoek. Record original and actual work area; check that tiled windows do not overlap Hoek's panel or leave a stale reserved strip. |
| Invalid/unsafe config | Replacement without an enabled bottom panel or unknown mode must be rejected (no native taskbar changes). Missing/failed AppBar or a shell identity/visibility verification failure must abort or roll back the hide operation, not silently report successful replacement. Incomplete recovery remains explicit and blocks unsafe replacement/uninstall. |

Use baseline auto-hide **off and on** (separate VM sessions); the actual before/after state matters. The synthetic harness records ABM_GETSTATE flags and dummy rectangles only. Those flags cannot prove full native-window visibility. For each test, manually observe **each display's actual native taskbar visibility**, custom panel visibility, edge reveal, and work area; no private desktop screenshots are needed. Record whether secondary native taskbars were enabled in Settings before activation.

#### Multiple displays, Explorer restart and recovery

1. **Two monitors**: with secondary native taskbars enabled, record original primary and secondary taskbars/auto-hide/position and work-area bounds. Apply full hide; verify only the captured, identity-verified original shell taskbar windows are hidden, with the custom lower AppBar on primary. Deactivate: restore each original shell taskbar to its own recorded visibility, no duplicated panel/stale work area, unchanged user shell settings. Repeat with differing display scaling and with secondary taskbars disabled.
2. **Topology change**: on the disposable VM, disconnect/reconnect a secondary display or change display topology. Newly created/unrecognized taskbar windows must not be re-hidden automatically. Report any temporarily safe coexistence of native bar and Hoek panel; correctness is restoration and an explicit degraded state, not hiding every new window. Verify no unrelated windows are changed based on an old HWND.
3. **Explorer restart**: while full hide is active, use Task Manager's standard “Restart” action on Windows Explorer in the disposable VM. New Explorer instances/taskbar HWNDs must remain untouched, not re-hidden by a timer. Hoek must not treat a recycled HWND as the earlier shell identity. If the panel can no longer guarantee replacement, report the degraded/rolled-back state; never silently claim a full replacement. On Deactivate or explicit recovery, do not overwrite new Explorer/user settings blindly. Re-activate only after returning to a known safe baseline.
4. **Daemon/panel lifecycle and crash**: first prove normal Deactivate and the emergency CLI restore both displays. Then take a VM snapshot. For a controlled daemon-exit test, use only the specifically identified sacrificial Hoek session on the disposable VM; the panel should detect the verified exit, remove its own AppBar, and then invoke guarded shell-only orphan recovery. Verify native taskbar visibility/work area restored without closing unrelated dummy/app windows; any remaining window/wallpaper recovery is handled by the documented broader inactive `--recover`. The internal `--recover-taskbar-if-orphan` helper must no-op if an active session owns the lease; never use it to bypass the active manager. If a recovery cannot establish original identity/state, report and stop rather than forcing visibility or deleting durable recovery information.
5. **Failure and retry**: exercise a VM case where the panel reservation or shell hide cannot be acquired. Confirm partial operations are rolled back before returning error; no invisible native taskbar with no usable Hoek recovery route. Use observed status and the supported Deactivate/Recover commands after the session is inactive. Repeat the command to verify idempotence; test fresh activation only after recovery is confirmed. Do not manufacture failures by changing antivirus settings, killing Explorer on a real PC, editing live shell registry, or manually deleting recovery data.
6. **Upgrade/uninstall after interruption**: in the disposable VM and with a separately reviewed same-version/upgrade package, observe that an unresolved restoration error prevents file deletion/replacement. A safe uninstall/upgrade requires successful recovery, keeps user config and the recovery tools/assets on failure, and never force-terminates other processes. Existing CI negative fixtures test missing recovery executable; the real shell-state scenario still requires VM execution.

| Per-display / shell checkpoint | Before | Active hide | After Deactivate / recovery |
|---|---|---|---|
| Primary native taskbar actual visibility, edge reveal | | | |
| Secondary native taskbar(s) actual visibility, edge reveal | | | |
| Native auto-hide setting/ABM state | | | |
| Hoek primary lower bar visible, workspace status | | | |
| Usable work area, no stale AppBar reserved space | | | |
| Explorer restarted or topology changed? new shell HWNDs untouched? | | | |
| Launcher actual chord/no duplicate instance; native Start usable | | | |
| Recovery status/error, pending journal preserved if unresolved | | | |

Do not mark 0.1.4 complete from compiler/unit/installer smoke alone. A fully green source CI does not establish real shell takeover, multi-display restoration, reserved hotkey registration or antivirus clearance.

## Test record (one report per build and OS)

| Item | Result |
|---|---|
| UTC date, exact commit and verified Setup/ZIP hash pair | |
| Reviewer reference, VM build/edition, Defender engine & definition versions | |
| VM snapshot ID (non-personal), display topology and scaling | |
| Config/profile, expected shortcuts and taskbar/wallpaper options | |
| Each checkpoint status + manual observation | |
| Deactivate-1/-2 restore result per dummy/taskbar/wallpaper, any discrepancy | |
| Additional manual matrix rows: pass / fail / incomplete, reproduction steps | |
| Evidence: preflight JSON and desktop NDJSON (review before sharing) | |

Only close the harness after finishing normal Deactivate. Closing it disposes its own synthetic forms, not Hoek or anyone else's windows. If a step breaks, leave the VM isolated, record the checkpoint, then revert the VM snapshot. If there is a Defender alert at any point, stop testing, preserve the detection name/time/hash and follow [RELEASES](RELEASES.md). This harness does not provide AV clearance or authorize publishing. Actual Windows 10/11 interactive runs remain pending until performed in an independently reviewed build.
