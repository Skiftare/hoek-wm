use super::*;

#[test]
fn empty_and_sample_match_builtins() {
    let builtin = Config::default();
    assert_eq!(builtin.layout.default_width_percent, 48);
    assert_eq!(Config::from_toml("").unwrap(), builtin);
    let labeled = Config::from_toml(include_str!("../config.example.toml")).unwrap();
    // The sample spells out several default bindings, with identical behavior.
    assert_eq!(labeled.bindings().unwrap(), builtin.bindings().unwrap());
    assert_eq!(labeled.layout, builtin.layout);
    assert_eq!(labeled.appearance, builtin.appearance);
    assert_eq!(labeled.panel, builtin.panel);
    assert_eq!(labeled.launcher, builtin.launcher);
    assert_eq!(labeled.rules, builtin.rules);
}

#[test]
fn triple_modifier_defaults_are_distinct_and_avoid_office_key() {
    let c = Config::default();
    assert_eq!(c.hotkeys.modifier, "Win+Ctrl+Alt");
    let b = c.bindings().unwrap();
    assert_eq!(b.len(), 34);
    assert_eq!(
        b.iter()
            .map(|b| (b.modifiers, b.vk))
            .collect::<HashSet<_>>()
            .len(),
        34
    );
    assert!(b.iter().all(|b| b.modifiers == 11));
    assert!(b.contains(&Binding {
        action: "move-left".into(),
        modifiers: 11,
        vk: 0x25
    }));
    assert!(b.contains(&Binding {
        action: "move-up".into(),
        modifiers: 11,
        vk: 0x26
    }));
    assert!(b.contains(&Binding {
        action: "send-to-workspace-1".into(),
        modifiers: 11,
        vk: 0x70
    }));
    assert!(b.contains(&Binding {
        action: "send-to-workspace-9".into(),
        modifiers: 11,
        vk: 0x78
    }));
    assert!(b.contains(&Binding {
        action: "quit".into(),
        modifiers: 11,
        vk: b'Q'.into()
    }));
}

#[test]
fn hotkeys_follow_mod_and_win32_key_codes() {
    let cfg = Config::from_toml(
        "[hotkeys]\nmod='Win'\n[hotkeys.bindings]\ngrow=''\nfocus-left='Mod+Home'",
    )
    .unwrap();
    let b = cfg.bindings().unwrap();
    assert!(b.contains(&Binding {
        action: "focus-left".into(),
        modifiers: 8,
        vk: 0x24
    }));
    assert!(b.contains(&Binding {
        action: "quit".into(),
        modifiers: 8,
        vk: b'Q'.into()
    }));
    assert!(b.contains(&Binding {
        action: "workspace-9".into(),
        modifiers: 8,
        vk: b'9'.into()
    }));
    assert!(!b.iter().any(|a| a.action == "grow"));
}

#[test]
fn invalid_configuration_is_rejected() {
    for s in [
        "[layout]\ngap_px=-1",
        "[layout]\ndefault_width_percent=101",
        "[appearance]\nradius_px=33",
        "[appearance]\naccent='#0gff00'",
        "[appearance]\naccent='cyan'",
        "[panel]\nheight_px=19",
        "[panel]\nedge='middle'",
        "[launcher]\nmax_results=0",
        "[layout]\ngaps=9",
        "[[rules]]\naction='tile'",
        "[[rules]]\nexe='foo*bar'\naction='float'",
        "[hotkeys.bindings]\nquit=''",
        "[hotkeys.bindings]\nfocus-left='mod+l'",
        "[hotkeys.bindings]\nfocus-left='A'",
        "[hotkeys.bindings]\nfoo='Mod+A'",
        "[hotkeys]\nmod='Ctrl+ctrl'",
        "[hotkeys.bindings]\nquit='Mod+Ctrl+Q'",
        "[hotkeys.bindings]\nquit='Win+Nonexistent'",
    ] {
        assert!(Config::from_toml(s).is_err(), "unexpectedly accepted: {s}");
    }
}

#[test]
fn first_matching_rule_wins_and_checks_both_selectors() {
    let cfg = Config::from_toml(
        r#"
[[rules]]
exe = "calc*"
class = "*Dialog"
action = "ignore"
[[rules]]
exe = "calculator.exe"
action = "float"
[[rules]]
class = "*widget*"
action = "float"
"#,
    )
    .unwrap();
    assert_eq!(
        cfg.window_policy(r"C:\Apps\Calculator.exe", "ChildDIALOG"),
        WindowPolicy::Ignore
    );
    assert_eq!(
        cfg.window_policy("CALCULATOR.EXE", "Window"),
        WindowPolicy::Float
    );
    assert_eq!(
        cfg.window_policy("other.exe", "NotAWidgetFrame"),
        WindowPolicy::Float
    );
    assert_eq!(cfg.window_policy("other.exe", "dialog"), WindowPolicy::Tile);
}

#[test]
fn missing_explicit_path_is_an_error_and_nothing_is_written() {
    let p = std::env::temp_dir().join(format!(
        "hoek-config-test-{}-uncreated/subdir/config.toml",
        std::process::id()
    ));
    assert!(!p.exists());
    assert!(load(Some(&p))
        .unwrap_err()
        .to_string()
        .contains("config.toml"));
    assert_eq!(load_at(&p, true).unwrap(), Config::default());
    assert!(!p.exists());
}

#[test]
fn supports_windows_utf8_bom_and_partial_tables() {
    let cfg = Config::from_toml("\u{feff}[panel]\nedge='bottom'").unwrap();
    assert_eq!(cfg.panel.edge, Edge::Bottom);
    assert_eq!(cfg.panel.height_px, 30);
    assert_eq!(cfg.appearance.radius_px, 0);
}
