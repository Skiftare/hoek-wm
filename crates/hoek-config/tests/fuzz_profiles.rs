//! Deterministic profile/config stress cases for the 0.1.6 hardening sprint.
//! No real user config, system settings, keyboard hook or desktop state touched.
//! Native registration/protected Windows shortcut delivery is a separate host
//! contract; these tests exercise parser and editor invariants only.
use hoek_config::{
    Binding, Config, Edge, KeyboardProfile, SettingsEditor, TaskbarMode,
    Wallpaper, WorkspaceBackend, MOD_HOEK,
};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const PROFILES: [(&str, KeyboardProfile); 3] = [
    ("stock", KeyboardProfile::Stock),
    ("hoek_mod", KeyboardProfile::HoekMod),
    ("f24_mod", KeyboardProfile::F24Mod),
];

fn lookup<'a>(bindings: &'a [Binding], action: &str) -> Option<&'a Binding> {
    bindings.iter().find(|b| b.action == action)
}

fn assert_invariants(config: &Config) {
    config.validate().expect("successful parse must validate");
    assert_eq!(config.desktop.workspace_backend, WorkspaceBackend::Native);
    let bindings = config.bindings().expect("validated config must resolve");
    assert!(!bindings.is_empty());
    assert!(bindings.len() <= 35);
    let mut keys = HashSet::new();
    let mut actions = HashSet::new();
    for b in &bindings {
        assert!(keys.insert((b.modifiers, b.vk)), "duplicate chord: {b:?}");
        assert!(actions.insert(&b.action), "duplicate action: {b:?}");
        assert!(b.modifiers != 0 && b.modifiers & !(MOD_HOEK | 15) == 0);
        assert!(b.modifiers & (MOD_HOEK | 8) != (MOD_HOEK | 8));
        if config.hotkeys.profile == KeyboardProfile::Stock {
            assert!(!b.is_logical());
            assert!(config.logical_fallback_binding(b).is_none());
        } else {
            assert!(config.fallback_binding(b).is_none());
        }
        if config.hotkeys.profile == KeyboardProfile::F24Mod {
            assert_ne!(b.vk, 0x87, "F24 is the source, not a destination key");
        }
        for f in [config.fallback_binding(b), config.logical_fallback_binding(b)]
            .into_iter().flatten()
        {
            assert_eq!(f.action, b.action);
            assert!(!f.is_logical());
            assert_ne!((f.modifiers, f.vk), (b.modifiers, b.vk));
        }
    }
    let quit = lookup(&bindings, "quit").expect("mandatory native exit");
    assert!(!quit.is_logical());
    if config.hotkeys.profile != KeyboardProfile::Stock {
        assert_eq!(quit.modifiers & (8 | MOD_HOEK), 0);
    }
    assert!(config.fallback_binding(quit).is_none());
    assert!(config.logical_fallback_binding(quit).is_none());
}

#[test]
fn bounded_profile_modifier_action_chord_matrix() {
    // All combinations intentionally include invalid and conflicting choices.
    // 3 profiles × 6 modifiers × 5 actions × 18 chord candidates = 1620 cases.
    let mods = ["Win+Ctrl+Alt", "Ctrl+Alt", "Win", "Shift", "Hoek", "Ctrl+ctrl"];
    let actions = ["launcher", "focus-left", "quit", "workspace-9", "send-to-workspace-1"];
    let chords = [
        "", "Win+D", "Mod+Space", "Hoek+D", "Hoek+Shift+Left",
        "Ctrl+Alt+Shift+Q", "Win+L", "Ctrl+Alt+Delete", "Ctrl+Shift+F10",
        "Hoek+Win+D", "Hoek+F24", "Mod+Ctrl+Q", "Ctrl+F24",
        "Win+1", "Hoek+9", "Mod+F1", "A", "not-a-key",
    ];
    let mut accepted = [0usize; 3];
    let mut rejected = [0usize; 3];
    for (i, (profile, expected_profile)) in PROFILES.iter().copied().enumerate() {
        for modifier in mods {
            for action in actions {
                for chord in chords {
                    let source = format!(
                        "[hotkeys]\nprofile={profile:?}\nmod={modifier:?}\n[hotkeys.bindings]\n{action}={chord:?}\n"
                    );
                    match Config::from_toml(&source) {
                        Ok(config) => {
                            accepted[i] += 1;
                            assert_eq!(config.hotkeys.profile, expected_profile);
                            assert_eq!(config.hotkeys.modifier, modifier);
                            // A partial override table is never eligible for a
                            // full stock-table migration or silent rewriting.
                            assert_eq!(config.hotkeys.bindings.len(), 1);
                            assert_eq!(config.hotkeys.bindings.get(action).map(String::as_str), Some(chord));
                            assert_invariants(&config);
                            let bindings = config.bindings().unwrap();
                            if chord.is_empty() {
                                assert_ne!(action, "quit");
                                assert!(lookup(&bindings, action).is_none());
                            } else {
                                assert!(lookup(&bindings, action).is_some());
                            }
                        }
                        Err(_) => rejected[i] += 1,
                    }
                }
            }
        }
        assert!(accepted[i] > 0 && rejected[i] > 0, "matrix failed to cover {profile}");
    }
    assert_eq!(accepted.iter().sum::<usize>() + rejected.iter().sum::<usize>(), 1620);
}

#[test]
fn specific_custom_chords_and_emergency_constraints_are_not_silently_translated() {
    for (profile, _) in PROFILES {
        let custom = format!(
            "[hotkeys]\nprofile={profile:?}\n[hotkeys.bindings]\nlauncher='Ctrl+Shift+F10'\nquit='Ctrl+Alt+Shift+F11'\n"
        );
        let config = Config::from_toml(&custom).unwrap();
        assert_invariants(&config);
        let bindings = config.bindings().unwrap();
        let launch = lookup(&bindings, "launcher").unwrap();
        let quit = lookup(&bindings, "quit").unwrap();
        assert_eq!((launch.modifiers, launch.vk), (6, 0x79));
        assert_eq!((quit.modifiers, quit.vk), (7, 0x7a));
        assert!(config.fallback_binding(launch).is_none());
        assert!(config.logical_fallback_binding(launch).is_none());
    }
    for profile in ["hoek_mod", "f24_mod"] {
        for quit in ["", "Win+L", "Mod+Q", "Hoek+Q", "Ctrl+Alt+Delete", "Hoek+Win+Q"] {
            let input = format!("[hotkeys]\nprofile={profile:?}\n[hotkeys.bindings]\nquit={quit:?}\n");
            assert!(Config::from_toml(&input).is_err(), "unsafe logical quit accepted: {quit}");
        }
        let collision = format!("[hotkeys]\nprofile={profile:?}\n[hotkeys.bindings]\nlauncher='Ctrl+Alt+Shift+Q'\n");
        assert!(Config::from_toml(&collision).is_err(), "launcher stole emergency exit");
        let custom = format!("[hotkeys]\nprofile={profile:?}\n[hotkeys.bindings]\nlauncher='Hoek+Home'\n");
        let config = Config::from_toml(&custom).unwrap();
        let bindings = config.bindings().unwrap();
        let launch = lookup(&bindings, "launcher").unwrap();
        assert_eq!((launch.modifiers, launch.vk), (MOD_HOEK, 0x24));
        assert!(config.logical_fallback_binding(launch).is_none());
    }
    // Win+L is a native syntactically valid chord in stock; actual protected
    // registration is denied by the host rather than the parser. In either
    // case the parser/fallback layer must never claim a replacement quit.
    if let Ok(config) = Config::from_toml("[hotkeys.bindings]\nquit='Win+L'") {
        let bindings = config.bindings().unwrap();
        let quit = lookup(&bindings, "quit").unwrap();
        assert!(config.fallback_binding(quit).is_none());
        assert!(config.logical_fallback_binding(quit).is_none());
    }
}

#[test]
fn deterministic_malformed_toml_corpus_never_panics() {
    // Fixed LCG, bounded byte/string length, no external fuzzing dependency.
    const ALPHABET: &[char] = &[
        '[', ']', '=', '"', '\'', '.', '+', ' ', '#', '\n', '\r', '\t',
        'a', 'Z', '0', '9', '_', '-', '\\', '\0', 'я', '🦉', '\u{feff}',
    ];
    let mut state = 0x5eed_cafe_u64;
    let mut rejected = 0;
    for len in 0..=95usize {
        for _ in 0..4 {
            let mut source = String::new();
            for _ in 0..len {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                source.push(ALPHABET[((state >> 32) as usize) % ALPHABET.len()]);
            }
            match Config::from_toml(&source) {
                Ok(config) => assert_invariants(&config),
                Err(_) => rejected += 1,
            }
        }
    }
    assert!(rejected > 300);
    for malformed in [
        "[hotkeys]\nprofile='bad'",
        "[desktop]\nworkspace_backend='legacy'",
        "[hotkeys.bindings]\nlauncher='Win+D'\nlauncher='Mod+Space'",
        "[desktop]\ntaskbar_mode='hidden'",
        "[hotkeys]\nmod=['Ctrl','Alt']",
        "[panel]\nenabled=true\n[panel]\nedge='bottom'",
        "[[rules]]\nexe='**'\naction='tile'",
        "[layout]\ngap_px=99999999999999999999999999999",
    ] {
        assert!(Config::from_toml(malformed).is_err(), "accepted invalid fixture {malformed}");
    }
}

fn exact_old_stock() -> String {
    include_str!("../config.example.toml")
        .lines()
        .filter(|l| !l.starts_with("profile =") && !l.starts_with("workspace_backend =")
            && !l.starts_with("replace_taskbar =") && !l.starts_with("taskbar_mode ="))
        .collect::<Vec<_>>().join("\n")
        .replace("launcher = \"Win+D\"", "launcher = \"Mod+Space\"")
        .replace("focus-left = \"Win+Left\"", "focus-left = \"Mod+H\"")
        .replace("focus-right = \"Win+Right\"", "focus-right = \"Mod+L\"")
        .replace("focus-up = \"Win+Up\"", "focus-up = \"Mod+K\"")
        .replace("focus-down = \"Win+Down\"", "focus-down = \"Mod+J\"")
        .replace("workspace-1 = \"Win+1\"", "workspace-1 = \"Mod+1\"")
}

#[test]
fn exact_legacy_migration_is_read_only_and_modified_table_is_preserved() {
    let source = exact_old_stock();
    let (_dir, path) = fixture(source.as_bytes());
    let editor = SettingsEditor::open(Some(&path)).unwrap();
    assert_eq!(editor.settings().keyboard_profile, KeyboardProfile::Stock);
    assert_eq!(fs::read(&path).unwrap().as_slice(), source.as_bytes());
    let old = Config::from_toml(&source).unwrap();
    assert_eq!(old.bindings().unwrap(), Config::default().bindings().unwrap());
    assert_invariants(&old);

    let custom_source = source.replace("grow = \"Mod+Period\"", "grow = \"Ctrl+Shift+F10\"");
    fs::write(&path, &custom_source).unwrap();
    let custom = Config::from_toml(&custom_source).unwrap();
    assert_eq!(custom.hotkeys.bindings.get("focus-left").map(String::as_str), Some("Mod+H"));
    assert_eq!(custom.hotkeys.bindings.get("launcher").map(String::as_str), Some("Mod+Space"));
    let bindings = custom.bindings().unwrap();
    assert_eq!(lookup(&bindings, "grow").unwrap().vk, 0x79);
    assert_invariants(&custom);
    assert_eq!(fs::read_to_string(&path).unwrap(), custom_source);
}

fn fixture(bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, bytes).unwrap();
    (dir, path)
}
fn only_config(path: &Path) {
    let names = fs::read_dir(path.parent().unwrap())
        .unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>();
    assert_eq!(names, vec![path.file_name().unwrap().to_os_string()],
        "Apply left an unexpected temporary file");
}

/// Changed Apply intentionally leaves one persistent zero-byte advisory
/// lock. No staging files or other side effects may remain.
fn after_changed_apply(path: &Path, config_exists: bool) {
    let parent = path.parent().unwrap();
    let lock = parent.join(".hoek-config-write.lock");
    let metadata = fs::symlink_metadata(&lock).unwrap();
    assert!(metadata.is_file() && !metadata.file_type().is_symlink());
    assert_eq!(metadata.len(), 0, "settings lock must contain no user data");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        assert_eq!(metadata.file_attributes() & 0x400, 0,
            "settings lock may not be a reparse point");
    }
    let mut expected = vec![lock.file_name().unwrap().to_os_string()];
    if config_exists {
        expected.push(path.file_name().unwrap().to_os_string());
    }
    expected.sort();
    let mut names = fs::read_dir(parent)
        .unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>();
    names.sort();
    assert_eq!(names, expected, "Apply left an unexpected temporary file");
}

#[test]
fn invalid_malformed_bom_and_unknown_input_are_not_rewritten() {
    for source in [
        &b"[hotkeys"[..],
        &b"[future]\nunknown=true\n"[..],
        &b"\xff\xfe"[..],
        &b"\xef\xbb\xbf[desktop]\nworkspace_backend='legacy'\n"[..],
        &b"[hotkeys]\nprofile='hoek_mod'\n[hotkeys.bindings]\nquit='Win+Q'\n"[..],
    ] {
        let (_dir, path) = fixture(source);
        assert!(SettingsEditor::open(Some(&path)).is_err());
        assert_eq!(fs::read(&path).unwrap().as_slice(), source);
        only_config(&path);
    }
}

#[test]
fn competing_editors_and_deleted_snapshot_are_not_clobbered() {
    let source = b"# unchanged comment\n[panel]\nenabled=false\nedge='bottom'\n";
    let (_dir, path) = fixture(source);
    let mut first = SettingsEditor::open(Some(&path)).unwrap();
    let mut second = SettingsEditor::open(Some(&path)).unwrap();
    let mut change = first.settings();
    change.panel_enabled = true;
    first.apply(change).unwrap();
    let committed = fs::read(&path).unwrap();
    assert!(std::str::from_utf8(&committed).unwrap().contains("# unchanged comment"));

    let mut stale = second.settings();
    stale.wallpaper = Wallpaper::Amber;
    assert!(second.apply(stale).is_err());
    assert_eq!(fs::read(&path).unwrap(), committed);
    after_changed_apply(&path, true);

    let mut third = SettingsEditor::open(Some(&path)).unwrap();
    fs::remove_file(&path).unwrap();
    let mut attempted = third.settings();
    attempted.keyboard_profile = KeyboardProfile::F24Mod;
    assert!(third.apply(attempted).is_err());
    assert!(!path.exists(), "stale editor recreated removed config");
    after_changed_apply(&path, false);
}

#[test]
fn rejected_combined_settings_apply_has_no_partial_side_effects() {
    let source = b"# custom quit\n[hotkeys.bindings]\nquit='Win+Q'\n[panel]\nenabled=false\n";
    let (_dir, path) = fixture(source);
    let mut editor = SettingsEditor::open(Some(&path)).unwrap();
    let mut desired = editor.settings();
    desired.keyboard_profile = KeyboardProfile::HoekMod;
    desired.panel_enabled = true;
    desired.panel_edge = Edge::Bottom;
    desired.replace_taskbar = true;
    desired.taskbar_mode = TaskbarMode::Hide;
    desired.wallpaper = Wallpaper::Graphite;
    assert!(editor.apply(desired).is_err());
    assert_eq!(fs::read(&path).unwrap(), source);
    only_config(&path);

    // Rejected Apply neither modifies the snapshot nor prevents a subsequent
    // valid explicit update. The original custom quit remains untouched.
    let mut valid = editor.settings();
    valid.wallpaper = Wallpaper::Amber;
    editor.apply(valid).unwrap();
    let final_text = fs::read_to_string(&path).unwrap();
    assert!(final_text.contains("# custom quit"));
    assert!(final_text.contains("quit='Win+Q'"));
    let config = Config::from_toml(&final_text).unwrap();
    assert_eq!(config.desktop.wallpaper, Wallpaper::Amber);
    assert_eq!(config.hotkeys.profile, KeyboardProfile::Stock);
    assert!(!config.desktop.replace_taskbar);
    assert_invariants(&config);
    after_changed_apply(&path, true);
}

#[test]
fn oversized_file_is_not_loaded_or_truncated_by_settings_editor() {
    // Config editor explicitly limits input to 1 MiB. This is a safe temporary
    // file consisting only of a comment, not a real user configuration.
    let mut source = vec![b'x'; 1024 * 1024 + 1];
    source[0] = b'#';
    let (_dir, path) = fixture(&source);
    assert!(SettingsEditor::open(Some(&path)).is_err());
    assert_eq!(fs::read(&path).unwrap(), source);
    only_config(&path);
}

#[cfg(unix)]
#[test]
fn settings_editor_rejects_symlink_without_modifying_link_or_target() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.toml");
    let link = dir.path().join("config.toml");
    let source = b"# unrelated file\n[panel]\nenabled=false\n";
    fs::write(&target, source).unwrap();
    symlink(&target, &link).unwrap();
    assert!(SettingsEditor::open(Some(&link)).is_err());
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(fs::read(&target).unwrap().as_slice(), source);
}
