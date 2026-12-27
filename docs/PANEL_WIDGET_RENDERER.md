# Future 3.x panel widget renderer — first bounded slice

**Source-only / not wired into 0.3.x or any production process.** Built on the exact tested declarative module manifest schema `d415d5f676ab705d4de386244426ce1e37b5ff87`. Five built-in label/status renderers only. This is an inert in-process geometry/text draw-plan implementation, not a plugin host, package installer, parser, network client, script runtime, executable/DLL loader, resource monitor or new system-control API.

## Trust boundary

`WidgetEngine::new(host_epoch)` registers a single compiled `hoek.panel` manifest internally. It uses exact compile-time values, core `module_manifest::validate` and an externally fixed BuiltIn policy with only Render, DesktopSummary, LayoutSummary, HealthSummary, LocalClock and BatteryStatus capabilities. Dependency initialization order is validated; visual order is independently sorted by placement, order, stable module ID. The one in-pack graphite theme resolves through the core manifest's theme validator. No theme or origin can be supplied by a caller in this slice. No icons, external assets, URLs, paths, actions, interaction, arbitrary text, launcher catalog entries or CPU/memory resource capabilities. External pack registration is rejected **even if a typed data-only manifest is structurally valid**; a spoofed built-in namespace/name is also rejected, not blessed by the schema. No untrusted file parsing is implemented.

The future host supplies a private typed `ReadOnlyContext` from its already authenticated/local panel adapter. The type itself does not authenticate origin: generate the nonzero epoch and monotonically increasing revision in the owning panel, never accept them from arbitrary manifest or raw IPC data. Manager data must be sourced from a verified controller/native-desktop summary, without window titles, process names, HWNDs, paths or private content. Clock/battery come from already observed local trusted state. Nothing here queries OS/network/resources. Bounds require actual sane date/time, battery percent 0–100, desktop count 1–256 with active index in range, bounded managed count, and no desktop/managed facts when controller unavailable. A missing fact is explicitly unavailable rather than a made-up value. The controller label means connection verified or a real diagnostic status, not proof the system is healthy. Do not infer metrics from an app name.

`update_context` accepts strictly newer same-epoch snapshots; exact repeated current snapshot is inert. Same-revision different facts, regressions, different epochs or malformed values revoke the current view, discard old dynamic facts and keep only revision high-water mark. `mark_stale` explicitly revokes on unverified data. Require a strictly newer accepted same-epoch snapshot to recover; a new authenticated panel lifetime creates a new engine. Call `plan` and clear/repaint the prior module regions **immediately** on revoke/error; never retain an old draw plan in the native renderer. If only manager disconnects, a new context with unavailable controller/no manager facts may preserve independently verified local clock and battery.

## Widget visuals and geometry

| Compiled ID suffix | Source | Placement/order | Visible text example |
|---|---|---|---|
| desktops | Native desktop summary | left / 10 | D 12/19 |
| managed | Active desktop managed count | center / 10 | Managed 6 |
| controller | Verified controller status | center / 20 | Controller linked |
| battery | Battery status | right / 10 | BAT 14% |
| clock | Local time | right / 20 | 18:40 |

The values are examples, not current live data. The actual clock includes the date in its accessible description. A machine without a reported battery omits that widget. Unknown values show a muted dash, degraded/low-battery state uses a warning color **and textual/numeric state**. Labels are generated from bounded typed facts; there is no user-supplied format or template language. No widget is clickable; existing panel controls remain separate.

`WidgetAreas` are already verified signed physical rectangles for the bottom panel and three disjoint **free** regions, supplied by the owning panel after reserving Apps, Deactivate and any existing indicators. No AppBar work-area manipulation here, no auto replacement, no stretching into another area or adding a second bar. Do not duplicate existing controls: host chooses either native built-in indicators or the declarative renderer's allocated free strip, not both in the same slot. Current schema names BottomLeft/Center/Right; top-edge mapping is not supported by this slice.

Each fixed widget receives its schema min/max width, padding/gap and resolved graphite colors/physical font size. DIP converted once using actual per-panel DPI (48–768); inside rectangles bounded, no overlap. Under pressure lower-priority widgets are omitted deterministically within their own group (clock before battery, controller before managed count); no false/missing controls or overlap. Width is bounded by the compiled maximum. Actual D2D text measurement/ellipsis and native accessibility implementation remain future integration; the plan supplies full bounded accessible names and precise text rectangles. For unknown/stale context or failed compiled registration, only a static safe fallback label if a free slot fits; otherwise omit. Invalid geometry/DPI returns an error and revokes the cached plan. Existing panel rendering and Deactivate must stay available.

`WidgetEngine::plan(areas,dpi)` returns a bounded `WidgetFrame` of text-only draw descriptors (size, text rect, RGB foreground/background, explicit font em size in **physical pixels**, status), availability, omitted/absent counts and `changed` indicator. It allocates at most five items and has no timer/listener. Call only on relevant existing local context/DPI/geometry changes. Identical rendered content returns changed=false even when a trusted revision advances, enabling existing event-driven D2D painting. Native renderer clips/ellipsizes to text rect and uses 96 target DPI physical units or converts once to DIP; do not scale twice. This prototype does not paint native windows, allocate GPU resources, implement UIA, or claim runtime performance/compatibility. The compiled graphite theme is isolated; integrating it cannot silently rewrite the user's current theme.

## Future 0.5.1 fixed widget presentation preferences

The typed config field `[panel] widgets` is separate from the compiled manifest. Omitting it retains all current defaults. For example:

```toml
[panel]
widgets = ["workspaces", "controller", "managed_count", "clock", "battery"]
```

Allowed IDs are `workspaces` (left), `managed_count` and `controller` (center), `battery` and `clock` (right). The list is the order **within fixed groups**, not arbitrary screen positioning. There are at most five unique items, unknown/duplicate/cross-group entries fail validation. Omit an item to disable it; explicit `widgets = []` disables the optional module strip, including preserved wide workspace pills on bottom panels. Native Apps, Deactivate, host date and focus caption remain outside the preference and cannot be disabled or moved through it. Top-edge panels retain their previous native status layout because the schema's module placements are bottom-only; on mixed-edge setups this preference applies to bottom panel(s).

Native renderer consumes the validated typed config, maps it to the internal bounded `WidgetOrder`, and filters/reorders the already validated compiled registry. It does not mutate schema manifests, origin, capabilities, themes, data sources or interaction. Disabled widgets release their old geometry reservations (including wide workspace pills, clock/battery and center status labels) to the existing independent date/caption where possible. Native Apps/Deactivate hit targets are unchanged. If a future caller constructs invalid config fields despite loader validation, the optional module strip is suppressed, not silently re-enabled. An invalid optional geometry leaves only separately owned date/caption where safe. Empty selection also suppresses stale/unavailable module fallback text. Changes to order alone do not create a new status revision, data query, timer, IPC command or program launch.

Narrow groups still omit widgets using fixed safety/readability priorities (clock before battery, controller before managed count); list order is visual, not a way to increase polling or allocate extra work area. No external packs are accepted. Additional pure tests cover duplicate/unsupported/cross-group preference rejection, enabled-order-only layout, disabled fallback groups, empty order, subset geometry and preservation of independent native controls.

## Standalone verification

The pure module and exact core schema can be compiled together with a test harness:

```rust
extern crate self as hoek_core;
#[path = "module_manifest.rs"] pub mod module_manifest;
#[path = "widget_renderer.rs"] mod widget_renderer;
```

`rustc --edition 2021 --test test_harness.rs -o widget-tests` then run the test binary. 14 widget-renderer test scenarios (plus separate bridge/layout tests) exercise exact compiled registry and order, even-valid external manifest/spoof rejection, known typed facts and accessibility labels, local facts through controller disconnect, stale high-water and epoch rejection, invalid values, unchanged render plans, mixed DPI signed nonoverlap, bounded small-area priorities, invalid geometry and static fallback. Runtime Windows GUI, native adapter integration, actual DPI text/clip/accessibility, resource usage and lifecycle tests remain separate. No integration into current refs until the future core/dispatcher and trust boundary are reviewed.
