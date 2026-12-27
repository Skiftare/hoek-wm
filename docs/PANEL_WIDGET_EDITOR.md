# Panel widget selection: 0.5.1 consumer / future 0.5.2 editor

The 0.5.1 source consumer and typed TOML configuration pass their CI on the
integrated development commit. The separate 0.5.2 Widgets editor source still
requires its own native compile/tests and live Windows acceptance. Neither
CI nor this document is a release/interactive behavior claim. The fixed typed
TOML list is not an external plugin or arbitrary command list.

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

## Future 0.5.2 explicit typed editor (source checkpoint)

The native hub Widgets… modal uses the bounded Config PanelWidgetEditor
snapshot transaction:

- Open selected/default configuration read-only, exposing the current typed
  `Vec<PanelWidget>` plus fixed five enum choices and group labels.
- Native grouped rows mark On/Off, with Enable/Disable (Space), Up/Down inside
  the enabled item's group, Default to inherit or Explicit to retain an
  explicit order (even the same as stock). A newly enabled item appends
  within its group. No arbitrary text entry. Mandatory Apps/Deactivate/date/
  focus remain noneditable context. Explicit empty differs from omitted
  default; no-op must not materialize an absent config.
- Preview a candidate through `PanelConfig::validate_widgets()` and full
  configuration validation. Display exact current and proposed grouped
  order, bottom-only scope, and that mandatory controls are unchanged.
  Preview performs no writes or live panel calls.
- Apply only the displayed changed candidate against the same original
  byte-exact snapshot. Preserve other panel fields and unrelated config.
  The typed helper refuses rewriting arrays containing internal comments
  rather than silently deleting them. Default reset removes only the leaf
  and its attached outer comment. Invalidate preview on any draft change.
  On conflict report and require reopen; no automatic retry. Cancel/Escape/
  close/no-op write nothing.
- Save next activation only. Never restart the session, hide Windows taskbar,
  modify layout or move windows from this editor. Native controls use system
  high-contrast colors and per-monitor DPI; real UI/Narrator checking remains
  required. Integrate this editor only with the verified consuming panel build.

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
- Test default and absent file, explicit empty,
  no-op, preview, reset, stale competing editor, unrelated fields/comments,
  cancellation, next activation, and native high contrast/DPI/accessibility
  on Win10/11. Source or CI alone does not establish live panel behavior.
