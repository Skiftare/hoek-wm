# Hoek launcher grid — 0.2.x integration contract

This is a future sprint design and implementation note, not a feature claim
for 0.1.5 or 0.1.6. In the 0.2.1 development sources, the pure
`grid_model.rs` is used by a native owner-drawn button grid in
`grid_ui.rs`, with the existing list launcher retained as an initialization
and rendering fallback. No new dependencies, no network requests and no
launcher-specific global hook. Native Windows keyboard/accessibility checks
remain release gates; geometry and search unit tests do not prove live UI behavior.

## Native visual and accessibility behavior

- Keep the existing rectangular graphite/amber theme and configuration.
  144-DIP target minimum tile width, 8-DIP gap, 1–8 responsive columns; tile
  height follows cell width for square corners and near-square geometry;
  text scale follows the actual monitor DPI. Narrow windows can use one column.
  The grid receives content width in DIPs after the scrollbar/margins.
- Search field gets initial focus. Empty query: explicitly pinned apps first,
  then Start Menu folders with headings. Nonempty query: one ranked results
  section; pins do not outrank a better text match or duplicate a tile.
  Section header appears only when the section changes, not on every row.
- Each tile exposes the full text label, folder and user/shared scope to
  assistive technology; selected and pinned state exposed separately.
  The first implementation paints text initials rather than loading app icons;
  initials are decorative, not identity or required for action.
  Keep a visible focus outline and use system colors in high-contrast mode;
  never rely solely on amber color.
- Arrow keys move selection in visual order; vertical movement remembers the
  preferred column across short rows. Home/End reach first/last item when the
  grid has focus; editing preserves caret movement. Up/Down in search enters
  the selected tile (without executing it). Tab enters/exits
  the grid/explicit pin action, Shift+Tab reverses. Escape closes without
  launching. Enter/click activates the currently shown selected shortcut only.
  No-match state is nonselectable and Enter is a no-op. Reveal selected row
  when it scrolls out of view. Full tile name remains available if ellipsized.
- Preserve exact selection on search/layout refresh as long as that ID remains
  visible; if it disappears, clearly mark the first new result. Render and
  commit model + visible selection atomically on the UI thread, not from stale
  asynchronous scan callbacks. Pointer events/UIA invoke resolve the visible
  cell ID from the current view. At dispatch, `explicit_target(expected_id)`
  must succeed; never launch by a stale ordinal.

## Local catalog and explicit pins

- The existing scanner must provide only vetted shortcuts from fixed local
  user and common Programs known folders. Supply one directory per scope.
  `ShortcutId` is a root enum plus relative .lnk path, exact native name,
  distinct even for equal labels. Do not infer identity from display text,
  icon, executable filename, PID, absolute command or remote URL.
- Scan safety and launch-time validation remain the existing native launcher's
  responsibility: local fixed-drive root, ordinary path ancestors and
  shortcut, no reparse traversal, no arbitrary command execution, user-selected
  ShellExecute. The pure model's lexical check is not a security boundary.
- Pin/unpin is a separate explicit action, not automatic tracking. The
  implementation labels pins "Pin for now", explicitly notes that they last
  until this launcher closes, and does not write any preferences.  Persistent
  pins are not yet shipped; a later settings integration must atomically write
  only those IDs with explicit user intent.
  Disappeared shortcuts produce no visible/launchable tile, and their saved
  IDs may be removed from a settings view. An unrecognized ID is never resolved
  by guessing a path or label. No auto-open Apps, telemetry or network lookup.

## Before claiming grid support

- Isolated model tests cover width bounds, identity retention, fuzzy ranking,
  pin limits and duplicates, user/common identity differences, short-row
  navigation, ambiguous roots, removed entries and stale IDs.
- Real Windows 10 and 11: launch via panel and supported hotkey; ordinary and
  125/150/200% DPI, narrow/wide monitor and high contrast; verify Narrator focus
  and full accessible names with keyboard-only navigation. Empty search,
  empty catalog, long labels, non-Latin names, duplicate labels, pin changes
  and catalog refresh while a selection is active. No input capture outside
  the launcher, no focus stealing, no leaked worker, no launch until explicit.
- This grid uses native GDI owner-drawn buttons with accessible native button
  titles, not a GPU compositor. GPU acceleration, memory/CPU improvements and
  UIA behavior must be measured on actual Windows. The existing native list
  remains available if grid initialization or rendering fails.
