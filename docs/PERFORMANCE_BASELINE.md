# Pure layout performance baseline (0.1.6)

This is the first **algorithm-only** measurement, not a Windows desktop or resource-usage claim.

## Reproduction and scope

- Base source commit: `d38d8da955484bdeed06d58deeb910faa6fe5b1b` (0.1.5), isolated QA copy with 0.1.6 version-only Cargo manifests and additive configuration/geometry tests and benchmark. Benchmark source Git blob: `db1a6faa3865e75aa552500b63c2b567815c2e74`.
- Environment observed: x86-64 Linux, kernel 6.18.64, AMD EPYC 9V74 80-Core Processor (reported host CPU model), 9 logical CPUs available according to `nproc`. Shared cloud environment, not dedicated hardware or the target ThinkPad.
- Rust 1.100.1, commit `20ddd01716a87c0fcf06ae4752d85a4abc15bcdf`, release profile (thin LTO).
- Run from a reviewed source checkout: `cargo run -p hoek-core --release --example layout_bench --locked`.
- Each scenario warms up 200 times and measures 2,000 iterations using `Instant` and `black_box`. Fixed physical work area 2560×1440 at (-2560,-180), 8px gap and 48% requested width. The mixed workload stacks every fourth window. Focus target sequence uses a fixed seed. Stable means placements/camera only; focus means focus selection plus placements/camera. Nearest-rank percentiles. Values below are observed microseconds (converted from nanoseconds), not averages of multiple machines/runs.

## Measured output

| Windows | Workload | Stable p50 / p95 / p99 (µs) | Focus p50 / p95 / p99 (µs) |
| ---: | :--- | ---: | ---: |
| 1 | Unstacked | 0.100 / 0.140 / 0.170 | 0.100 / 0.101 / 0.150 |
| 1 | Mixed | 0.100 / 0.141 / 0.170 | 0.100 / 0.130 / 0.170 |
| 8 | Unstacked | 0.291 / 0.301 / 0.481 | 0.300 / 0.311 / 0.431 |
| 8 | Mixed | 0.250 / 0.351 / 0.531 | 0.250 / 0.261 / 0.291 |
| 32 | Unstacked | 0.921 / 0.931 / 1.682 | 0.952 / 1.012 / 1.743 |
| 32 | Mixed | 0.741 / 0.752 / 1.292 | 0.791 / 0.862 / 1.602 |
| 128 | Unstacked | 3.636 / 5.899 / 62.193 | 3.675 / 4.577 / 35.093 |
| 128 | Mixed | 2.984 / 3.125 / 25.679 | 3.044 / 3.465 / 31.898 |
| 512 | Unstacked | 13.801 / 34.692 / 110.617 | 14.021 / 34.462 / 142.424 |
| 512 | Mixed | 10.797 / 24.728 / 99.510 | 10.987 / 28.823 / 202.586 |
| 2048 | Unstacked | 53.050 / 285.992 / 957.966 | 56.105 / 170.027 / 572.213 |
| 2048 | Mixed | 42.013 / 188.515 / 555.528 | 45.088 / 167.272 / 344.410 |

Worst individual observation: 20.357 ms (2048 unstacked, focus case); outliers are visible on the shared machine. These single-run results do not prove a hard bound or a speedup over another window manager. New 0.1.6 QA tests passed: 39/39 configuration tests and 21/21 core tests in this Linux copy.

## What remains unmeasured

This example does not call Win32, enumerate windows, manage virtual desktops, exercise DWM, render panels, launch programs, touch the desktop, or measure hooks, process startup, power, idle CPU, working-set memory, GPU use, visible latency or interactivity. It is not proof of AV clearance or live Windows compatibility.

For future Windows 10/11 acceptance, use reviewed artifacts in disposable VMs and a representative ThinkPad, record OS/build, CPU/GPU, resolution/scaling and window mix, capture baseline and repeated comparable measurements with Hoek off/on, and report idle CPU, private working set, GPU use, focus-to-visible latency, cold launch and hotplug/desktop-switch responsiveness. Keep outliers, report sample counts, median/p95/p99 and measurement method. Use the existing compatibility/VM QA gates; no real desktop performance claim before those measurements exist.
