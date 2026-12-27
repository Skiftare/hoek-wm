# Hoek launcher grid — 0.2.x integration contract

This is a 0.2.x development design and implementation note, not a feature
claim for 0.1.5, 0.1.6 or 0.2.0. In the 0.2.1 development sources, the pure
`grid_model.rs` is used by a native owner-drawn button grid in
`grid_ui.rs`, with the existing list launcher retained as an initialization
and rendering fallback. No new dependencies, no network requests and no
launcher-specific global hook. Native Windows keyboard/accessibility checks
remain release gates; geometry and search unit tests do not prove live UI behavior.

## Native visual and accessibility behavior

- Keep the existing rectangular graphite/amber theme and configuration.
  144-DIP target minimum tile width, 8-DIP gap, 1–8 responsive columns; tile
  height follows cell width for square corners and near-square geometry.
  In 0.2.2, launcher-only `text_scale_percent=100..200` multiplies the
  already monitor-DPI-resolved signed LOGFONT height once; list row height,
  edit/footer/heading/button sizes and grid column-width target adapt to text.
  Margins/gaps keep normal DPI units. A too-small work area reports a lower
  text scale is needed rather than silently clipping controls. No OS-global text
  scale changes.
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
  the selected tile (without executing it). Tab cycles search, selected tile,
  Pin/Unpin, Pins… editor and Close; Shift+Tab reverses. Escape closes without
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
- Pin/unpin is a separate explicit action, not automatic tracking. 0.2.1
  offered session-only pins; 0.2.2 persists explicit root-relative identities
  in `FOLDERID_LocalAppData/Hoek/launcher-pins.v1`, independent of a custom
  config-file path. No directory, preference or lock creation on startup.
  Pin/Unpin applies only the selected current catalog ID. Pins… opens a modal
  editor; reorder or remove (including stale entries marked Missing), then
  Apply writes a single revision, Cancel writes nothing. No automatic cleanup,
  deduplication of malformed data, inferred favorites, or writes on launch.
- The bounded canonical file encodes exact UTF-16 components, not executable
  paths: 128 IDs, 17 components, 1024 total code units per ID, 512 KiB maximum.
  User/common root scope remains distinct. Missing and malformed IDs never
  synthesize a shortcut or trigger filesystem inspection. A saved pin can
  resolve only to an exact ID in the fresh vetted Start Menu catalog;
  persisted user order is preserved for the pinned section.
- Storage rejects remote/removable paths, reparse ancestors/files and
  hardlinked/nonregular files. An explicit changed Apply locks the fixed
  per-user sidecar across cooperating processes/sessions, checks the exact
  original bytes, writes and syncs a unique same-directory stage. The final
  directory remains guarded against rename/delete, with child-write sharing
  only once the lock/stage occupy it. It then performs
  ReplaceFileW (preserving ACLs, never ignoring merge errors) or no-clobber
  MoveFileExW creation, and verifies readback. A no-op Apply creates nothing.
  Windows does not provide an atomic compare-and-swap against a noncooperating
  external editor's write/rename; the implementation checks identity and bytes
  immediately before releasing only file probes for replacement, keeps the
  writer lock/directory guards, and reports ambiguous errors without retry.
  If storage is unavailable or saved state cannot be verified, the UI clearly
  retains only a session preference and never rewrites corrupted data.
  Crashed/ambiguous stages are not automatically deleted or treated as pins.
  No auto-open Apps, telemetry or network lookup.

## Before claiming grid support

- Isolated model tests cover width bounds, identity retention, fuzzy ranking,
  pin order, limits and duplicates, user/common identities, short-row navigation,
  ambiguous roots, removed/stale IDs, strict encoding, oversize/malformed data
  and optimistic Apply conflicts. The Windows-only backend tests use isolated
  temporary directories to exercise no-op/open, actual create/replace, stale
  writer conflict, malformed/hardlinked file protection and lock exclusion.
- Real Windows 10 and 11: launch via panel and supported hotkey; ordinary and
  125/150/200% DPI, narrow/wide monitor and high contrast; verify Narrator focus
  and full accessible names with keyboard-only navigation. Empty search,
  empty catalog, long labels, non-Latin names, duplicate labels, pin changes
  and catalog refresh while a selection is active. Confirm persistence after
  reopening, stale entry removal only after Apply, cancellation, blocked storage
  and concurrent clients. Check 100/150/200% launcher text at 100/125/150/200%
  monitor DPI for readable native controls and no clipping. No input capture outside
  the launcher, no focus stealing, no leaked worker, no launch until explicit.
- This grid uses native GDI owner-drawn buttons with accessible native button
  titles, not a GPU compositor. GPU acceleration, memory/CPU improvements and
  UIA behavior must be measured on actual Windows. The existing native list
  remains available if grid initialization or rendering fails.
