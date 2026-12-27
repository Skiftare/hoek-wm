# Future 2.x default column width editor

Gate this UI behind the manager's actual effective-layout resolver integration
and a passing native build. It is not a feature claim for the current release.

The hub's **Widths…** opens a native modal showing the saved numeric baseline
and existing built-in/custom named width presets in their declared order.
It selects the current configured choice and displays the global resolved
default width, logical gap and prevent-minimize setting for next activation.

- Choosing a row is read-only. **Preview** presents the exact requested named
  selection (or reset to the saved numeric baseline) and effective
  before/after default width/gap. A named choice with the same percentage as
  the numeric baseline remains an explicit meaningful config selection.
- **Apply** is enabled only for a changed validated preview and the same
  selected row. The typed editor is snapshot-bound, validates all config and
  uses the existing atomic config save. No-op, Cancel, Escape, window close,
  validation failure and stale preview never write. On conflict, report the
  error and reopen manually; no automatic retry.
- Apply updates only the selected preset leaf. Reset removes that leaf,
  restoring the existing saved numeric baseline (and its comments). Custom
  preset definitions, other layout values, per-monitor rules, themes and
  hotkeys are preserved. No new custom definitions or arbitrary width values
  are edited by this modal.
- Per-monitor overrides still take priority. There are no live monitor
  observations or fabricated per-monitor previews here. The manager resolves
  verified monitor identity and effective layout at next activation; ambiguity
  falls back to global policy. Apply never moves current windows, changes fixed
  widths, restarts the manager or touches system settings.

## Acceptance

- Verify the typed editor's numeric/named/custom choices, preserved TOML
  comments/baseline/per-monitor rules, equal-width named selection, no-op,
  malformed config and re-open conflict tests.
- Verify manager consumption: global named width affects new nonfixed
  columns on next activation; explicit per-monitor width still wins; stale
  or ambiguous monitor identities fall back global. Existing fixed columns
  are not rewritten as part of applying the preference.
- Win10/11: open the modal with mouse and keyboard, actual DPI/high contrast,
  Narrator/native labels; select, Preview, change row (Apply disables);
  Preview/Apply, reopening shows chosen selection; Cancel/Escape no writes.
  Ensure active session geometry and other settings remain untouched.
