# Hotkey editor — 0.2.3 development acceptance

The Hoek hub's **Hotkeys…** opens a normal native, keyboard-accessible modal.
It reads the configuration with `HotkeyEditor`; opening and previewing are
read-only. No global keyboard capture, registration, hooks, simulated input,
process launching, or live session modification occurs inside this editor.

## User flow
- The action list shows config-resolved next activation values. Select a row
  to see the explicit stored literal (or inherited/disabled), next binding,
  and a separately verified active controller snapshot of requested and
  accepted chord (including fallback/unavailable). Missing/unverified active
  status is labeled, not guessed. Refresh rereads the selected active status
  without changing configuration.
- Type a literal chord, e.g. `Mod+Left` or `Hoek+Shift+Right` when the selected
  profile permits it. Set, Disable and Reset are **preview only**. Disable is
  optional actions only; quit may not be disabled. Reset removes the chosen
  explicit override/comment so the action inherits the profile default.
- Preview displays the before/after effective binding, literal/operation,
  validation errors and any older exact default leaves that must be recorded
  to preserve every unrelated effective action. These leaves remain explicit;
  when changing profiles later, Reset incompatible explicit overrides rather
  than silently remapping them.
- Apply is enabled only for a changed validated preview and rechecks the
  selected action and literal text against that preview. The typed helper
  validates the full configuration and compares the original file snapshot
  immediately before atomic replacement. Stale/invalid previews never write;
  no-op Apply creates nothing. External editors that ignore locks can still
  race the final rename, as documented for Settings Apply. Errors are shown
  and no automatic retry/restart happens.
- Cancel, Escape, window close and preview operations do not write. A successful
  Apply closes this single-action modal, refreshes the hub's guide, and saves
  settings for the next activation. The active session remains unchanged.

## Before claiming interactive support
- Test default/missing config (open/preview/Cancel leaves no file); explicit
  TOML path; comments/unknown fields; duplicate/protected native Win+L,
  independent emergency quit; logical and stock modes; empty/oversize input;
  no-op, Reset, Disable, stale config change; exact legacy materialization.
- On both Win10 and Win11 at 100/125/150/200% DPI and high contrast, verify
  the native list, literal edit, read-only details and preview, Tab/Shift+Tab,
  arrows, Enter previews, explicit Apply button, Escape, Narrator and close
  paths. A different selected row or changed literal must invalidate preview.
- Verify active requested/effective values from the same installation,
  controller exit while modal open, unavailable/conflicting native hotkeys,
  and that Refresh updates diagnostic status without registering anything.
- Test actual hotkey delivery separately after a normal deactivate/activate;
  accepted registration or installed hook is not proof of interactive routing.
