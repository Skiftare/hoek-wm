//! Bounded adversarial config QA atop the 0.5.3 shared writer lock.
//! Independent structural oracle, cross-schema validation and exact snapshot
//! round trips. Only temporary text fixtures; no desktop/window/native hooks.
use hoek_config::{
    Config, HotkeyEdit, HotkeyEditor, LayoutWidthEditor, LayoutWidthSelection,
    PanelWidget, PanelWidgetEditor, PanelWidgetSelection, SettingsEditor, Wallpaper,
};
use std::fs;
use std::path::{Path, PathBuf};

fn fixture(source: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, source).unwrap();
    (dir, path)
}

fn lock_path(path: &Path) -> PathBuf {
    path.parent().unwrap().join(".hoek-config-write.lock")
}

#[test]
fn exhaustive_fixed_widget_sequences_match_independent_oracle() {
    // All five-symbol sequences up to the exact allowed maximum: 3,906
    // cases. Oracle derives group and duplicate constraints from indices,
    // never calling the production group_rank/validate helper.
    use PanelWidget::*;
    let variants = [Workspaces, ManagedCount, Controller, Battery, Clock];
    let slugs = ["workspaces", "managed_count", "controller", "battery", "clock"];
    let groups = [0u8, 1, 1, 2, 2];
    let original = "# legacy widget selection absent\n[panel]\nheight_px=41\n";
    let (_d, p) = fixture(original);
    let editor = PanelWidgetEditor::open(Some(&p)).unwrap();
    assert_eq!(editor.selection(), PanelWidgetSelection::Default);
    let (mut checked, mut valid) = (0usize, 0usize);
    for len in 0..=5usize {
        for mut code in 0..5usize.pow(len as u32) {
            checked += 1;
            let mut list = Vec::new();
            let mut names = Vec::new();
            let mut seen = 0u8;
            let mut group = 0u8;
            let mut accept = true;
            for _ in 0..len {
                let i = code % 5;
                code /= 5;
                let bit = 1u8 << i;
                if seen & bit != 0 || groups[i] < group { accept = false; }
                seen |= bit;
                group = groups[i];
                list.push(variants[i]);
                names.push(format!("'{}'", slugs[i]));
            }
            let source = format!("[panel]\nwidgets=[{}]", names.join(","));
            let parsed = Config::from_toml(&source);
            assert_eq!(parsed.is_ok(), accept, "unexpected validity for {source}");
            if let Ok(config) = parsed {
                valid += 1;
                assert_eq!(config.panel.widgets, list, "list order changed");
                // All valid explicit selections, including [] and explicit
                // stock, preview without rewriting inherited stock.
                let selection = PanelWidgetSelection::Explicit(list.clone());
                let preview = editor.preview(selection.clone()).unwrap();
                assert!(preview.changed(), "explicit list collapsed into inherited stock");
                assert_eq!(preview.selection(), &selection);
                assert_eq!(preview.before(), &variants);
                assert_eq!(preview.after(), list.as_slice());
            }
        }
    }
    assert_eq!(checked, 3906);
    // 2 choices left × 5 ordered subsets center × 5 ordered subsets right.
    assert_eq!(valid, 50);
    assert_eq!(fs::read_to_string(&p).unwrap(), original);
    assert!(!lock_path(&p).exists());
}

#[test]
fn combined_schema_validity_never_depends_on_unrelated_selection() {
    // These are boundary and inactive-invalid cases, not another broad
    // key parser fuzz: test independent acceptance in a *combined* config.
    // The width tuple is the expected (stored numeric, effective width, gap).
    let widths = [
        ("[layout]\ngap_px=0\ndefault_width_percent=10\n", Some((10u8,10u8,0i32))),
        ("[layout]\ngap_px=96\ndefault_width_percent=100\n", Some((100,100,96))),
        ("[layout]\ndefault_width_percent=57\ndefault_width_preset='coding'\n[[layout.width_presets]]\nname='coding'\nwidth_percent=63\n", Some((57,63,8))),
        ("[layout]\ndefault_width_percent=9\n", None),
        ("[layout]\ngap_px=97\n", None),
        ("[layout]\ndefault_width_preset='half'\n[[layout.width_presets]]\nname='inactive'\nwidth_percent=101\n", None),
        ("[layout]\n[[layout.monitors]]\nselector='primary'\ndefault_width_percent=48\ndefault_width_preset='wide'\n", None),
    ];
    let widgets = [
        ("[]", true),
        ("['controller','managed_count','clock','battery']", true),
        ("['clock','controller']", false),
        ("['battery','battery']", false),
    ];
    let hotkeys = [
        ("grow='Ctrl+Shift+F10'\n", true),
        ("grow='Ctrl+Shift+F10'\nshrink='Ctrl+Shift+F10'\n", false),
        ("grow='Ctrl+Shift+F10'\nquit=''\n", false),
    ];
    let mut accepted = 0;
    let mut checked = 0;
    for profile in ["stock", "hoek_mod", "f24_mod"] {
        for (width, expected_width) in widths {
            for (list, list_valid) in widgets {
                for (overrides, keys_valid) in hotkeys {
                    checked += 1;
                    let source = format!("{width}[panel]\nwidgets={list}\n[hotkeys]\nprofile='{profile}'\n[hotkeys.bindings]\n{overrides}");
                    let parsed = Config::from_toml(&source);
                    let accept = expected_width.is_some() && list_valid && keys_valid;
                    assert_eq!(parsed.is_ok(), accept, "unexpected validity for {source}");
                    if let Ok(c) = parsed {
                        accepted += 1;
                        let (raw, effective, gap) = expected_width.unwrap();
                        assert_eq!(c.layout.default_width_percent, raw);
                        let layout = c.layout.resolve_global().unwrap();
                        assert_eq!((layout.default_width_percent, layout.gap_px), (effective, gap));
                        assert_eq!(c.hotkeys.bindings.get("grow").map(String::as_str), Some("Ctrl+Shift+F10"));
                        let keys = c.bindings().unwrap();
                        let grow = keys.iter().find(|k| k.action == "grow").unwrap();
                        assert_eq!((grow.modifiers, grow.vk), (6, 0x79));
                        assert!(keys.iter().any(|k| k.action == "quit" && !k.is_logical()));
                        assert_eq!(c.panel.widgets.len(), if list == "[]" { 0 } else { 4 });
                    }
                }
            }
        }
    }
    assert_eq!(checked, 252);
    assert_eq!(accepted, 18);
}

#[derive(Clone, Copy)]
enum Change { Desktop, Width, Hotkey, Widgets }

fn apply_one(path: &Path, change: Change) {
    let before = fs::read(path).unwrap();
    match change {
        Change::Desktop => {
            let mut editor = SettingsEditor::open(Some(path)).unwrap();
            let mut desired = editor.settings();
            desired.wallpaper = Wallpaper::Amber;
            assert_eq!(fs::read(path).unwrap(), before);
            editor.apply(desired).unwrap();
        }
        Change::Width => {
            let mut editor = LayoutWidthEditor::open(Some(path)).unwrap();
            let preview = editor.preview(LayoutWidthSelection::Preset("coding".into())).unwrap();
            assert!(preview.changed());
            assert_eq!(preview.before().default_width_percent, 57);
            assert_eq!(preview.after().default_width_percent, 63);
            assert_eq!(fs::read(path).unwrap(), before);
            editor.apply(preview).unwrap();
        }
        Change::Hotkey => {
            let mut editor = HotkeyEditor::open(Some(path)).unwrap();
            let preview = editor.preview(HotkeyEdit::Set { action:"launcher".into(), chord:"Ctrl+Shift+Space".into() }).unwrap();
            assert!(preview.changed());
            assert!(preview.materialized_actions().is_empty());
            assert_eq!(fs::read(path).unwrap(), before);
            editor.apply(preview).unwrap();
        }
        Change::Widgets => {
            let mut editor = PanelWidgetEditor::open(Some(path)).unwrap();
            let preview = editor.preview(PanelWidgetSelection::Explicit(vec![PanelWidget::Controller, PanelWidget::Clock])).unwrap();
            assert!(preview.changed());
            assert_eq!(fs::read(path).unwrap(), before);
            editor.apply(preview).unwrap();
        }
    }
}

#[test]
fn complete_semantic_roundtrip_for_regular_inline_and_dotted_toml() {
    // Equivalent configuration expressed via three valid TOML forms. Each
    // typed writer modifies its own leaf in a different sequence; all other
    // raw fields/rules/comments must survive, even when adding a missing leaf.
    let regular = "\u{feff}# saved\n[panel]\nenabled=true # keep-panel\nwidgets=['workspaces','clock']\n[[panel.monitors]]\nselector='primary'\nheight_px=41\n[layout]\ngap_px=11 # keep-layout\ndefault_width_percent=57\n[[layout.width_presets]]\nname='coding'\nwidth_percent=63\n[[layout.monitors]]\nselector='primary'\ngap_px=4\n[hotkeys]\nprofile='stock'\n[hotkeys.bindings]\ngrow='Ctrl+Shift+F10' # keep-hotkey\n[theme]\npreset='paper' # keep-theme\n";
    let inline = "\u{feff}# saved\npanel={enabled=true,widgets=['workspaces','clock'],monitors=[{selector='primary',height_px=41}]} # keep-panel\nlayout={gap_px=11,default_width_percent=57,width_presets=[{name='coding',width_percent=63}],monitors=[{selector='primary',gap_px=4}]} # keep-layout\nhotkeys={profile='stock',bindings={grow='Ctrl+Shift+F10'}} # keep-hotkey\ntheme={preset='paper'} # keep-theme\n";
    let dotted = "\u{feff}# saved\npanel.enabled=true # keep-panel\npanel.widgets=['workspaces','clock']\npanel.monitors=[{selector='primary',height_px=41}]\nlayout.gap_px=11 # keep-layout\nlayout.default_width_percent=57\nlayout.width_presets=[{name='coding',width_percent=63}]\nlayout.monitors=[{selector='primary',gap_px=4}]\nhotkeys.profile='stock'\nhotkeys.bindings.grow='Ctrl+Shift+F10' # keep-hotkey\ntheme.preset='paper' # keep-theme\n";
    let initial = Config::from_toml(regular).unwrap();
    for (source, sequence) in [
        (regular, [Change::Desktop, Change::Width, Change::Hotkey, Change::Widgets]),
        (inline, [Change::Widgets, Change::Hotkey, Change::Width, Change::Desktop]),
        (dotted, [Change::Hotkey, Change::Desktop, Change::Widgets, Change::Width]),
    ] {
        assert_eq!(Config::from_toml(source).unwrap(), initial);
        let (_d, path) = fixture(source);
        for change in sequence {
            apply_one(&path, change);
        }
        let saved = fs::read_to_string(&path).unwrap();
        let mut expected = initial.clone();
        expected.desktop.wallpaper = Wallpaper::Amber;
        expected.layout.default_width_preset = Some("coding".into());
        expected.hotkeys.bindings.insert("launcher".into(), "Ctrl+Shift+Space".into());
        expected.panel.widgets = vec![PanelWidget::Controller, PanelWidget::Clock];
        assert_eq!(Config::from_toml(&saved).unwrap(), expected);
        assert!(saved.starts_with('\u{feff}'));
        for comment in ["# saved", "# keep-panel", "# keep-layout", "# keep-hotkey", "# keep-theme"] {
            assert!(saved.contains(comment), "lost comment {comment} from {source}");
        }
        let lock = fs::symlink_metadata(lock_path(&path)).unwrap();
        assert!(lock.is_file() && lock.len() == 0);
    }
}

#[test]
fn noop_previews_require_fresh_snapshot_but_never_acquire_writer_lock() {
    let source = "# default selections are absent\n";
    let (_d, path) = fixture(source);
    let mut settings = SettingsEditor::open(Some(&path)).unwrap();
    let mut keys = HotkeyEditor::open(Some(&path)).unwrap();
    let mut width = LayoutWidthEditor::open(Some(&path)).unwrap();
    let mut widgets = PanelWidgetEditor::open(Some(&path)).unwrap();
    let reset_key = HotkeyEdit::Reset { action:"launcher".into() };
    let kp = keys.preview(reset_key.clone()).unwrap();
    let wp = width.preview(LayoutWidthSelection::NumericBaseline).unwrap();
    let vp = widgets.preview(PanelWidgetSelection::Default).unwrap();
    assert!(!kp.changed() && !wp.changed() && !vp.changed());
    assert!(!lock_path(&path).exists());
    // Hold a separate OS lock on the same sentinel. A fresh no-op is
    // read-only and must succeed even while a cooperating writer is busy.
    let lock = fs::OpenOptions::new().create_new(true).read(true).write(true)
        .open(lock_path(&path)).unwrap();
    lock.try_lock().unwrap();
    settings.apply(settings.settings()).unwrap();
    keys.apply(kp).unwrap();
    width.apply(wp).unwrap();
    widgets.apply(vp).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    drop(lock);
    // No-op candidates are still bound to their original snapshot; none
    // may report success against a changed/deleted preference file.
    let kp = keys.preview(reset_key).unwrap();
    let wp = width.preview(LayoutWidthSelection::NumericBaseline).unwrap();
    let vp = widgets.preview(PanelWidgetSelection::Default).unwrap();
    let newer = "# changed by another editor\n[panel]\nwidgets=[]\n";
    fs::write(&path, newer).unwrap();
    assert!(settings.apply(settings.settings()).is_err());
    assert!(keys.apply(kp).is_err());
    assert!(width.apply(wp).is_err());
    assert!(widgets.apply(vp).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    assert_eq!(fs::metadata(lock_path(&path)).unwrap().len(), 0);
}
