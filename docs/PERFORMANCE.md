# Hoek performance verification (0.1.6 proposal)

This is a measurement procedure, not a performance result. Run against a
reviewed, exact commit and normal release configuration on a disposable/test
Windows installation, not an unattended user's PC. Do not execute a
quarantined or unreviewed installer, change antivirus policy, or transmit
recordings/counter data automatically. Preserve the normal Explorer session.

## Pure geometry benchmark

```text
cargo test -p hoek-core --locked
cargo run -p hoek-core --locked --release --example layout_bench
```

The example creates deterministic layouts of 1, 8, 32, 128, 512 and 2048
synthetic windows, with single-window columns and mixed stacks. It warms up,
then records 2,000 individually timed samples of unchanged-camera geometry
and separately 2,000 focus-jump + geometry events. CSV columns give p50/p95/p99
and maximum latency in nanoseconds. The complete placement allocation and
destruction are included. Setup is outside timed intervals. It uses no native
windows, DPI API, network or hooks. The 2048-window case is a stress test,
not a representative desktop.

Run three or more independent repetitions on the same host and compare
median p95 for each case against the previous commit. Record Rust version,
target, optimization profile, CPU/power mode, build fingerprint, and any
competing load. Do not compare debug and release builds or gate noisy CI on
a single elapsed time. Inspect growth with count (the camera selection should
be linear); perf thresholds should be based on measured baseline and a chosen
target device, not invented speed claims. Allocations and timer overhead
affect the smallest cases; pure geometry does not measure Windows transitions.

## GUI resource measurement

On fixed Win10 and Win11 VM snapshots or an explicitly approved test device:

1. Record OS build/revision, monitor resolution/scale/positions, VM graphics
   vs physical hardware, CPU/core count, memory and power mode. Use staged
   exact reviewed release binaries. Keep normal Defender protections enabled.
   Capture native desktop baseline before activation, including Taskbar,
   wallpaper, virtual desktop order, and app placements.
2. Run the same 60-second baseline workload without Hoek. Record app set:
   10 deterministic test windows (e.g. empty local documents and Explorer
   sample directories); no real user content. Run idle, focused keyboard
   moves, horizontal scrolling, resizing, and native virtual desktop
   switches separately. Repeat each case at least three times.
3. Activate Hoek once. Verify successful startup and all real desktop
   identities. Let startup settle for 30 seconds; measure cold startup as a
   separate event. Record resource counters every second for 60 seconds
   while idle, then each repeatable workload. Enumerate only processes
   belonging to the exact installed Hoek directory; include daemon, panel
   and any hub/updater processes actually active. Verify process image paths
   before recording IDs. If a process restarts, stop the sample and label it
   separately rather than silently using a reused PID.
4. Record each process's cumulative CPU seconds, working-set bytes,
   private-memory bytes, thread count and handle count. PowerShell's
   `Get-Process -Id <verified-PID>` exposes these fields as `CPU`,
   `WorkingSet64`, `PrivateMemorySize64`, `Threads.Count`,
   `HandleCount`. Use a stopwatch or actual sample timestamp, not a fixed
   sleep assumption. For a stable process set, summed CPU delta divided by
   elapsed wall seconds gives cores-equivalent CPU load; divide again by the
   logical processor count for machine capacity percentage. Sum private bytes
   for the Hoek set; summed working set can double-count shared pages. Record
   the same baseline system and Explorer/DWM counters separately. Do not
   claim replacing the shell or reducing total Windows resource use merely
   because Hoek itself is small.
5. For actual responsiveness, measure key press to the final visual frame
   with a fixed frame-rate local recording of synthetic windows, or
   foreground app-marker timestamps in a controlled harness. Include native
   Windows virtual desktop animation, DWM and rendering delay for
   end-to-end comparisons; do not subtract them and claim the remainder is
   user-perceived latency. Record frame quantization error and separate
   input-to-first-visible-response from input-to-final-settled-frame.
   Optional process-internal profiling can separately timestamp receipt of
   an existing Hoek command, layout completion, and placement submission /
   acknowledgement in a local test build. No new persistent input
   interception, screen capture, network or data upload is required.
6. Test unchanged-camera and focus behavior on physical work areas from
   adjacent displays at mixed 100/125/150/200% DPI, negative virtual-screen
   origins and changing work area. No tile should bleed onto a different
   monitor, be clipped unexpectedly, or lose focus solely on a DPI/work-area
   update. Core tests cover geometry in physical pixels only, not DPI
   virtualization, HWND anchoring, or DWM frame conversion. Compare actual
   Win32 visible frame bounds to expected physical rectangles.
7. For native virtual desktops, move a verified current test window only on
   explicit commands, switch away and back using both Hoek and OS shortcuts,
   and reorder real desktops externally. Verify layout and focused row
   state follow GUID identity rather than slot index; existing pinned,
   floating and unrelated windows are not mutated. A supported build must
   not silently hide/minimize windows to simulate desktop switches. Treat
   unsupported/unverified build diagnostics as a correct refusal, not a
   successful compatibility test.
8. Deactivate Hoek; verify native taskbar/work area, wallpaper,
   initial window states and placements where recoverable, and normal native
   desktop navigation. Retain any unresolved journal, report it, and stop.
   Check idle worker processes exited. Run crash-recovery case only after
   successful ordinary deactivation and explicit recovery on the test
   snapshot. No forced recovery experiments on unrelated apps or user
   desktops.

## Reporting template

| Trial / workload | Build + OS | Samples | CPU cores-equiv | Private MB (sum) | Working set MB (sum) | Handles / threads | First response p50/p95 | Settled p50/p95 | Correctness / notes |
|---|---|---:|---:|---:|---:|---|---|---|---|
| Baseline idle | | | | | | | n/a | n/a | |
| Hoek idle | | | | | | | n/a | n/a | |
| Focus/layout | | | | | | | | | |
| Scroll/resize | | | | | | | | | |
| Native desktop switch | | | | | | | | | |
| Deactivate/rollback | | | | | | | | | |

A lower median alone does not establish a regression fix. Verify tail
latency, no steadily rising memory/handle counts across repetitions,
no stuck or hidden windows, and unchanged native system behavior after
deactivation. Publish results only after reproducing on the actual
supported Windows build(s), with exact build and measurement method.
