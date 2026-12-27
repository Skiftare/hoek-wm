# Future 2.0 overview view contract

**Source-only prototype. Not connected to the 0.2.x binaries, hotkeys or native desktop manager.** The cards are schematic geometry, never live windows, screenshots or titles. The only input is the authoritative redacted `hoek_core::overview_model::Snapshot` of opaque instance/desktop/monitor/tile IDs and rectangles. A future host displays a single overview on the intended monitor; active and selected are separate states.

## UI plan

- Angular graphite `#1B1B1D`, warm white `#ECE8E1`, amber `#C69B64`, square card borders. Active and selected each have a textual label and a distinct visual cue. An owned focused tile is highlighted only if the model verifies it.
- At most 3 × 3 real native desktops per page. Responsive columns/rows, actual count and real 1-based position, including active index when outside the selected page. No synthetic missing desktops and no 1–9 restriction on catalog size.
- Physical client-pixel draw ops and hit rectangles, per-host DPI converted once. Draw plan includes clipped text, rectangular fills and inside strokes; the future D2D host converts to DIP once for its configured target. The minimum viewport is 360 × 300 DIP; a smaller one fails closed instead of overlapping controls.
- `OverviewView::render` returns the immutable `Frame` with stamp, draw list, complete accessible names/descriptions, card/button roles, enabled state, selection/current state, keyboard focus/tab-stop, visual geometry and status. Reuse an existing frame for simple paint invalidation; build a new one only on layout/selection/DPI/snapshot changes. The native host creates corresponding accessible controls or UI Automation providers; this module by itself does **not** implement OS accessibility.
- Keyboard arrows/Home/End/PageUp/PageDown follow the model grid; Tab/Shift+Tab moves through the card group and enabled buttons, Enter requests activation or invokes the focused button, Escape closes locally even during invalidation. Card click only selects; activation requires the Open button or Enter. Pointer press/release must hit the same current stamped enabled control, and cancellation clears it.
- Previous/Next/Open/Close buttons are always visibly present, with unavailable actions disabled. Unknown/empty desktop catalog displays a truthful empty state and Close only enabled. Accessibility names do not rely on color, ellipsized visual labels, private titles or raw numeric IDs.

## Integration guardrails

`Outcome::RequestActivation(ActivationTarget)` is an intent, not authorization or a successful switch. One pending request at a time; repeated Enter is ignored. `validate_pending` checks current frame and target against the model, but the **manager** must independently authenticate the current session instance, verify actual native desktop catalog/GUID/revision and confirm a live explicit local action. Only a separate future typed IPC/manager integration may invoke the existing native switch adapter. The preview should not auto-close or claim activation based on the request. The host can obtain fresh state and call `finish_request` to allow redraw; it must report errors visibly. Escape is local Close and cannot cancel a switch already independently executed by the future manager.

A resize, redraw, selection change or verified new same-instance snapshot revokes prior UI tokens. A rejected snapshot blocks new rendering until a strictly newer accepted same-instance snapshot; recreating the whole view is permissible only upon separately authenticated host instance replacement. Native local input must target the actual visible overview HWND, not global input listeners, offscreen windows or arbitrary external messages. Untrusted IPC can never invoke controls by fabricated ordinal. Do not retain old draw/input maps after errors.

No new capture or thumbnail API, no reading or transmitting window contents/titles, no mouse/keyboard hook, no OS mutation. Explorer/DWM/Win+Tab remain unchanged. Actual native UI drawing, screen-reader focus, mixed-DPI hit testing, Alt+Tab/focus restoration and desktop switching remain future Windows validation tasks.

## Prototype tests

Compile the source with the isolated core overview model in a Rust harness:

```rust
extern crate self as hoek_core;
#[path = "overview_model.rs"]
pub mod overview_model;
#[path = "overview_view.rs"]
mod overview_view;
```

`rustc --edition 2021 --test test_harness.rs -o overview-tests`

The tests cover real paging beyond nine; current/selected labels; press/release identity; stale redraw/resize/input/control stamps; stable desktop identity under reordering/removal; keyboard tab/escape; empty catalog; mixed DPI and bounded signed geometry; rejected snapshot fail-closed; disabled and gap clicks. Build/CI execution and actual Windows GUI validation are separate, do not infer them from this source document.
