//! Explicit settings Apply API. No filesystem mutation on open. The editor
//! keeps a byte-exact optimistic snapshot and edits only the chosen values;
//! TOML syntax/trivia are retained by toml_edit rather than reserialization.
//! External editors that ignore locks can still race a filesystem rename,
//! so recheck the file immediately before atomic replacement.
use crate::{default_path, Config, ConfigError, Edge, KeyboardProfile, PanelScope, TaskbarMode, Wallpaper};
use std::io::{self, Read, Write};
use std::fs;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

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
        updated.appearance.migrate_legacy_palette();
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

        let bytes = text.into_bytes();
        let parent = self.path.parent().ok_or_else(|| error("Configuration has no parent directory"))?;
        fs::create_dir_all(parent).map_err(|e| io_error("cannot create configuration directory", parent, e))?;
        let mut temp = tempfile::Builder::new().prefix(".hoek-config-").tempfile_in(parent)
            .map_err(|e| io_error("cannot stage configuration", parent, e))?;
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
        self.ensure_unchanged()?;
        if self.original.is_some() {
            temp.persist(&self.path).map_err(|e| io_error("cannot replace configuration", &self.path, e.error))?;
        } else {
            temp.persist_noclobber(&self.path).map_err(|e| io_error("cannot create configuration", &self.path, e.error))?;
        }
        self.original = Some(bytes);
        self.config = updated;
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
