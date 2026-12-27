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
