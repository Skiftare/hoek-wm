//! Explicit settings Apply API. No filesystem mutation on open. The editor
//! keeps a byte-exact optimistic snapshot and edits only the chosen values;
//! TOML syntax/trivia are retained by toml_edit rather than reserialization.
//! Hoek writers share an adjacent, persistent OS advisory lock, held through
//! the final compare and atomic replacement. External editors that ignore
//! the lock can still race the rename, so recheck immediately before it.
use crate::{default_path, Config, ConfigError, Edge, KeyboardProfile, PanelScope, TaskbarMode, Wallpaper};
use std::io::{self, Read, Write};
use std::fs;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Built-in base choices exposed in the simple hub settings dialog. A named
/// custom theme already selected in TOML can be kept, but the GUI does not
/// invent/rename custom presets or discard existing explicit appearance values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemePresetChoice {
    #[default]
    Graphite,
    AmberNight,
    Paper,
    Contrast,
    KeepCustom,
}

impl ThemePresetChoice {
    fn from_name(name: &str) -> Self {
        match name {
            "graphite" => Self::Graphite,
            "amber-night" => Self::AmberNight,
            "paper" => Self::Paper,
            "contrast" => Self::Contrast,
            _ => Self::KeepCustom,
        }
    }

    fn builtin_name(self) -> Option<&'static str> {
        Some(match self {
            Self::Graphite => "graphite",
            Self::AmberNight => "amber-night",
            Self::Paper => "paper",
            Self::Contrast => "contrast",
            Self::KeepCustom => return None,
        })
    }
}

/// Values explicitly editable from the Hoek hub; other settings are untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopSettings {
    pub panel_enabled: bool,
    pub panel_edge: Edge,
    pub panel_scope: PanelScope,
    pub replace_taskbar: bool,
    pub taskbar_mode: TaskbarMode,
    pub wallpaper: Wallpaper,
    pub keyboard_profile: KeyboardProfile,
    pub theme_preset: ThemePresetChoice,
    pub launcher_text_scale_percent: u16,
}

impl From<&Config> for DesktopSettings {
    fn from(c: &Config) -> Self {
        Self {
            panel_enabled: c.panel.enabled,
            panel_edge: c.panel.edge,
            panel_scope: c.panel.scope,
            replace_taskbar: c.desktop.replace_taskbar,
            taskbar_mode: c.desktop.taskbar_mode,
            wallpaper: c.desktop.wallpaper,
            keyboard_profile: c.hotkeys.profile,
            theme_preset: ThemePresetChoice::from_name(c.theme.preset.as_deref()
                .unwrap_or(crate::theme_presets::DEFAULT_THEME)),
            launcher_text_scale_percent: c.launcher.text_scale_percent,
        }
    }
}

/// One editable snapshot. If another editor changes the file, discard/reopen
/// this snapshot before applying again. Does not launch/restart any component.
pub struct SettingsEditor {
    path: PathBuf,
    original: Option<Vec<u8>>,
    config: Config,
}

fn error(s: impl Into<String>) -> ConfigError {
    ConfigError(s.into())
}

fn io_error(action: &str, path: &Path, e: io::Error) -> ConfigError {
    error(format!("{}: {action}: {e}", path.display()))
}

fn read_snapshot(path: &Path) -> Result<Option<Vec<u8>>, ConfigError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error("cannot inspect configuration", path, e)),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Atomic replacement of a link/reparse point could replace the link
        // rather than edit its target. Leave such files to the manual editor.
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(error("Settings editor cannot replace a reparse point; edit the config manually"));
        }
    }
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(error("Settings editor needs a regular configuration file"));
    }
    let file = fs::File::open(path)
        .map_err(|e| io_error("cannot open configuration", path, e))?;
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes)
        .map_err(|e| io_error("cannot read configuration", path, e))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(error("Settings editor supports config files up to 1 MiB; edit manually"));
    }
    Ok(Some(bytes))
}

/// One lock per canonical configuration directory, shared by every Hoek
/// settings writer (including separate hub processes). It holds no user data.
/// Never truncate or remove this file: deleting a lock inode can allow a
/// second writer to lock a different inode while the first is still active.
const WRITE_LOCK_NAME: &str = ".hoek-config-write.lock";

fn is_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() { return true; }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 { return true; }
    }
    false
}

/// Refuse redirection/class changes in the configured parent chain before
/// creating a lock or staging bytes. Explicitly redirected configurations
/// can still be edited manually. This does not claim to defend an arbitrary
/// noncooperating process racing filesystem operations.
fn check_parent_chain(parent: &Path, allow_missing: bool) -> Result<(), ConfigError> {
    for ancestor in parent.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        match fs::symlink_metadata(ancestor) {
            Ok(m) if m.is_dir() && !is_reparse(&m) => {}
            Ok(_) => return Err(error("Settings editor cannot use a linked/reparse/non-directory config parent; edit manually")),
            Err(e) if allow_missing && e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error("cannot inspect configuration parent", ancestor, e)),
        }
    }
    Ok(())
}

fn checked_parent(path: &Path) -> Result<PathBuf, ConfigError> {
    let parent = path.parent().ok_or_else(|| error("Configuration has no parent directory"))?;
    if path.file_name().is_some_and(|n| n.to_string_lossy().trim_end_matches([' ', '.']).eq_ignore_ascii_case(WRITE_LOCK_NAME)) {
        return Err(error("The Hoek settings lock filename is reserved; choose another config filename"));
    }
    check_parent_chain(parent, true)?;
    fs::create_dir_all(parent).map_err(|e| io_error("cannot create configuration directory", parent, e))?;
    check_parent_chain(parent, false)?;
    fs::canonicalize(parent).map_err(|e| io_error("cannot resolve configuration parent", parent, e))
}

fn ensure_same_parent(path: &Path, expected: &Path) -> Result<(), ConfigError> {
    let parent = path.parent().ok_or_else(|| error("Configuration has no parent directory"))?;
    check_parent_chain(parent, false)?;
    let found = fs::canonicalize(parent).map_err(|e| io_error("cannot resolve configuration parent", parent, e))?;
    if found != expected {
        return Err(error("Configuration parent changed during Apply; reopen settings"));
    }
    Ok(())
}

fn check_lock_metadata(metadata: &fs::Metadata) -> Result<(), ConfigError> {
    if !metadata.is_file() || is_reparse(metadata) || metadata.len() != 0 {
        return Err(error("Settings lock is not an ordinary zero-byte file; no configuration changes saved"));
    }
    Ok(())
}

fn lock_open_options() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Let other cooperative writers open the same sentinel and report
        // WouldBlock, but deny delete/rename while any of these handles lives.
        // OPEN_REPARSE_POINT opens a final reparse itself, never its target.
        options.share_mode(0x1 | 0x2).custom_flags(0x00200000);
    }
    options
}

fn verify_lock_file(file: &fs::File, lock_path: &Path) -> Result<(), ConfigError> {
    let opened = file.metadata().map_err(|e| io_error("cannot inspect settings lock handle", lock_path, e))?;
    let named = fs::symlink_metadata(lock_path).map_err(|e| io_error("cannot inspect settings lock path", lock_path, e))?;
    check_lock_metadata(&opened)?;
    check_lock_metadata(&named)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if opened.dev() != named.dev() || opened.ino() != named.ino() {
            return Err(error("Settings lock identity changed; no configuration changes saved"));
        }
    }
    // Windows handles deny delete/rename while open; the caller checks the
    // canonical parent again before persist. No lock-file contents are read.
    Ok(())
}

fn acquire_write_lock(parent: &Path) -> Result<fs::File, ConfigError> {
    let lock_path = parent.join(WRITE_LOCK_NAME);
    // Atomic create_new cannot follow an existing symlink to create a target.
    // The existing-only branch never creates/truncates/writes any file.
    let file = match lock_open_options().create_new(true).open(&lock_path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&lock_path)
                .map_err(|e| io_error("cannot inspect settings lock", &lock_path, e))?;
            check_lock_metadata(&metadata)?;
            lock_open_options().open(&lock_path)
                .map_err(|e| io_error("cannot open settings lock", &lock_path, e))?
        }
        Err(e) => return Err(io_error("cannot create settings lock", &lock_path, e)),
    };
    verify_lock_file(&file, &lock_path)?;
    file.try_lock().map_err(|e| error(format!("Another Hoek settings Apply is busy or its lock is unavailable: {e}; reopen settings before trying again")))?;
    verify_lock_file(&file, &lock_path)?;
    Ok(file)
}

fn snapshot_config(path: &Path, bytes: Option<&[u8]>) -> Result<Config, ConfigError> {
    match bytes {
        Some(bytes) => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| error("Settings editor requires UTF-8 TOML"))?;
            Config::from_toml(text)
                .map_err(|e| error(format!("{}: {e}; edit config manually first", path.display())))
        }
        None => Ok(Config::default()),
    }
}

impl SettingsEditor {
    /// Explicit paths must already exist, matching Config::load. The normal
    /// default path may not exist; its built-ins are visible without creating it.
    pub fn open(path: Option<&Path>) -> Result<Self, ConfigError> {
        let p = path.map(Path::to_owned).or_else(default_path)
            .ok_or_else(|| error("Configuration path unavailable; set LOCALAPPDATA or use --config"))?;
        let path_abs = std::path::absolute(&p)
            .map_err(|e| io_error("cannot resolve configuration path", &p, e))?;
        let original = read_snapshot(&path_abs)?;
        if path.is_some() && original.is_none() {
            return Err(error(format!("{}: explicit configuration file does not exist", path_abs.display())));
        }
        let config = snapshot_config(&path_abs, original.as_deref())?;
        Ok(Self {path:path_abs, original, config})
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn settings(&self) -> DesktopSettings {
        DesktopSettings::from(&self.config)
    }

    /// The actual configured base theme name, including a named custom preset.
    pub fn theme_name(&self) -> &str {
        self.config.theme.preset.as_deref().unwrap_or(crate::theme_presets::DEFAULT_THEME)
    }

    /// The GUI must explain that explicitly stored appearance leaves are kept
    /// on a base selection, even if every palette field was in an older sample.
    pub fn has_appearance_overrides(&self) -> bool {
        !self.config.theme.explicit.is_empty()
    }

    fn ensure_unchanged(&self) -> Result<(), ConfigError> {
        if read_snapshot(&self.path)? != self.original {
            return Err(error("Configuration changed since settings were opened; reopen settings before applying"));
        }
        Ok(())
    }

    /// Explicitly validate, stage and atomically replace the user's configuration.
    /// No-op Apply does not create/write the file. Returns an error on unsupported,
    /// invalid or stale input; do not retry automatically.
    pub fn apply(&mut self, settings: DesktopSettings) -> Result<(), ConfigError> {
        self.ensure_unchanged()?;
        let previous = self.settings();
        if previous == settings {
            return Ok(());
        }
        let mut desired = self.config.clone();
        desired.panel.enabled = settings.panel_enabled;
        desired.panel.edge = settings.panel_edge;
        desired.panel.scope = settings.panel_scope;
        desired.desktop.replace_taskbar = settings.replace_taskbar;
        desired.desktop.taskbar_mode = settings.taskbar_mode;
        desired.desktop.wallpaper = settings.wallpaper;
        desired.hotkeys.profile = settings.keyboard_profile;
        desired.launcher.text_scale_percent = settings.launcher_text_scale_percent;
        if previous.theme_preset != settings.theme_preset {
            let name = settings.theme_preset.builtin_name()
                .ok_or_else(|| error("A custom base theme must be selected by name in config.toml"))?;
            // Old exact teal was previously migrated in memory only. Selecting
            // an explicit new preset would make those still-stored colors
            // explicit again. Do not silently resurrect them or erase comments
            // by deleting the old leaves. Require a deliberate manual choice.
            if self.config.resolved_theme()?.migrated_legacy_palette {
                return Err(error("The old legacy palette is still explicitly recorded in [appearance]. Remove or edit its four color fields in config.toml before selecting a new preset; no changes saved"));
            }
            desired.theme.preset = Some(name.to_owned());
            desired.refresh_appearance()?;
        }
        desired.validate()?;

        let source = self.original.as_deref().map(|bytes| std::str::from_utf8(bytes))
            .transpose().map_err(|_| error("Settings editor requires UTF-8 TOML"))?
            .unwrap_or("");
        let had_bom = source.starts_with('\u{feff}');
        let mut doc: DocumentMut = source.trim_start_matches('\u{feff}').parse()
            .map_err(|e| error(format!("Cannot edit TOML: {e}")))?;
        if previous.panel_enabled != settings.panel_enabled {
            set_value(&mut doc, &["panel"], "enabled", settings.panel_enabled.into())?;
        }
        if previous.panel_edge != settings.panel_edge {
            set_value(&mut doc, &["panel"], "edge", match settings.panel_edge {
                Edge::Top => "top",
                Edge::Bottom => "bottom",
            }.into())?;
        }
        if previous.panel_scope != settings.panel_scope {
            set_value(&mut doc, &["panel"], "scope", match settings.panel_scope {
                PanelScope::Primary => "primary",
                PanelScope::All => "all",
            }.into())?;
        }
        if previous.replace_taskbar != settings.replace_taskbar {
            set_value(&mut doc, &["desktop"], "replace_taskbar", settings.replace_taskbar.into())?;
        }
        if previous.taskbar_mode != settings.taskbar_mode {
            set_value(&mut doc, &["desktop"], "taskbar_mode", match settings.taskbar_mode {
                TaskbarMode::AutoHide => "auto_hide",
                TaskbarMode::Hide => "hide",
            }.into())?;
        }
        if previous.wallpaper != settings.wallpaper {
            set_value(&mut doc, &["desktop"], "wallpaper", match settings.wallpaper {
                Wallpaper::Keep => "keep",
                Wallpaper::Graphite => "graphite",
                Wallpaper::Amber => "amber",
                Wallpaper::Monolith => "monolith",
            }.into())?;
        }

        if previous.keyboard_profile != settings.keyboard_profile {
            set_value(&mut doc, &["hotkeys"], "profile", match settings.keyboard_profile {
                KeyboardProfile::Stock => "stock",
                KeyboardProfile::HoekMod => "hoek_mod",
                KeyboardProfile::F24Mod => "f24_mod",
            }.into())?;
        }

        if previous.theme_preset != settings.theme_preset {
            let name = settings.theme_preset.builtin_name()
                .ok_or_else(|| error("A custom base theme must be selected by name in config.toml"))?;
            // Only update the base selection leaf. Custom presets and all
            // explicit [appearance] fields/comments remain unchanged.
            set_value(&mut doc, &["theme"], "preset", name.into())?;
        }

        if previous.launcher_text_scale_percent != settings.launcher_text_scale_percent {
            set_value(&mut doc, &["launcher"], "text_scale_percent",
                i64::from(settings.launcher_text_scale_percent).into())?;
        }

        // Adding a schema marker to a very old exact stock config can
        // suppress implicit navigation/launcher migration. Preserve effective
        // bindings by materializing only the demonstrated migrated values.
        let mut text = formatted(&doc, had_bom);
        // Inspect the candidate before validation: selecting a logical profile
        // together with a new schema marker can otherwise make an old stock
        // quit chord appear custom/native-Win until the known migration is
        // materialized. Final validation below remains mandatory before write.
        let mut updated: Config = toml::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| error(format!("Cannot inspect edited TOML: {e}")))?;
        updated.hotkeys.migrate_legacy_navigation(&text);
        if updated.hotkeys != desired.hotkeys {
            let mut unrelated = updated.clone();
            unrelated.hotkeys = desired.hotkeys.clone();
            if unrelated != desired || updated.hotkeys.modifier != desired.hotkeys.modifier
                || updated.hotkeys.profile != desired.hotkeys.profile
                || updated.hotkeys.bindings.len() != desired.hotkeys.bindings.len()
            {
                return Err(error("Settings Apply would change an unrelated configuration value; edit manually"));
            }
            for (name, value) in &desired.hotkeys.bindings {
                if updated.hotkeys.bindings.get(name) == Some(value) { continue; }
                let old = updated.hotkeys.bindings.get(name);
                let is_migrated_focus = matches!(
                    (name.as_str(), old.map(String::as_str), value.as_str()),
                    ("focus-left", Some("Mod+H"), "Win+Left")
                    | ("focus-right", Some("Mod+L"), "Win+Right")
                    | ("focus-up", Some("Mod+K"), "Win+Up")
                    | ("focus-down", Some("Mod+J"), "Win+Down")
                );
                let is_migrated_workspace = (1..=9).any(|n| {
                    *name == format!("workspace-{n}") && old.is_some_and(|s| *s == format!("Mod+{n}"))
                        && *value == format!("Win+{n}")
                });
                let is_migrated_launcher = name == "launcher"
                    && old.is_some_and(|s| s == "Mod+Space") && value == "Win+D";
                if !is_migrated_focus && !is_migrated_workspace && !is_migrated_launcher {
                    return Err(error("Settings Apply would change an unrelated hotkey; edit manually"));
                }
                set_value(&mut doc, &["hotkeys","bindings"], name, value.as_str().into())?;
            }
            text = formatted(&doc, had_bom);
        }
        let updated = Config::from_toml(&text)?;
        if updated != desired {
            return Err(error("Settings Apply would change an unrelated configuration value; edit manually"));
        }

        self.commit_validated_bytes(text.into_bytes(), updated)
    }

    /// Shared future typed-editor transaction. The caller must have prepared
    /// an explicit changed candidate against this snapshot; validate exact
    /// bytes again and retain the same optimistic atomic/no-clobber behavior.
    fn commit_validated_bytes(&mut self, bytes:Vec<u8>, updated:Config)->Result<(),ConfigError>{
        if bytes.len() as u64>MAX_CONFIG_BYTES{
            return Err(error("Edited configuration exceeds the 1 MiB settings limit"));
        }
        let source=std::str::from_utf8(&bytes).map_err(|_|error("Settings editor requires UTF-8 TOML"))?;
        if Config::from_toml(source)?!=updated{
            return Err(error("Edited configuration candidate is no longer valid"));
        }
        self.ensure_unchanged()?;
        let parent = checked_parent(&self.path)?;
        let write_lock = acquire_write_lock(&parent)?;
        // The lock spans the second comparison, staging, final comparison and
        // rename. Other Hoek processes cannot both commit from the same
        // stale snapshot. A noncooperating manual editor is still best-effort.
        ensure_same_parent(&self.path, &parent)?;
        self.ensure_unchanged()?;
        let mut temp = tempfile::Builder::new().prefix(".hoek-config-").tempfile_in(&parent)
            .map_err(|e| io_error("cannot stage configuration", &parent, e))?;
        // Never overwrite a read-only config via a directory rename.
        if self.original.is_some() {
            let perms = fs::metadata(&self.path)
                .map_err(|e| io_error("cannot check configuration permissions", &self.path, e))?.permissions();
            if perms.readonly() {
                return Err(error("Configuration is read-only; edit manually"));
            }
            temp.as_file().set_permissions(perms)
                .map_err(|e| io_error("cannot preserve configuration permissions", &self.path, e))?;
        }
        temp.write_all(&bytes).and_then(|_| temp.as_file().sync_all())
            .map_err(|e| io_error("cannot write configuration", &self.path, e))?;
        // Final byte-exact compare after staging. Existing files are replaced
        // atomically; an absent file must never clobber a concurrent creator.
        ensure_same_parent(&self.path, &parent)?;
        verify_lock_file(&write_lock, &parent.join(WRITE_LOCK_NAME))?;
        self.ensure_unchanged()?;
        if self.original.is_some() {
            temp.persist(&self.path).map_err(|e| io_error("cannot replace configuration", &self.path, e.error))?;
        } else {
            temp.persist_noclobber(&self.path).map_err(|e| io_error("cannot create configuration", &self.path, e.error))?;
        }
        self.original = Some(bytes);
        self.config = updated;
        drop(write_lock); // sentinel stays; the OS releases its lock
        Ok(())
    }
}

fn formatted(doc: &DocumentMut, had_bom: bool) -> String {
    if had_bom { format!("\u{feff}{doc}") } else { doc.to_string() }
}

/// Edit only a leaf. Preserve the existing value's whitespace and comments;
/// preserve all other table/inline-table keys and formatting as parsed.
fn set_value(doc: &mut DocumentMut, sections: &[&str], key: &str, mut value: Value) -> Result<(),ConfigError> {
    let mut table: &mut dyn TableLike = doc.as_table_mut();
    for section in sections {
        if !table.contains_key(section) {
            table.insert(section, Item::Table(Table::new()));
        }
        table = table.get_mut(section).and_then(Item::as_table_like_mut)
            .ok_or_else(|| error(format!("Cannot edit {section}; expected TOML table")))?;
    }
    if let Some(existing) = table.get_mut(key) {
        let v = existing.as_value_mut()
            .ok_or_else(|| error(format!("Cannot edit {key}; expected TOML value")))?;
        *value.decor_mut() = v.decor().clone();
        *v = value;
    } else {
        table.insert(key, Item::Value(value));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, text).unwrap();
        (dir,p)
    }

    #[test]
    fn all_hoek_editors_share_lock_and_reject_lost_updates() {
        let source = "# preserved\n[panel]\nwidgets=['workspaces','clock'] # widgets\n[layout]\ndefault_width_percent=57\n";
        let (_d, p) = fixture(source);
        let mut settings = SettingsEditor::open(Some(&p)).unwrap();
        let mut hotkeys = HotkeyEditor::open(Some(&p)).unwrap();
        let mut widths = LayoutWidthEditor::open(Some(&p)).unwrap();
        let mut widgets = PanelWidgetEditor::open(Some(&p)).unwrap();
        let mut changed = settings.settings();
        changed.wallpaper = Wallpaper::Amber;
        let key = HotkeyEdit::Set { action:"launcher".into(), chord:"Ctrl+Shift+Space".into() };
        let width = LayoutWidthSelection::Preset("wide".into());
        let widget = PanelWidgetSelection::Explicit(vec![]);
        // Opening and previewing, including a no-op, do not create the lock.
        let hp = hotkeys.preview(key.clone()).unwrap();
        let wp = widths.preview(width.clone()).unwrap();
        let vp = widgets.preview(widget.clone()).unwrap();
        settings.apply(settings.settings()).unwrap();
        assert!(!p.parent().unwrap().join(WRITE_LOCK_NAME).exists());
        let parent = checked_parent(&p).unwrap();
        let lock = acquire_write_lock(&parent).unwrap();
        assert!(settings.apply(changed).unwrap_err().to_string().contains("lock"));
        assert!(hotkeys.apply(hp).unwrap_err().to_string().contains("lock"));
        assert!(widths.apply(wp).unwrap_err().to_string().contains("lock"));
        assert!(widgets.apply(vp).unwrap_err().to_string().contains("lock"));
        assert_eq!(fs::read_to_string(&p).unwrap(), source);
        drop(lock);
        // The first deliberate save succeeds after release. The other three
        // editors have the old byte snapshot and must reopen, never overwrite.
        settings.apply(changed).unwrap();
        let first = fs::read_to_string(&p).unwrap();
        let hp = hotkeys.preview(key.clone()).unwrap();
        let wp = widths.preview(width.clone()).unwrap();
        let vp = widgets.preview(widget.clone()).unwrap();
        assert!(hotkeys.apply(hp).is_err());
        assert!(widths.apply(wp).is_err());
        assert!(widgets.apply(vp).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), first);
        // Refreshed snapshots can then apply each change; no earlier preference lost.
        let mut hotkeys = HotkeyEditor::open(Some(&p)).unwrap();
        let hp = hotkeys.preview(key).unwrap();
        hotkeys.apply(hp).unwrap();
        let mut widths = LayoutWidthEditor::open(Some(&p)).unwrap();
        let wp = widths.preview(width).unwrap();
        widths.apply(wp).unwrap();
        let mut widgets = PanelWidgetEditor::open(Some(&p)).unwrap();
        let vp = widgets.preview(widget).unwrap();
        widgets.apply(vp).unwrap();
        let saved = fs::read_to_string(&p).unwrap();
        let c = Config::from_toml(&saved).unwrap();
        assert_eq!(c.desktop.wallpaper, Wallpaper::Amber);
        assert_eq!(c.hotkeys.bindings["launcher"], "Ctrl+Shift+Space");
        assert_eq!(c.layout.default_width_percent, 57);
        assert_eq!(c.layout.default_width_preset.as_deref(), Some("wide"));
        assert!(c.panel.widgets.is_empty());
        assert!(saved.contains("# preserved"));
        assert!(saved.contains("# widgets"));
        assert_eq!(fs::metadata(parent.join(WRITE_LOCK_NAME)).unwrap().len(), 0);
        // The persistent sentinel no longer holds a lock when Apply returns.
        drop(acquire_write_lock(&parent).unwrap());
    }

    #[test]
    fn malformed_config_and_foreign_nonempty_lock_are_never_overwritten() {
        let (_d, p) = fixture("[panel]\nwidgets=[");
        let parent = p.parent().unwrap();
        assert!(SettingsEditor::open(Some(&p)).is_err());
        assert!(PanelWidgetEditor::open(Some(&p)).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "[panel]\nwidgets=[");
        assert!(!parent.join(WRITE_LOCK_NAME).exists());
        fs::write(&p, "# valid\n").unwrap();
        let foreign = parent.join(WRITE_LOCK_NAME);
        fs::write(&foreign, "do not replace").unwrap();
        let mut settings = SettingsEditor::open(Some(&p)).unwrap();
        let mut changed = settings.settings();
        changed.wallpaper = Wallpaper::Amber;
        assert!(settings.apply(changed).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "# valid\n");
        assert_eq!(fs::read_to_string(&foreign).unwrap(), "do not replace");
    }

    #[cfg(unix)]
    #[test]
    fn linked_lock_or_config_parent_fail_closed_without_touching_target() {
        use std::os::unix::fs::symlink;
        let (_d, p) = fixture("# config\n");
        let parent=p.parent().unwrap();
        let other=tempfile::tempdir().unwrap();
        let target=other.path().join("unrelated");
        fs::write(&target, "").unwrap();
        let lock=parent.join(WRITE_LOCK_NAME);
        symlink(&target, &lock).unwrap();
        let mut e=SettingsEditor::open(Some(&p)).unwrap();
        let mut changed=e.settings();
        changed.wallpaper=Wallpaper::Amber;
        assert!(e.apply(changed).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "# config\n");
        assert_eq!(fs::read_to_string(&target).unwrap(), "");
        fs::remove_file(lock).unwrap();
        let redirect=other.path().join("redirect");
        symlink(parent,&redirect).unwrap();
        let mut redirected=SettingsEditor::open(Some(&redirect.join("config.toml"))).unwrap();
        assert!(redirected.apply(changed).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "# config\n");
        assert!(!parent.join(WRITE_LOCK_NAME).exists());
    }

    #[test]
    fn explicit_apply_preserves_comments_and_unrelated_settings() {
        let original = "# title\n[panel]\nenabled = false # my preference\nedge='top' # position\nheight_px=41\n\n[appearance]\naccent='#123456' # my custom color\n\n[terminal]\nsuggest_install=false\n";
        let (_d,p) = fixture(original);
        let mut e = SettingsEditor::open(Some(&p)).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(),original);
        let mut settings = e.settings();
        settings.panel_enabled = true;
        settings.panel_edge = Edge::Bottom;
        settings.replace_taskbar = true;
        settings.taskbar_mode = TaskbarMode::Hide;
        settings.wallpaper = Wallpaper::Monolith;
        e.apply(settings).unwrap();
        let result=fs::read_to_string(&p).unwrap();
        for preserved in ["# title","# my preference","# position","height_px=41","accent='#123456' # my custom color","suggest_install=false"] {
            assert!(result.contains(preserved), "missing {preserved}: {result}");
        }
        let merged=Config::from_toml(&result).unwrap();
        assert_eq!(DesktopSettings::from(&merged),settings);
        assert_eq!(merged.panel.height_px,41);
        assert_eq!(merged.appearance.accent,crate::Rgb::new(0x12,0x34,0x56));
        assert!(!merged.terminal.suggest_install);
        assert_eq!(e.settings(),settings);
    }

    #[test]
    fn concurrent_change_conflicts_without_overwriting() {
        let (_d,p) = fixture("[panel]\nenabled=false\n");
        let mut e = SettingsEditor::open(Some(&p)).unwrap();
        fs::write(&p,"# other edit\n[panel]\nenabled=false\n").unwrap();
        let mut settings=e.settings();
        settings.panel_enabled=true;
        assert!(e.apply(settings).unwrap_err().to_string().contains("changed"));
        assert_eq!(fs::read_to_string(&p).unwrap(),"# other edit\n[panel]\nenabled=false\n");
    }

    #[test]
    fn invalid_or_unknown_config_not_rewritten() {
        let (_d,p) = fixture("[panel]\nenabled=false\n");
        let mut e = SettingsEditor::open(Some(&p)).unwrap();
        let mut settings=e.settings();settings.replace_taskbar=true;
        assert!(e.apply(settings).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(),"[panel]\nenabled=false\n");
        fs::write(&p,"[future]\nunknown=true\n").unwrap();
        assert!(SettingsEditor::open(Some(&p)).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(),"[future]\nunknown=true\n");
    }

    #[test]
    fn missing_file_is_created_only_by_explicit_changed_apply_and_not_clobbered() {
        let d = tempfile::tempdir().unwrap();
        let p=d.path().join("nested").join("config.toml");
        let mut e=SettingsEditor{path:p.clone(), original:None, config:Config::default()};
        e.apply(e.settings()).unwrap();
        assert!(!p.parent().unwrap().exists());
        let mut settings=e.settings();
        settings.panel_enabled=true;
        e.apply(settings).unwrap();
        assert!(p.is_file());
        assert_eq!(Config::from_toml(&fs::read_to_string(&p).unwrap()).unwrap().panel.enabled,true);
        let mut lost=SettingsEditor{path:d.path().join("new.toml"),original:None,config:Config::default()};
        fs::write(lost.path(),"# concurrently created").unwrap();
        assert!(lost.apply(settings).is_err());
        assert_eq!(fs::read_to_string(lost.path()).unwrap(),"# concurrently created");
    }

    #[test]
    fn applying_taskbar_setting_preserves_effective_migrated_hotkeys() {
        let old=include_str!("../config.example.toml")
            .lines().filter(|l| !l.starts_with("replace_taskbar =") && !l.starts_with("taskbar_mode =")).collect::<Vec<_>>().join("\n")
            .replace(r#"launcher = "Win+D""#, r#"launcher = "Mod+Space""#)
            .replace(r#"focus-left = "Win+Left""#, r#"focus-left = "Mod+H""#)
            .replace(r#"focus-right = "Win+Right""#, r#"focus-right = "Mod+L""#)
            .replace(r#"focus-up = "Win+Up""#, r#"focus-up = "Mod+K""#)
            .replace(r#"focus-down = "Win+Down""#, r#"focus-down = "Mod+J""#)
            .replace(r#"workspace-1 = "Win+1""#, r#"workspace-1 = "Mod+1""#);
        let (_d,p)=fixture(&old);
        let previous=Config::from_toml(&old).unwrap();
        assert_eq!(previous.bindings().unwrap(),Config::default().bindings().unwrap());
        let mut e=SettingsEditor::open(Some(&p)).unwrap();
        let mut settings=e.settings();
        settings.panel_enabled=true;
        settings.replace_taskbar=true;
        settings.taskbar_mode=TaskbarMode::Hide;
        e.apply(settings).unwrap();
        let updated=Config::from_toml(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(updated.bindings().unwrap(),previous.bindings().unwrap());
    }

    #[test]
    fn inline_tables_and_bom_preserved_noop_is_read_only() {
        let original="\u{feff}panel = { enabled = false, edge='bottom', height_px=45 } # inline\n";
        let (_d,p)=fixture(original);
        let mut e=SettingsEditor::open(Some(&p)).unwrap();
        e.apply(e.settings()).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(),original);
        let mut settings=e.settings();settings.panel_enabled=true;
        e.apply(settings).unwrap();
        let result=fs::read_to_string(&p).unwrap();
        assert!(result.starts_with('\u{feff}')&&result.contains("# inline"));
        assert_eq!(Config::from_toml(&result).unwrap().panel.height_px,45);
    }
}

#[cfg(test)]
mod taskbar_mode_tests {
    use super::*;
    #[test]
    fn edit_taskbar_mode_preserves_existing_comment_and_cancel_is_read_only() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        let text = "[panel]\nenabled=true\nedge='bottom'\n[desktop]\nreplace_taskbar=true\ntaskbar_mode = 'auto_hide' # mode preference\n";
        fs::write(&p, text).unwrap();
        let mut editor = SettingsEditor::open(Some(&p)).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), text);
        let mut value = editor.settings();
        value.taskbar_mode = TaskbarMode::Hide;
        editor.apply(value).unwrap();
        let written = fs::read_to_string(&p).unwrap();
        assert!(written.contains("# mode preference"));
        assert_eq!(Config::from_toml(&written).unwrap().desktop.taskbar_mode, TaskbarMode::Hide);
    }

    #[test]
    fn new_marker_preserves_prior_stock_launcher_migration() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        let source = include_str!("../config.example.toml")
            .lines().filter(|l| !l.starts_with("taskbar_mode =")).collect::<Vec<_>>().join("\n")
            .replace(r#"launcher = "Win+D""#, r#"launcher = "Mod+Space""#);
        fs::write(&p, source).unwrap();
        let mut editor = SettingsEditor::open(Some(&p)).unwrap();
        let bindings = editor.config.bindings().unwrap();
        assert_eq!(bindings, Config::default().bindings().unwrap());
        let mut value = editor.settings();
        value.panel_enabled = true;
        value.replace_taskbar = true;
        value.taskbar_mode = TaskbarMode::Hide;
        editor.apply(value).unwrap();
        assert_eq!(editor.config.bindings().unwrap(), bindings);
        assert!(fs::read_to_string(&p).unwrap().contains(r#"launcher = "Win+D""#));
    }
}

#[cfg(test)]
mod profile_settings_tests {
    use super::*;
    #[test]
    fn explicit_profile_selection_preserves_toml_and_can_revert() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        let text = include_str!("../config.example.toml");
        fs::write(&p, text).unwrap();
        let mut editor = SettingsEditor::open(Some(&p)).unwrap();
        let stock = editor.config.bindings().unwrap();
        assert_eq!(editor.settings().keyboard_profile, KeyboardProfile::Stock);
        assert_eq!(editor.config.desktop.workspace_backend, crate::WorkspaceBackend::Native);
        assert_eq!(fs::read_to_string(&p).unwrap(), text);
        let mut value = editor.settings();
        value.keyboard_profile = KeyboardProfile::F24Mod;
        editor.apply(value).unwrap();
        let changed = fs::read_to_string(&p).unwrap();
        assert!(changed.contains("# Explicit keyboard profile"));
        assert!(changed.contains("# Native Windows desktops"));
        assert!(changed.contains(r#"focus-left = "Win+Left""#));
        assert_eq!(editor.settings(), value);
        assert!(editor.config.bindings().unwrap().iter().any(|b| b.action == "focus-left" && b.is_logical()));
        value.keyboard_profile = KeyboardProfile::Stock;
        editor.apply(value).unwrap();
        assert_eq!(editor.config.bindings().unwrap(), stock);
    }

    #[test]
    fn logical_profile_and_new_taskbar_markers_preserve_prior_stock_migration() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        let source = include_str!("../config.example.toml")
            .lines().filter(|l| !l.starts_with("taskbar_mode =") && !l.starts_with("replace_taskbar =")).collect::<Vec<_>>().join("\n")
            .replace(r#"launcher = "Win+D""#, r#"launcher = "Mod+Space""#)
            .replace(r#"focus-left = "Win+Left""#, r#"focus-left = "Mod+H""#)
            .replace(r#"focus-right = "Win+Right""#, r#"focus-right = "Mod+L""#)
            .replace(r#"focus-up = "Win+Up""#, r#"focus-up = "Mod+K""#)
            .replace(r#"focus-down = "Win+Down""#, r#"focus-down = "Mod+J""#)
            .replace(r#"workspace-1 = "Win+1""#, r#"workspace-1 = "Mod+1""#);
        fs::write(&p, source).unwrap();
        let mut editor = SettingsEditor::open(Some(&p)).unwrap();
        let mut value = editor.settings();
        value.keyboard_profile=KeyboardProfile::HoekMod;
        value.panel_enabled=true;
        value.replace_taskbar=true;
        value.taskbar_mode=TaskbarMode::Hide;
        editor.apply(value).unwrap();
        let bindings=editor.config.bindings().unwrap();
        assert_eq!(bindings, Config::from_toml("[hotkeys]\nprofile='hoek_mod'").unwrap().bindings().unwrap());
        assert_eq!(editor.config.desktop.taskbar_mode,TaskbarMode::Hide);
    }

    #[test]
    fn invalid_switch_with_custom_win_quit_does_not_write() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        let source = "# custom profile\n[hotkeys.bindings]\nquit = 'Win+Q'\nlauncher = 'Mod+F10'\n";
        fs::write(&p, source).unwrap();
        let mut editor = SettingsEditor::open(Some(&p)).unwrap();
        let mut value = editor.settings();
        value.keyboard_profile = KeyboardProfile::HoekMod;
        assert!(editor.apply(value).unwrap_err().to_string().contains("emergency quit"));
        assert_eq!(fs::read_to_string(&p).unwrap(), source);
    }
}

#[cfg(test)]
mod monitor_pref_settings_tests {
    use super::*;
    use crate::monitor_prefs::MonitorObservation;

    #[test]
    fn unrelated_apply_preserves_monitor_rules_comments_and_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let source = "\u{feff}# my laptop and desktop\n[panel]\nenabled=true # master\nscope='all' # desk setup\nedge='bottom'\n[[panel.monitors]]\nselector = 'primary' # dynamic\nheight_px=41\n[[panel.monitors]]\nselector = 'device:fixture-secondary' # known screen\nenabled=false # intentional\n[desktop]\nwallpaper='keep'\n";
        fs::write(&path, source).unwrap();
        let mut editor=SettingsEditor::open(Some(&path)).unwrap();
        let before=editor.config.panel.clone();
        assert_eq!(before.scope,PanelScope::All);
        assert_eq!(before.monitors.len(),2);
        let mut settings=editor.settings();
        settings.wallpaper=Wallpaper::Amber;
        editor.apply(settings).unwrap();
        let final_text=fs::read_to_string(&path).unwrap();
        assert!(final_text.starts_with('\u{feff}'));
        for preserved in ["# my laptop and desktop","enabled=true # master","scope='all' # desk setup",
            "selector = 'primary' # dynamic","height_px=41",
            "selector = 'device:fixture-secondary' # known screen","enabled=false # intentional"]
        {
            assert!(final_text.contains(preserved),"missing {preserved}: {final_text}");
        }
        let updated=Config::from_toml(&final_text).unwrap();
        assert_eq!(updated.panel,before);
        assert_eq!(updated.desktop.wallpaper,Wallpaper::Amber);
    }

    #[test]
    fn old_gui_cannot_enable_replacement_for_all_scope_and_does_not_write() {
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("config.toml");
        let source="# phase A\n[panel]\nenabled=true\nscope='all'\n[[panel.monitors]]\nselector='primary'\nheight_px=40\n";
        fs::write(&path,source).unwrap();
        let mut editor=SettingsEditor::open(Some(&path)).unwrap();
        let mut settings=editor.settings();
        settings.replace_taskbar=true;
        settings.taskbar_mode=TaskbarMode::AutoHide;
        assert!(editor.apply(settings).unwrap_err().to_string().contains("Phase A"));
        assert_eq!(fs::read_to_string(&path).unwrap(),source);
        assert!(!editor.settings().replace_taskbar);
        assert_eq!(editor.config.panel.scope,PanelScope::All);
    }

    #[test]
    fn master_disable_does_not_erase_a_saved_device_enable_rule() {
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("config.toml");
        let source="[panel]\nenabled=true\nscope='primary'\n[[panel.monitors]]\nselector='device:second'\nenabled=true # extra screen\n";
        fs::write(&path,source).unwrap();
        let mut editor=SettingsEditor::open(Some(&path)).unwrap();
        let observations=[
            MonitorObservation{runtime_id:1,stable_path:Some("first".into()),primary:true,dpi:96},
            MonitorObservation{runtime_id:2,stable_path:Some("second".into()),primary:false,dpi:144},
        ];
        assert!(editor.config.panel.monitor_prefs().resolve(&editor.config.panel,&observations)
            .unwrap().panels.iter().all(|p|p.enabled));
        let mut settings=editor.settings();
        settings.panel_enabled=false;
        editor.apply(settings).unwrap();
        let saved=fs::read_to_string(&path).unwrap();
        assert!(saved.contains("enabled=true # extra screen"));
        assert_eq!(editor.config.panel.monitors[0].enabled,Some(true));
        assert!(editor.config.panel.monitor_prefs().resolve(&editor.config.panel,&observations)
            .unwrap().panels.iter().all(|p|!p.enabled));
    }
}

#[cfg(test)]
mod scope_apply_tests {
    use super::*;
    #[test]
    fn scope_change_with_checked_replacement_is_rejected_until_explicitly_unchecked() {
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("config.toml");
        let source="# scope preference\n[panel]\nenabled=true\nscope='primary' # keep comment\n[[panel.monitors]]\nselector='primary'\nheight_px=41 # advanced rule\n[desktop]\nreplace_taskbar=true # opt in\n";
        fs::write(&path,source).unwrap();
        let mut editor=SettingsEditor::open(Some(&path)).unwrap();
        let mut settings=editor.settings();
        assert_eq!(settings.panel_scope,PanelScope::Primary);
        assert!(settings.replace_taskbar);
        settings.panel_scope=PanelScope::All;
        assert!(editor.apply(settings).unwrap_err().to_string().contains("Phase A"));
        assert_eq!(fs::read_to_string(&path).unwrap(),source);
        assert_eq!(editor.settings().panel_scope,PanelScope::Primary);
        assert!(editor.settings().replace_taskbar);

        // Only a second explicit Apply after the user unchecks replacement
        // changes both leaves. Preserve advanced per-monitor rules verbatim.
        settings.replace_taskbar=false;
        editor.apply(settings).unwrap();
        let saved=fs::read_to_string(&path).unwrap();
        assert!(saved.contains("# keep comment"));
        assert!(saved.contains("selector='primary'"));
        assert!(saved.contains("height_px=41 # advanced rule"));
        assert!(saved.contains("# opt in"));
        assert_eq!(editor.settings().panel_scope,PanelScope::All);
        assert!(!editor.settings().replace_taskbar);
        assert_eq!(editor.config.panel.monitors.len(),1);
    }
}

#[cfg(test)]
mod theme_settings_tests {
    use super::*;
    use crate::{theme_presets::builtin_theme, Rgb};

    #[test]
    fn chosen_base_preset_preserves_explicit_appearance_custom_definitions_and_comments() {
        let d=tempfile::tempdir().unwrap();
        let p=d.path().join("config.toml");
        let source="\u{feff}# saved theme\n[theme]\npreset='my-custom' # previous base\n[theme.presets.my-custom]\nbackground='#233344' # custom definition\nradius_px=5\n[appearance]\naccent='#123456' # my explicit accent\n[panel]\nscope='primary'\n";
        fs::write(&p,source).unwrap();
        let mut editor=SettingsEditor::open(Some(&p)).unwrap();
        assert_eq!(editor.settings().theme_preset,ThemePresetChoice::KeepCustom);
        assert_eq!(editor.theme_name(),"my-custom");
        assert!(editor.has_appearance_overrides());
        let before=editor.config.theme.clone();
        let mut settings=editor.settings();
        settings.theme_preset=ThemePresetChoice::Paper;
        editor.apply(settings).unwrap();
        let written=fs::read_to_string(&p).unwrap();
        for preserved in ["# saved theme","# previous base","[theme.presets.my-custom]",
            "background='#233344' # custom definition","radius_px=5","accent='#123456' # my explicit accent","scope='primary'"]
        {
            assert!(written.contains(preserved),"missing {preserved}: {written}");
        }
        assert!(written.starts_with('\u{feff}'));
        assert_eq!(editor.theme_name(),"paper");
        assert_eq!(editor.settings().theme_preset,ThemePresetChoice::Paper);
        assert_eq!(editor.config.theme.presets,before.presets);
        assert_eq!(editor.config.theme.explicit,before.explicit);
        assert_eq!(editor.config.appearance.background,builtin_theme("paper").unwrap().background);
        assert_eq!(editor.config.appearance.accent,Rgb::new(0x12,0x34,0x56));
    }

    #[test]
    fn new_preset_writes_only_selection_leaf_and_noop_is_read_only() {
        let d=tempfile::tempdir().unwrap();
        let p=d.path().join("config.toml");
        let source="# empty appearance defaults\n[panel]\nenabled=false\n";
        fs::write(&p,source).unwrap();
        let mut editor=SettingsEditor::open(Some(&p)).unwrap();
        assert_eq!(editor.settings().theme_preset,ThemePresetChoice::Graphite);
        assert!(!editor.has_appearance_overrides());
        editor.apply(editor.settings()).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
        let mut settings=editor.settings();
        settings.theme_preset=ThemePresetChoice::AmberNight;
        editor.apply(settings).unwrap();
        let saved=fs::read_to_string(&p).unwrap();
        assert!(saved.contains("# empty appearance defaults"));
        assert!(saved.contains("[theme]"));
        assert!(!saved.contains("[appearance]"));
        assert_eq!(editor.config.appearance,builtin_theme("amber-night").unwrap());
        // KeepCustom is not an implicit way to choose an arbitrary saved name.
        let mut invalid=editor.settings();
        invalid.theme_preset=ThemePresetChoice::KeepCustom;
        assert!(editor.apply(invalid).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(),saved);
    }

    #[test]
    fn legacy_exact_palette_migration_is_preserved_and_gui_does_not_resurrect_it() {
        let d=tempfile::tempdir().unwrap();
        let p=d.path().join("config.toml");
        let source="[appearance]\nbackground='#101419' # old stock\nforeground='#e7ecf0'\naccent='#72ded1'\nmuted='#95a0ad'\nradius_px=4\n";
        fs::write(&p,source).unwrap();
        let mut editor=SettingsEditor::open(Some(&p)).unwrap();
        let before=editor.config.resolved_theme().unwrap();
        assert!(before.migrated_legacy_palette);
        assert_eq!(editor.config.appearance.accent,builtin_theme("graphite").unwrap().accent);
        let mut settings=editor.settings();
        settings.theme_preset=ThemePresetChoice::Paper;
        assert!(editor.apply(settings).unwrap_err().to_string().contains("legacy palette"));
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
        assert_eq!(editor.config.resolved_theme().unwrap(),before);
        // Unrelated changes do not materialize or erase the legacy palette.
        let mut unrelated=editor.settings();
        unrelated.panel_enabled=true;
        editor.apply(unrelated).unwrap();
        let saved=fs::read_to_string(&p).unwrap();
        assert!(saved.contains("background='#101419' # old stock"));
        assert!(saved.contains("accent='#72ded1'"));
        assert!(!saved.contains("[theme]"));
        assert!(editor.config.resolved_theme().unwrap().migrated_legacy_palette);
    }
}

#[cfg(test)]
mod launcher_text_scale_settings_tests {
    use super::*;
    #[test]
    fn scale_apply_preserves_comments_theme_and_advanced_monitor_rules() {
        let d=tempfile::tempdir().unwrap();
        let p=d.path().join("config.toml");
        let source="\u{feff}# saved user preferences\n[theme]\npreset='my-dark'\n[theme.presets.my-dark]\nbackground='#223344' # custom\n[appearance]\naccent='#123456' # override\n[panel]\nscope='all'\n[[panel.monitors]]\nselector='primary'\nheight_px=41 # advanced\n[launcher]\nmax_results=12 # existing preference\ntext_scale_percent=110 # my readability\n";
        fs::write(&p,source).unwrap();
        let mut editor=SettingsEditor::open(Some(&p)).unwrap();
        let before_theme=editor.config.theme.clone();
        let before_panel=editor.config.panel.clone();
        let mut settings=editor.settings();
        assert_eq!(settings.launcher_text_scale_percent,110);
        settings.launcher_text_scale_percent=175;
        editor.apply(settings).unwrap();
        let saved=fs::read_to_string(&p).unwrap();
        assert!(saved.starts_with('\u{feff}'));
        for kept in ["# saved user preferences","preset='my-dark'","background='#223344' # custom",
            "accent='#123456' # override","scope='all'","selector='primary'","height_px=41 # advanced",
            "max_results=12 # existing preference","# my readability"]
        {
            assert!(saved.contains(kept),"missing {kept}: {saved}");
        }
        let c=Config::from_toml(&saved).unwrap();
        assert_eq!(c.theme,before_theme);
        assert_eq!(c.panel,before_panel);
        assert_eq!(c.launcher.max_results,12);
        assert_eq!(c.launcher.text_scale_percent,175);
        assert_eq!(c.launcher.scale_font_height(-20).unwrap(),-35);
        assert_eq!(editor.settings().launcher_text_scale_percent,175);
    }

    #[test]
    fn legacy_launcher_scale_default_noop_and_invalid_apply_are_read_only() {
        let d=tempfile::tempdir().unwrap();
        let p=d.path().join("config.toml");
        let source="# old launcher\n[launcher]\nmax_results=10 # keep\n";
        fs::write(&p,source).unwrap();
        let mut editor=SettingsEditor::open(Some(&p)).unwrap();
        assert_eq!(editor.settings().launcher_text_scale_percent,100);
        editor.apply(editor.settings()).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
        for invalid in [0,99,201,u16::MAX] {
            let mut attempted=editor.settings();
            attempted.launcher_text_scale_percent=invalid;
            attempted.panel_enabled=true; // no partial application on error
            assert!(editor.apply(attempted).unwrap_err().to_string().contains("100..200"));
            assert_eq!(fs::read_to_string(&p).unwrap(),source);
            assert!(!editor.settings().panel_enabled);
            assert_eq!(editor.settings().launcher_text_scale_percent,100);
        }
        let mut value=editor.settings();
        value.launcher_text_scale_percent=200;
        editor.apply(value).unwrap();
        let saved=fs::read_to_string(&p).unwrap();
        assert!(saved.contains("max_results=10 # keep"));
        assert_eq!(Config::from_toml(&saved).unwrap().launcher.text_scale_percent,200);
    }
}

// Future 0.2.3 one-action hotkey editor shares the snapshot/TOML helpers.
// Materialized logical overrides are explicit: Reset the affected action(s)
// to inherit profile defaults before switching to an incompatible profile.
// Never silently translate a user's bindings when changing profiles.
#[path = "hotkey_editor.rs"]
mod hotkey_editor;
pub use hotkey_editor::{HotkeyEdit, HotkeyEditor, HotkeyPreview, HotkeyRow};

// Future 2.x named-width selection is a separate typed, preview-first
// editor. It never writes an active runtime layout or per-monitor rules.
#[path = "layout_width_editor.rs"]
mod layout_width_editor;
pub use layout_width_editor::{LayoutWidthEditor, LayoutWidthOption, LayoutWidthPreview, LayoutWidthSelection};

// Future explicit panel-widget order/selection. Config-only, no live reflow.
#[path = "panel_widget_editor.rs"]
mod panel_widget_editor;
pub use panel_widget_editor::{PanelWidgetEditor, PanelWidgetPreview, PanelWidgetSelection};
