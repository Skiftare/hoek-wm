# Future 2.x native overview host — source checkpoint

**Not wired to the current panel/launcher or any user-visible feature.** No executable, fake dataset, screenshots, native desktop switches, or live UI claim. This milestone adds a native geometry-only visualization to the already tested model/view. The default future native constructor is explicitly read-only.

## Hub-only ownership

The eventual control hub owns `Option<OverviewHost>` on its ordinary UI thread. On a deliberate local **Overview** button click, retrieve a verified, complete, same-instance typed geometry-only `hoek_core::overview_model::Snapshot`. If unavailable, the hub reports that and opens no mock preview. The source contract is:

- `unsafe OverviewHost::open_from_hub(owner_hwnd, verified_snapshot)` validates the exact same-process/thread foreground `HoekControlHubWindow` class, uses a single process-local token, obtains a STA COM reference and per-monitor DPI context, creates one ordinary modeless owned top-level HWND (`WS_OVERLAPPEDWINDOW`, no TOPMOST/transparent/click-through/fake taskbar), and displays a read-only schematic. The authenticated snapshot is the future manager transport's responsibility, not proven by a Rust type alone.
- `unsafe host.handle_message(&msg)` runs **before** the hub's own keyboard/Tab/Escape handling and TranslateMessage/DispatchMessage. It consumes only messages for its actual overview HWND. When false, dispatch as usual; when error, report to the Hub and drop/close the host. Remaining hub UI processing must be scoped to its own window/children. WndProc only posts presentation/cleanup notifications; mutable model/renderer state stays in the owning loop to avoid reentrant borrows.
- `host.update_snapshot(verified_snapshot)` accepts same-instance non-regressing revisions; local model validates the catalog/geometry/selection. `host.mark_stale(StaleReason::ManagerUnavailable)` clears the old geometry + hit map immediately on transport loss. Rejected snapshots produce a visible stale read-only status, not dimmed stale cards. After staleness, only strictly newer verified same-instance data may repopulate; a new manager instance requires closing and explicit re-opening after authenticated source verification. No query or refresh timer while closed.
- `host.is_open()`, `host.close()`; destroy the Option when closed and before destroying the hub. Owner/window destruction also prevents future input. Escape, the normal caption close button and the visible Close control close only the preview. Neither closes the hub nor unrelated apps. No PostQuitMessage from the preview.
- Future accessibility integration can obtain `host.frame_for_accessibility()` only for a valid current local frame. The view carries native-accessibility-ready control roles/names/descriptions/selected state, tab order and physical bounds. **This milestone does not attach a UI Automation provider** or establish screen-reader support; it provides visible text and keyboard navigation. Do not retain frame/control tokens across redraws.
- The model/view/renderer are source-only future modules. A future panel library export or move into a dedicated overview library must wire `overview_view.rs` and `overview_window.rs` (which includes `overview_render.rs`) on Windows; use the existing winapi D2D/DirectWrite features, typed core overview model, and a checked HWND/MSG representation adapter if the hub continues to use windows-sys. Do not expose a standalone CLI/global hotkey or silently start on boot. No current project manifests or refs are modified.

## Rendering and safety

Direct2D and DirectWrite are confined to this own HWND on a single STA thread. Default render target lets Windows choose hardware acceleration or fallback, without forcing a high-power adapter. Physical-pixel plan is rendered at 96 target DPI because the view has already scaled typography/geometry exactly once; per-window real DPI is used to produce the plan. Fonts use clipped and trimmed DirectWrite text; square fills and inside strokes use validated rects. Only paint/resize/selection/snapshot/display events cause draws, no continuous draw loop. One device-loss recreation retry; repeated failure closes the preview rather than leaving a blank overlay. No text from real app windows is read, and there is no image/thumbnail operation.

At most nine actual native desktop cards per view page. Active vs selected remains independently labelled; monitor/tile geometry is bounded and clipped by the core model. Read-only mode disables Open in both visible plan and accessible descriptors, and Enter never produces an activation intent. The native host independently refuses any unexpected `RequestActivation` outcome. Mouse press/release must hit the same current stamped control; local capture is released on click completion, focus loss or close. Geometry/DPI changes invalidate prior input. Whole-window normal resizing/moving/minimizing stays under the user's control. If small/invalid client dimensions cannot fit the plan, display an explanatory text-only state instead of overlapping controls. No taskbar hiding, registry/policy modifications, screen overlay, injected hooks or fake system UI.

## Verification before integration

Source review and isolated compile/tests are separate from actual GUI runtime validation. For an MSVC-target isolated harness with existing panel winapi features and exact future core model source, use:

```rust
extern crate self as hoek_core;
#[path = "overview_model.rs"] pub mod overview_model;
#[path = "overview_view.rs"] mod overview_view;
#[cfg(windows)] #[path = "overview_window.rs"] mod overview_window;
```

Pure tests cover explicit read-only denial of Enter/Open plus the existing overview model/view suite. Windows-specific isolated tests cover allowed key mapping, signed input coordinates and bounded stale state drawing; they do not instantiate the real GUI. Real Windows 10/11 VM or disposable user testing must verify owner/foreground, actual rendering/resize, keyboard tab focus and Escape versus the hub, local mouse capture cancellation, monitor movement/mixed DPI, minimized/restored behavior, stale geometry clearance, D2D loss, no extra taskbar/overlay/global hook, and close/reopen without COM/resource leaks. UI Automation/native screen-reader support and typed desktop switching remain future work.
