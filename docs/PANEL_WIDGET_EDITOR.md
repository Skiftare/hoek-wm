# Future panel widget selection (0.5.1)

Source configuration and native consumer are development work. Do not expose
a Settings/Hub Widgets control until the typed editor and actual panel consumer
are integrated and their tests pass. For the first integrated build, use the
fixed typed TOML list; it is not an external plugin or arbitrary command list.

## Existing typed configuration

```toml
[panel]
# Optional built-in bottom-panel widgets in fixed group order:
widgets = ["workspaces", "managed_count", "controller", "battery", "clock"]
```

Omitting the field retains the default order and old configuration behavior.
Select a subset or swap order only within an existing group:

```toml
[panel]
widgets = ["controller", "managed_count", "clock"]
```

The left group contains `workspaces`; the center group contains
`managed_count` and `controller`; the right group contains `battery` and
`clock`. Group order is left → center → right, with duplicates, unknown
values, cross-group order, or more than five entries rejected. An explicit
`widgets = []` disables the optional built-in bottom widgets; omission is not
the same as an empty list. Top-panel layout remains legacy. Apps, Deactivate,
date and focus controls remain independent and cannot be removed by this
list; omitting Workspaces removes the wide bottom workspace pills, not
native virtual desktops or hotkeys. No external manifests, scripts, executables,
URLs, hooks, telemetry or arbitrary actions are accepted.

## Future explicit typed editor (not implemented)

Proposed API uses the existing bounded Config editor/snapshot transaction:

- Open selected/default configuration read-only, exposing the current typed
  `Vec<PanelWidget>` plus fixed five enum choices and group labels.
- Enable/disable optional items and reorder within their own groups. A newly
  enabled item appends deterministically in its group. No arbitrary text
  entry; mandatory Apps/Deactivate/date/focus are shown as retained,
  noneditable context. Preserve existing explicit empty versus omitted
  default semantics; no-op must not materialize an absent config.
- Preview a candidate through `PanelConfig::validate_widgets()` and full
  configuration validation. Display exact current and proposed grouped
  order, bottom-only scope, and that mandatory controls are unchanged.
  Preview performs no writes or live panel calls.
- Apply only the displayed changed candidate against the same original
  byte-exact snapshot. Preserve other panel fields, all unrelated config,
  comments and order; use the existing atomic config save. Invalidate preview
  on any selection/order change. On conflict, report and require reopen;
  no automatic retry. Cancel/Escape/close/no-op write nothing.
- Save next activation only. Never restart the session, hide Windows taskbar,
  modify layout or move windows from this editor. First implement the typed
  helper, then an accessible native modal with group-bounded Up/Down,
  enable/disable, Preview, Apply and Cancel. No dead controls while the
  renderer/typed helper is unavailable.

## Integration and acceptance

- Verify actual native bottom renderer consumes the validated list, group
  ordering and omission. Default/missing field matches old behavior.
  Explicit empty removes only optional widgets; omission of Battery/Clock
  leaves no phantom reserved space; date/focus/Apps/Deactivate remain;
  omitting Workspaces removes wide pills; network/controller status is not
  fabricated. Top-panel layout remains unchanged.
- Verify subset/reorder for each permitted group, narrow/wide display,
  mixed DPI, multi-monitor, unavailable battery/controller data and
  keyboard-only navigation. No widget setting introduces a command source.
- Validate unknown names, duplicates, cross-group ordering and >5 entries
  before any panel mutation. Existing session and recovery behavior unchanged.
- Once a typed editor exists, test default and absent file, explicit empty,
  no-op, preview, reset, stale competing editor, unrelated fields/comments,
  cancellation, next activation, and native high contrast/DPI/accessibility
  on Win10/11. Source or CI alone does not establish live panel behavior.
