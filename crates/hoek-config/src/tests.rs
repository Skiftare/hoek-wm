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
    assert_eq!(labeled.terminal, builtin.terminal);
    assert_eq!(labeled.desktop, builtin.desktop);
    assert_eq!(labeled.rules, builtin.rules);
}

#[test]
fn triple_modifier_defaults_are_distinct_and_avoid_office_key() {
    let c = Config::default();
    assert_eq!(c.hotkeys.modifier, "Win+Ctrl+Alt");
    let b = c.bindings().unwrap();
    assert_eq!(b.len(), 35);
    assert_eq!(
        b.iter()
            .map(|b| (b.modifiers, b.vk))
            .collect::<HashSet<_>>()
            .len(),
        35
    );
    assert!(b
        .iter()
        .filter(|b| b.action != "terminal" && b.action != "launcher" && !b.action.starts_with("focus-") && !b.action.starts_with("workspace-"))
        .all(|b| b.modifiers == 11));
    for (direction, vk) in [("left",0x25),("up",0x26),("right",0x27),("down",0x28)] {
        assert!(b.contains(&Binding { action: format!("focus-{direction}"), modifiers: 8, vk }));
    }
    for n in 1..=9 { assert!(b.contains(&Binding { action: format!("workspace-{n}"), modifiers: 8, vk: u32::from(b'0')+n })); }
    assert!(!b.iter().any(|b| b.modifiers == 8 && [b'H',b'J',b'K',b'L'].iter().any(|k| u32::from(*k) == b.vk)));
    assert!(b.contains(&Binding { action: "launcher".into(), modifiers: 8, vk: b'D'.into() }));
    assert!(b.contains(&Binding {
        action: "terminal".into(),
        modifiers: 8,
        vk: 0x0d
    }));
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
        "[hotkeys.bindings]\nfocus-left='Win+Right'",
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
    assert_eq!(cfg.panel.height_px, 38);
    assert_eq!(cfg.appearance.radius_px, 0);
}

#[test]
fn terminal_is_optional_independent_of_mod_and_rebindable() {
    let cfg = Config::from_toml("[hotkeys]\nmod='Ctrl+Alt'").unwrap();
    assert!(cfg.bindings().unwrap().contains(&Binding {
        action: "terminal".into(),
        modifiers: 8,
        vk: 0x0d
    }));
    assert_eq!(cfg.terminal, TerminalConfig::default());
    assert!(cfg.terminal.suggest_install);
    assert!(
        !Config::from_toml("[terminal]\nsuggest_install=false")
            .unwrap()
            .terminal
            .suggest_install
    );
    let cfg = Config::from_toml("[hotkeys.bindings]\nterminal='Mod+Enter'").unwrap();
    assert!(cfg.bindings().unwrap().contains(&Binding {
        action: "terminal".into(),
        modifiers: 11,
        vk: 0x0d
    }));
    let cfg = Config::from_toml("[hotkeys.bindings]\nterminal=''").unwrap();
    assert!(!cfg
        .bindings()
        .unwrap()
        .iter()
        .any(|b| b.action == "terminal"));
    assert!(Config::from_toml("[hotkeys.bindings]\nlauncher='Win+Enter'").is_err());
}

#[test]
fn terminal_arguments_and_paths_are_validated_without_file_access() {
    let cfg = Config::from_toml(
        r#"
[terminal]
program = 'C:\Program Files\Custom Terminal\terminal.EXE'
args = ["--profile", "My profile", ""]
"#,
    )
    .unwrap();
    assert_eq!(
        cfg.terminal.program.as_deref(),
        Some(r"C:\Program Files\Custom Terminal\terminal.EXE")
    );
    assert_eq!(cfg.terminal.args, ["--profile", "My profile", ""]);
    assert!(Config::from_toml("[terminal]\nprogram='D:/Tools/terminal.exe'").is_ok());
    for program in [
        "",
        "terminal.exe",
        r"C:terminal.exe",
        r"\terminal.exe",
        r"\\server\share\terminal.exe",
        r"\\?\C:\terminal.exe",
        r"C:\..\terminal.exe",
        r"C:\tools\terminal.cmd",
        r#"C:\tools\terminal.exe -n"#,
        r#""C:\tools\terminal.exe""#,
        r"C:\tools\terminal.exe:stream.exe",
        r"C:\tools\terminal.exe ",
        r"C:\tools\.\terminal.exe",
        r"C:\tools\\terminal.exe",
        r"C:\tools.\terminal.exe",
    ] {
        let s = format!("[terminal]\nprogram='{program}'");
        assert!(Config::from_toml(&s).is_err(), "unexpected path: {program}");
    }
    assert!(Config::from_toml("[terminal]\nargs=['--arg']").is_err());
    assert!(Config::from_toml(
        r#"[terminal]
program='C:\terminal.exe'
args=["\u0000"]"#
    )
    .is_err());
    let too_many = TerminalConfig {
        program: Some("C:/terminal.exe".to_string()),
        args: vec![String::new(); 65],
        ..TerminalConfig::default()
    };
    assert!(too_many.validate().is_err());
}

#[test]
fn old_palette_is_migrated_only_when_all_legacy_colors_match() {
    let old = r##"
[appearance]
radius_px = 4
background = "#101419"
foreground = "#e7ecf0"
accent = "#72ded1"
muted = "#95a0ad"
"##;
    let cfg = Config::from_toml(old).unwrap();
    let mut defaults = AppearanceConfig::default();
    defaults.radius_px = 4;
    assert_eq!(cfg.appearance, defaults);
    let custom = Config::from_toml(&old.replace("#101419", "#202020")).unwrap();
    assert_eq!(custom.appearance.background, Rgb::new(32, 32, 32));
    assert_eq!(custom.appearance.accent, Rgb::new(114, 222, 209));
    let partial = Config::from_toml("[appearance]\naccent='#72ded1'").unwrap();
    assert_eq!(partial.appearance.accent, Rgb::new(114, 222, 209));
}

#[test]
fn desktop_changes_are_opt_in_and_only_bundled_wallpapers_are_valid() {
    let c = Config::default();
    assert!(c.layout.prevent_minimize);
    assert!(!c.panel.enabled);
    assert_eq!(c.panel.edge, Edge::Bottom);
    assert!(!c.desktop.replace_taskbar);
    assert_eq!(c.desktop.taskbar_mode, TaskbarMode::AutoHide);
    assert_eq!(c.desktop.wallpaper, Wallpaper::Keep);
    assert_eq!(c.desktop.wallpaper.asset_name(), None);
    for (name, wallpaper, asset) in [
        ("graphite", Wallpaper::Graphite, "graphite.jpg"),
        ("amber", Wallpaper::Amber, "amber.jpg"),
        ("monolith", Wallpaper::Monolith, "monolith.jpg"),
    ] {
        let c = Config::from_toml(&format!(
            "[desktop]\nwallpaper='{name}'\n[layout]\nprevent_minimize=false"
        ))
        .unwrap();
        assert_eq!(c.desktop.wallpaper, wallpaper);
        assert_eq!(c.desktop.wallpaper.asset_name(), Some(asset));
        assert!(!c.panel.enabled);
        assert!(!c.layout.prevent_minimize);
    }
    for bad in [
        "../secret.jpg",
        "https://example.com/image.jpg",
        "unknown",
        "",
    ] {
        assert!(Config::from_toml(&format!("[desktop]\nwallpaper='{bad}'")).is_err());
    }
    assert!(Config::from_toml("[desktop]\nhide_taskbar='true'").is_err());
    assert!(Config::from_toml("[desktop]\nhide_taskbar=true").is_err());
    assert!(
        Config::from_toml("[panel]\nenabled=true")
            .unwrap()
            .panel
            .enabled
    );
}

#[test]
fn taskbar_replacement_requires_explicit_enabled_bottom_panel() {
    for s in [
        "[desktop]\nreplace_taskbar=true",
        "[desktop]\nreplace_taskbar=true\n[panel]\nenabled=false\nedge='bottom'",
        "[desktop]\nreplace_taskbar=true\n[panel]\nenabled=true\nedge='top'",
        "[desktop]\nreplace_taskbar='true'",
        "[desktop]\ntaskbar_mode='hidden'",
        "[desktop]\ntaskbar_mode='disable_explorer'",
        "[desktop]\ntaskbar_mode=true",
        "[desktop]\nreplace_taskbar=true\ntaskbar_mode='hide'\n[panel]\nenabled=true\nedge='top'",
    ] {
        assert!(Config::from_toml(s).is_err(), "{s}");
    }
    let c = Config::from_toml("[desktop]\nreplace_taskbar=true\n[panel]\nenabled=true").unwrap();
    assert!(c.desktop.replace_taskbar);
    assert_eq!(c.desktop.taskbar_mode, TaskbarMode::AutoHide);
    assert_eq!(c.panel.edge, Edge::Bottom);
    let hiding = Config::from_toml("[desktop]\nreplace_taskbar=true\ntaskbar_mode='hide'\n[panel]\nenabled=true").unwrap();
    assert_eq!(hiding.desktop.taskbar_mode, TaskbarMode::Hide);
    // A selected but disabled mode is harmless until user explicitly opts in.
    let inactive = Config::from_toml("[desktop]\ntaskbar_mode='hide'").unwrap();
    assert!(!inactive.desktop.replace_taskbar);
    let explicit_top = Config::from_toml("[panel]\nenabled=true\nedge='top'").unwrap();
    assert_eq!(explicit_top.panel.edge, Edge::Top);
}

#[test]
fn only_complete_old_stock_binding_profile_migrates() {
    let old = include_str!("../config.example.toml")
        .replace("focus-left = \"Win+Left\"", "focus-left = \"Mod+H\"")
        .replace("focus-right = \"Win+Right\"", "focus-right = \"Mod+L\"")
        .replace("focus-up = \"Win+Up\"", "focus-up = \"Mod+K\"")
        .replace("focus-down = \"Win+Down\"", "focus-down = \"Mod+J\"")
        .replace("workspace-1 = \"Win+1\"", "workspace-1 = \"Mod+1\"")
        .replace("launcher = \"Win+D\"", "launcher = \"Mod+Space\"");
    // A prior generated file lacked the new desktop key entirely.
    let old_without_new_key = old.lines().filter(|l| !l.starts_with("replace_taskbar =") && !l.starts_with("taskbar_mode =")).collect::<Vec<_>>().join("\n");
    let c = Config::from_toml(&old_without_new_key).unwrap();
    assert_eq!(c.bindings().unwrap(), Config::default().bindings().unwrap());
    // Explicitly reverting the new sample is a deliberate user customization.
    let reverted = Config::from_toml(&old).unwrap();
    assert!(reverted.bindings().unwrap().contains(&Binding { action: "focus-left".into(), modifiers: 11, vk: b'H'.into() }));
    let custom = Config::from_toml(&old_without_new_key.replace("grow = \"Mod+Period\"", "grow = \"Mod+F10\"")).unwrap();
    assert!(custom.bindings().unwrap().contains(&Binding { action: "focus-left".into(), modifiers: 11, vk: b'H'.into() }));
    let partial = Config::from_toml("[hotkeys.bindings]\nfocus-left='Mod+H'").unwrap();
    assert!(partial.bindings().unwrap().contains(&Binding { action: "focus-left".into(), modifiers: 11, vk: b'H'.into() }));
    let alternate = Config::from_toml("[hotkeys]\nmod='Ctrl+Alt'").unwrap();
    assert!(alternate.bindings().unwrap().contains(&Binding { action: "focus-right".into(), modifiers: 3, vk: b'L'.into() }));
}


#[test]
fn fallback_only_for_exact_stock_windows_shortcuts() {
    let c=Config::default();
    let b=c.bindings().unwrap();
    let lookup = |name:&str| b.iter().find(|b| b.action==name).unwrap();
    for (name,key) in [("focus-left",u32::from(b'H')),("focus-right",u32::from(b'L')),("focus-up",u32::from(b'K')),("focus-down",u32::from(b'J')),("terminal",0x0d),("launcher",0x20),("workspace-1",u32::from(b'1')),("workspace-9",u32::from(b'9'))] {
        assert_eq!(c.fallback_binding(lookup(name)),Some(Binding{action:name.into(),modifiers:11,vk:key}));
    }
    assert!(c.fallback_binding(lookup("move-left")).is_none());
    assert!(c.fallback_binding(lookup("quit")).is_none());
    assert!(c.fallback_binding(&Binding{action:"focus-right".into(),modifiers:8,vk:u32::from(b'L')}).is_none());
    let custom=Config::from_toml("[hotkeys.bindings]\nterminal='Win+Shift+Enter'").unwrap();
    let b=custom.bindings().unwrap();
    assert!(custom.fallback_binding(b.iter().find(|b|b.action=="terminal").unwrap()).is_none());
    let alt=Config::from_toml("[hotkeys]\nmod='Win'").unwrap();
    let b=alt.bindings().unwrap();
    assert!(alt.fallback_binding(b.iter().find(|b|b.action=="terminal").unwrap()).is_none());
}

#[test]
fn launcher_new_stock_migrates_prior_sample_only_and_preserves_custom_chords() {
    let source = include_str!("../config.example.toml");
    let old = source.lines().filter(|l| !l.starts_with("taskbar_mode =")).collect::<Vec<_>>().join("\n")
        .replace(r#"launcher = "Win+D""#, r#"launcher = "Mod+Space""#);
    let expected = Config::default().bindings().unwrap();
    assert_eq!(Config::from_toml(&old).unwrap().bindings().unwrap(), expected);
    let launcher_key = |c: &Config| c.bindings().unwrap().into_iter()
        .find(|b| b.action == "launcher").map(|b| (b.modifiers, b.vk));
    let customized = old.replace(r#"grow = "Mod+Period""#, r#"grow = "Mod+F10""#);
    assert_eq!(launcher_key(&Config::from_toml(&customized).unwrap()), Some((11,0x20)));
    let intentional = source.replace(r#"launcher = "Win+D""#, r#"launcher = "Mod+Space""#);
    assert_eq!(launcher_key(&Config::from_toml(&intentional).unwrap()), Some((11,0x20)));
    let partial = Config::from_toml("[hotkeys.bindings]\nlauncher='Mod+Space'").unwrap();
    assert_eq!(launcher_key(&partial), Some((11,0x20)));
    let custom_mod = Config::from_toml("[hotkeys]\nmod='Ctrl+Alt'").unwrap();
    assert_eq!(launcher_key(&custom_mod), Some((3,0x20)));
    let other_action_claims_new_chord = Config::from_toml("[hotkeys.bindings]\ngrow='Win+d'").unwrap();
    assert_eq!(launcher_key(&other_action_claims_new_chord), Some((11,0x20)));
    let custom_launcher = Config::from_toml("[hotkeys.bindings]\nlauncher='Win+Shift+D'").unwrap();
    let binding = custom_launcher.bindings().unwrap().into_iter().find(|b| b.action == "launcher").unwrap();
    assert_eq!((binding.modifiers, binding.vk), (12, u32::from(b'D')));
    assert!(custom_launcher.fallback_binding(&binding).is_none());
    assert_eq!(launcher_key(&Config::from_toml("[hotkeys.bindings]\nlauncher=''").unwrap()), None);
}

#[test]
fn logical_keyboard_profiles_are_opt_in_with_distinct_keys_and_native_exit() {
    assert_eq!(Config::default().hotkeys.profile, KeyboardProfile::Stock);
    assert!(!Config::default().bindings().unwrap().iter().any(Binding::is_logical));
    for (name, profile) in [("hoek_mod",KeyboardProfile::HoekMod),("f24_mod",KeyboardProfile::F24Mod)] {
        let c = Config::from_toml(&format!("[hotkeys]\nprofile='{name}'")).unwrap();
        assert_eq!(c.hotkeys.profile,profile);
        let b = c.bindings().unwrap();
        assert_eq!(b.len(),35);
        assert_eq!(b.iter().map(|b|(b.modifiers,b.vk)).collect::<HashSet<_>>().len(),35);
        assert_eq!(b.iter().filter(|b|b.is_logical()).count(),34);
        let lookup = |action:&str| b.iter().find(|b|b.action==action).unwrap();
        for (action, mods, vk) in [
            ("focus-left", MOD_HOEK, 0x25), ("focus-down", MOD_HOEK, 0x28),
            ("move-left", MOD_HOEK|4, 0x25), ("move-down", MOD_HOEK|4, 0x28),
            ("launcher", MOD_HOEK, u32::from(b'D')), ("terminal", MOD_HOEK, 0x0d),
            ("workspace-9", MOD_HOEK, u32::from(b'9')),
            ("send-to-workspace-9", MOD_HOEK, 0x78),
            ("quit", 7, u32::from(b'Q')),
        ] {
            assert_eq!((lookup(action).modifiers,lookup(action).vk),(mods,vk));
        }
        assert!(c.fallback_binding(lookup("launcher")).is_none());
        for (action, vk) in [
            ("focus-left",u32::from(b'H')), ("workspace-9",u32::from(b'9')),
            ("launcher",0x20), ("terminal",0x0d), ("move-left",0x25),
            ("send-to-workspace-9",0x78),
        ] {
            assert_eq!(c.logical_fallback_binding(lookup(action)),Some(Binding{action:action.into(),modifiers:11,vk}));
        }
        assert!(c.logical_fallback_binding(lookup("quit")).is_none());
    }
}

#[test]
fn logical_profile_sample_switch_and_custom_overrides_preserve_choices() {
    let source=include_str!("../config.example.toml");
    let stock=Config::from_toml(source).unwrap();
    let logical=Config::from_toml(&source.replace(r#"profile = "stock""#,r#"profile = "hoek_mod""#)).unwrap();
    assert_eq!(logical.hotkeys.bindings,stock.hotkeys.bindings); // unchanged raw TOML overrides
    assert_eq!(logical.bindings().unwrap(),Config::from_toml("[hotkeys]\nprofile='hoek_mod'").unwrap().bindings().unwrap());
    let custom=Config::from_toml("[hotkeys]\nprofile='hoek_mod'\n[hotkeys.bindings]\nlauncher='Win+Shift+D'\nfocus-left='Hoek+Home'\nquit='Ctrl+Alt+Shift+F11'").unwrap();
    let b=custom.bindings().unwrap();
    let lookup=|action:&str|b.iter().find(|b|b.action==action).unwrap();
    assert_eq!((lookup("launcher").modifiers,lookup("launcher").vk),(12,u32::from(b'D')));
    assert_eq!((lookup("focus-left").modifiers,lookup("focus-left").vk),(MOD_HOEK,0x24));
    assert!(custom.logical_fallback_binding(lookup("focus-left")).is_none());
    assert_eq!((lookup("quit").modifiers,lookup("quit").vk),(7,0x7a));
    let legacy=Config::from_toml("[hotkeys]\nprofile='f24_mod'\nmod='Ctrl+Alt'").unwrap();
    let b=legacy.bindings().unwrap();
    let launch=b.iter().find(|b|b.action=="launcher").unwrap();
    assert_eq!(legacy.logical_fallback_binding(launch).unwrap().modifiers,3);
}

#[test]
fn invalid_logical_profiles_and_unsafe_quit_are_rejected() {
    for s in [
        "[hotkeys]\nprofile='unknown'",
        "[hotkeys]\nmod='Hoek'",
        "[hotkeys.bindings]\nlauncher='Hoek+D'",
        "[hotkeys]\nprofile='hoek_mod'\n[hotkeys.bindings]\nlauncher='Hoek+Win+D'",
        "[hotkeys]\nprofile='hoek_mod'\n[hotkeys.bindings]\nlauncher='Hoek+Left'",
        "[hotkeys]\nprofile='hoek_mod'\n[hotkeys.bindings]\nquit='Hoek+Q'",
        "[hotkeys]\nprofile='hoek_mod'\n[hotkeys.bindings]\nquit='Win+Q'",
        "[hotkeys]\nprofile='f24_mod'\n[hotkeys.bindings]\nquit='Ctrl+F24'",
        "[hotkeys]\nprofile='f24_mod'\n[hotkeys.bindings]\nlauncher='Hoek+F24'",
    ] {
        assert!(Config::from_toml(s).is_err(),"unexpected acceptance: {s}");
    }
    let stock=Config::default();
    assert!(stock.logical_fallback_binding(&Binding{action:"launcher".into(),modifiers:MOD_HOEK,vk:u32::from(b'D')}).is_none());
}

#[test]
fn native_workspace_backend_is_default_and_no_artificial_fallback_is_configurable() {
    assert_eq!(Config::default().desktop.workspace_backend, WorkspaceBackend::Native);
    let prior=Config::from_toml("[panel]\nenabled=true\n[desktop]\nreplace_taskbar=true\ntaskbar_mode='hide'").unwrap();
    assert_eq!(prior.desktop.workspace_backend, WorkspaceBackend::Native);
    assert!(prior.desktop.replace_taskbar);
    assert_eq!(prior.desktop.taskbar_mode, TaskbarMode::Hide);
    let explicit=Config::from_toml("[desktop]\nworkspace_backend='native'").unwrap();
    assert_eq!(explicit.desktop.workspace_backend, WorkspaceBackend::Native);
    assert!(!explicit.desktop.replace_taskbar);
    for invalid in ["legacy","auto","artificial","unknown",""] {
        assert!(Config::from_toml(&format!("[desktop]\nworkspace_backend='{invalid}'")).is_err());
    }
}

#[test]
fn phase_a_monitor_preferences_are_optional_and_keep_old_primary_defaults() {
    let c=Config::from_toml("[panel]\nenabled=true\nedge='bottom'\nheight_px=40").unwrap();
    assert_eq!(c.panel.scope,PanelScope::Primary);
    assert!(c.panel.monitors.is_empty());
    assert_eq!(c.panel.monitor_prefs(),MonitorPrefs::default());
    let resolved=c.panel.monitor_prefs().resolve(&c.panel,&[
        monitor_prefs::MonitorObservation{runtime_id:10,stable_path:Some("fixture-a".into()),primary:true,dpi:96},
        monitor_prefs::MonitorObservation{runtime_id:20,stable_path:Some("fixture-b".into()),primary:false,dpi:144},
    ]).unwrap();
    assert!(resolved.panels[0].enabled);
    assert!(!resolved.panels[1].enabled);
    assert_eq!(resolved.panels[0].height_dip,40);
    assert_eq!(resolved.panels[1].dpi,144);
}

#[test]
fn phase_a_toml_per_monitor_rules_resolve_and_master_off_is_final() {
    let text=r#"
[panel]
enabled=true
scope="all"
edge="bottom"
height_px=38
[[panel.monitors]]
selector="primary"
height_px=41
[[panel.monitors]]
selector="device:fixture-secondary"
enabled=false
edge="top"
"#;
    let c=Config::from_toml(text).unwrap();
    assert_eq!(c.panel.scope,PanelScope::All);
    assert_eq!(c.panel.monitors.len(),2);
    let observations=[
        monitor_prefs::MonitorObservation{runtime_id:2,stable_path:Some("FIXTURE-SECONDARY".into()),primary:false,dpi:144},
        monitor_prefs::MonitorObservation{runtime_id:1,stable_path:Some("fixture-primary".into()),primary:true,dpi:120},
    ];
    let resolved=c.panel.monitor_prefs().resolve(&c.panel,&observations).unwrap();
    assert_eq!(resolved.panels[0].runtime_id,1);
    assert_eq!(resolved.panels[0].height_dip,41);
    assert!(resolved.panels[0].enabled);
    assert!(!resolved.panels[1].enabled);
    assert_eq!(resolved.panels[1].edge,Edge::Top);
    let off=Config::from_toml(&text.replace("enabled=true","enabled=false")).unwrap();
    assert!(off.panel.monitor_prefs().resolve(&off.panel,&observations).unwrap().panels.iter().all(|p|!p.enabled));
}

#[test]
fn phase_a_replacement_cannot_coexist_with_all_scope_or_extra_panels() {
    for mode in ["auto_hide","hide"] {
        let all=format!("[panel]\nenabled=true\nscope='all'\n[desktop]\nreplace_taskbar=true\ntaskbar_mode='{mode}'");
        assert!(Config::from_toml(&all).unwrap_err().to_string().contains("Phase A"));
        let legacy=format!("[panel]\nenabled=true\n[desktop]\nreplace_taskbar=true\ntaskbar_mode='{mode}'");
        let c=Config::from_toml(&legacy).unwrap();
        assert_eq!(c.panel.scope,PanelScope::Primary);
        assert!(c.desktop.replace_taskbar);
        for bad in [
            "[[panel.monitors]]\nselector='primary'\nenabled=false",
            "[[panel.monitors]]\nselector='primary'\nedge='top'",
            "[[panel.monitors]]\nselector='device:fixture-secondary'\nenabled=true",
        ] {
            let rule=format!("[panel]\nenabled=true\nscope='primary'\n{bad}\n[desktop]\nreplace_taskbar=true\ntaskbar_mode='{mode}'");
            assert!(Config::from_toml(&rule).is_err(),"unexpected unsafe replacement: {bad}");
        }
        let safe=format!("[panel]\nenabled=true\nscope='primary'\n[[panel.monitors]]\nselector='primary'\nheight_px=42\n[desktop]\nreplace_taskbar=true\ntaskbar_mode='{mode}'");
        assert!(Config::from_toml(&safe).is_ok());
    }
}

#[test]
fn phase_a_rejects_transient_and_duplicate_selectors_and_unknown_fields() {
    for invalid in [
        "[panel]\nscope='secondary'",
        "[[panel.monitors]]\nselector='DISPLAY1'",
        "[[panel.monitors]]\nselector='device:0x1234'",
        "[[panel.monitors]]\nselector='device:DISPLAY1'",
        "[[panel.monitors]]\nselector='device:a*'",
        "[[panel.monitors]]\nselector='primary'\nheight_px=97",
        "[[panel.monitors]]\nselector='primary'\nunknown=true",
        "[[panel.monitors]]\nselector='primary'\n[[panel.monitors]]\nselector='primary'",
        "[[panel.monitors]]\nselector='device:CCD-A'\n[[panel.monitors]]\nselector='device:ccd-a'",
    ] {
        assert!(Config::from_toml(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn theme_selection_resolves_existing_appearance_consumers_without_filling_missing_overrides() {
    let c=Config::from_toml("[theme]\npreset='paper'").unwrap();
    let expected=theme_presets::builtin_theme("paper").unwrap();
    assert_eq!(c.appearance,expected);
    assert!(c.theme.explicit.is_empty());
    assert_eq!(c.theme.preset.as_deref(),Some("paper"));
    let c=Config::from_toml("[theme]\npreset='paper'\n[appearance]\naccent='#c69b64'\nradius_px=7").unwrap();
    assert_eq!(c.appearance.background,expected.background);
    assert_eq!(c.appearance.accent,Rgb::new(198,155,100));
    assert_eq!(c.appearance.radius_px,7);
    assert_eq!(c.theme.explicit.accent,Some(Rgb::new(198,155,100)));
    assert_eq!(c.theme.explicit.background,None);
    assert_eq!(c.resolved_theme().unwrap().appearance,c.appearance);
}

#[test]
fn custom_named_theme_toml_is_flat_validated_and_preserves_old_explicit_leaves() {
    let c=Config::from_toml(r##"
[theme]
preset="desk-warm"
[theme.presets.desk-warm]
background="#242120"
radius_px=3
[appearance]
radius_px=0
foreground="#ababab"
"##).unwrap();
    assert_eq!(c.appearance.background,Rgb::new(36,33,32));
    assert_eq!(c.appearance.radius_px,0);
    assert_eq!(c.appearance.foreground,Rgb::new(171,171,171));
    assert_eq!(c.appearance.accent,AppearanceConfig::default().accent);
    assert_eq!(c.theme.presets["desk-warm"].radius_px,Some(3));
    for invalid in [
        "[theme]\npreset='missing'",
        "[theme]\npreset='PAPER'",
        "[theme]\nunknown=true",
        "[theme.presets.graphite]\nradius_px=2",
        "[theme.presets.bad]\nradius_px=99",
        "[theme.presets.bad]\naccent='#gggggg'",
        "[theme.presets.bad]\nunknown=true",
        "[appearance]\npreset='graphite'",
        "[appearance]\nunknown=true",
    ] {
        assert!(Config::from_toml(invalid).is_err(),"unexpected theme acceptance: {invalid}");
    }
}

#[test]
fn explicitly_selected_theme_does_not_treat_exact_old_colors_as_implicit_defaults() {
    let old=r##"
[appearance]
background="#101419"
foreground="#e7ecf0"
accent="#72ded1"
muted="#95a0ad"
radius_px=6
"##;
    let migrated=Config::from_toml(old).unwrap();
    assert!(migrated.resolved_theme().unwrap().migrated_legacy_palette);
    assert_eq!(migrated.appearance.accent,AppearanceConfig::default().accent);
    assert_eq!(migrated.appearance.radius_px,6);
    let explicit=Config::from_toml(&format!("[theme]\npreset='paper'\n{old}")).unwrap();
    assert!(!explicit.resolved_theme().unwrap().migrated_legacy_palette);
    assert_eq!(explicit.appearance.accent,Rgb::new(114,222,209));
    assert_eq!(explicit.appearance.radius_px,6);
}

#[test]
fn programmatic_theme_refresh_is_pure_and_invalid_selection_does_not_mutate_effective_palette() {
    let mut c=Config::default();
    c.theme.preset=Some("contrast".into());
    c.refresh_appearance().unwrap();
    assert_eq!(c.appearance,theme_presets::builtin_theme("contrast").unwrap());
    let before=c.appearance.clone();
    c.theme.preset=Some("missing".into());
    assert!(c.refresh_appearance().is_err());
    assert_eq!(c.appearance,before);
    assert!(c.validate().is_err());
}

#[test]
fn launcher_text_scale_default_legacy_and_bounds() {
    assert_eq!(Config::default().launcher.text_scale_percent,100);
    let old=Config::from_toml("[launcher]\nmax_results=11").unwrap();
    assert_eq!(old.launcher.max_results,11);
    assert_eq!(old.launcher.text_scale_percent,100);
    for percent in [100,125,175,200] {
        let c=Config::from_toml(&format!("[launcher]\nmax_results=8\ntext_scale_percent={percent}")).unwrap();
        assert_eq!(c.launcher.text_scale_percent,percent);
        assert!(c.validate().is_ok());
    }
    for value in ["0","99","201","-1","65536","'150'","150.5","true"] {
        let c=Config::from_toml(&format!("[launcher]\ntext_scale_percent={value}"));
        assert!(c.is_err(),"invalid text scale accepted: {value}");
    }
}

#[test]
fn font_height_scale_applies_once_after_dpi_and_preserves_sign() {
    let c=Config::from_toml("[launcher]\ntext_scale_percent=150").unwrap();
    for (base, expected) in [(0,0),(-20,-30),(20,30),(-17,-26),(17,26),(-1,-2),(1,2)] {
        assert_eq!(c.launcher.scale_font_height(base).unwrap(),expected);
    }
    // Existing DPI-derived height must not be subjected to another DPI factor.
    let c=Config::from_toml("[launcher]\ntext_scale_percent=200").unwrap();
    assert_eq!(c.launcher.scale_font_height(-24).unwrap(),-48);
    assert!(c.launcher.scale_font_height(i32::MAX).is_err());
    assert!(c.launcher.scale_font_height(i32::MIN).is_err());
    let identity=LauncherConfig::default();
    assert_eq!(identity.scale_font_height(i32::MIN).unwrap(),i32::MIN);
    assert_eq!(identity.scale_font_height(i32::MAX).unwrap(),i32::MAX);
    let invalid=LauncherConfig{ text_scale_percent:99, ..LauncherConfig::default() };
    assert!(invalid.scale_font_height(-20).is_err());
}

#[test]
fn layout_presets_optional_fields_preserve_legacy_numeric_defaults_and_custom_values() {
    let builtin=Config::default();
    let sample=Config::from_toml(include_str!("../config.example.toml")).unwrap();
    assert_eq!(sample.layout,builtin.layout);
    assert_eq!(sample.layout.default_width_preset,None);
    assert!(sample.layout.width_presets.is_empty());
    assert!(sample.layout.monitors.is_empty());
    assert_eq!(sample.layout.resolve_global().unwrap(),EffectiveLayout{
        gap_px:8,default_width_percent:48,width_preset:None,prevent_minimize:true
    });
    let old=Config::from_toml("[layout]\ngap_px=13\ndefault_width_percent=57\nprevent_minimize=false").unwrap();
    assert_eq!(old.layout.resolve_global().unwrap(),EffectiveLayout{
        gap_px:13,default_width_percent:57,width_preset:None,prevent_minimize:false
    });
    assert_eq!(old.layout.default_width_percent,57);
}

#[test]
fn layout_selected_named_defaults_resolve_without_rewriting_numeric_baseline() {
    let c=Config::from_toml(r#"
[layout]
gap_px=11
default_width_percent=52
default_width_preset="coding"
[[layout.width_presets]]
name="coding"
width_percent=63
[[layout.monitors]]
selector="primary"
gap_px=4
[[layout.monitors]]
selector="device:fixture-secondary"
default_width_percent=72
"#).unwrap();
    assert_eq!(c.layout.gap_px,11);
    assert_eq!(c.layout.default_width_percent,52); // raw legacy preference unchanged
    assert_eq!(c.layout.default_width_preset.as_deref(),Some("coding"));
    let global=c.layout.resolve_global().unwrap();
    assert_eq!((global.gap_px,global.default_width_percent),(11,63));
    assert_eq!(global.width_preset.as_deref(),Some("coding"));
    let observed=[
        monitor_prefs::MonitorObservation{runtime_id:2,stable_path:Some("FIXTURE-SECONDARY".into()),primary:false,dpi:144},
        monitor_prefs::MonitorObservation{runtime_id:1,stable_path:Some("fixture-primary".into()),primary:true,dpi:96},
    ];
    let resolved=c.layout.resolve_monitors(&observed).unwrap();
    assert_eq!(resolved.global,global);
    assert_eq!(resolved.monitors[0].runtime_id,1);
    assert_eq!((resolved.monitors[0].layout.gap_px,resolved.monitors[0].layout.default_width_percent),(4,63));
    assert_eq!((resolved.monitors[1].layout.gap_px,resolved.monitors[1].layout.default_width_percent),(11,72));
    assert_eq!(resolved.monitors[1].layout.width_preset,None);
    assert_eq!(resolved.monitors[1].dpi,144);
    assert_eq!(resolved.rule_status,vec![monitor_prefs::RuleStatus::Matched{runtime_id:1},
        monitor_prefs::RuleStatus::Matched{runtime_id:2}]);
    assert_eq!(c.layout.default_width_percent,52);
    assert_eq!(c.layout.gap_px,11);
}

#[test]
fn layout_schema_rejects_duplicate_reserved_missing_and_transient_values() {
    for invalid in [
        "[layout]\ndefault_width_preset='missing'",
        "[layout]\ndefault_width_preset=''",
        "[[layout.width_presets]]\nname='half'\nwidth_percent=55",
        "[[layout.width_presets]]\nname='coding'\nwidth_percent=101",
        "[[layout.width_presets]]\nname='same'\nwidth_percent=30\n[[layout.width_presets]]\nname='same'\nwidth_percent=50",
        "[[layout.monitors]]\nselector='primary'\ngap_px=97",
        "[[layout.monitors]]\nselector='device:DISPLAY1'\ngap_px=4",
        "[[layout.monitors]]\nselector='device:ccd-one'\ndefault_width_preset='absent'",
        "[[layout.monitors]]\nselector='primary'\ndefault_width_percent=60\ndefault_width_preset='wide'",
        "[[layout.monitors]]\nselector='primary'\ncommand='calc'",
        "[[layout.monitors]]\nselector='device:CCD-X'\n[[layout.monitors]]\nselector='device:ccd-x'",
    ] {
        assert!(Config::from_toml(invalid).is_err(),"unexpected layout acceptance: {invalid}");
    }
}

#[test]
fn layout_settings_editor_noop_and_unrelated_apply_preserve_named_rules_and_comments() {
    let d=tempfile::tempdir().unwrap();
    let p=d.path().join("config.toml");
    let source="\u{feff}# saved layout\n[layout]\ngap_px=13 # numeric baseline\ndefault_width_percent=57\ndefault_width_preset='coding' # deliberate named choice\n[[layout.width_presets]]\nname='coding'\nwidth_percent=64 # custom\n[[layout.monitors]]\nselector='primary'\ngap_px=5 # laptop\n[[layout.monitors]]\nselector='device:fixture-secondary'\ndefault_width_percent=72 # PC\n[theme]\npreset='paper'\n";
    std::fs::write(&p,source).unwrap();
    let before=Config::from_toml(source).unwrap().layout;
    let mut editor=SettingsEditor::open(Some(&p)).unwrap();
    editor.apply(editor.settings()).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(),source);
    let mut settings=editor.settings();
    settings.wallpaper=Wallpaper::Amber;
    editor.apply(settings).unwrap();
    let saved=std::fs::read_to_string(&p).unwrap();
    assert!(saved.starts_with('\u{feff}'));
    for preserved in ["# saved layout","gap_px=13 # numeric baseline","default_width_percent=57",
        "default_width_preset='coding' # deliberate named choice","width_percent=64 # custom",
        "selector='primary'","gap_px=5 # laptop","selector='device:fixture-secondary'","default_width_percent=72 # PC","preset='paper'"]
    {
        assert!(saved.contains(preserved),"missing {preserved}");
    }
    let c=Config::from_toml(&saved).unwrap();
    assert_eq!(c.layout,before);
    assert_eq!(c.layout.resolve_global().unwrap().default_width_percent,64);
    assert_eq!(c.desktop.wallpaper,Wallpaper::Amber);
}


#[test]
fn legacy_panel_widgets_preserve_stock_and_explicit_empty_is_distinct() {
    let c = Config::from_toml("[panel]\nenabled=true\nedge='bottom'").unwrap();
    assert_eq!(c.panel.widgets, PanelWidget::DEFAULT_ORDER);
    assert_eq!(Config::default().panel.widgets, PanelWidget::DEFAULT_ORDER);
    assert_eq!(
        Config::from_toml(include_str!("../config.example.toml")).unwrap().panel.widgets,
        PanelWidget::DEFAULT_ORDER
    );
    let empty = Config::from_toml("[panel]\nwidgets=[]").unwrap();
    assert!(empty.panel.widgets.is_empty());
    assert_eq!(empty.panel.enabled, Config::default().panel.enabled);
    assert_ne!(empty.panel, Config::default().panel);
}

#[test]
fn widgets_accept_subsets_and_order_within_existing_groups_only() {
    use PanelWidget::*;
    for (input, expected) in [
        ("['workspaces','controller','managed_count','clock','battery']", vec![Workspaces,Controller,ManagedCount,Clock,Battery]),
        ("['controller','clock']",vec![Controller,Clock]),
        ("['battery']",vec![Battery]),
        ("[]",vec![]),
    ] {
        let c=Config::from_toml(&format!("[panel]\nwidgets={input}")).unwrap();
        assert_eq!(c.panel.widgets,expected);
        c.panel.validate_widgets().unwrap();
    }
    assert_eq!(PanelWidget::DEFAULT_ORDER.map(PanelWidget::slug),
        ["workspaces","managed_count","controller","battery","clock"]);
}

#[test]
fn widgets_reject_invalid_names_duplicates_paths_cross_group_and_types() {
    for input in [
        "['clock','controller']",
        "['managed_count','workspaces']",
        "['battery','workspaces']",
        "['clock','clock']",
        "['workspaces','managed_count','controller','battery','clock','controller']",
        "['Clock']",
        "['network']",
        "['https://example.invalid/widget']",
        "['C:\\\\unsafe.exe']",
        "[{name='clock',command='calc'}]",
        "[1]",
        "'clock'",
    ] {
        assert!(Config::from_toml(&format!("[panel]\nwidgets={input}")).is_err(), "accepted invalid widget list {input}");
    }
    let mut c = Config::default();
    c.panel.widgets = vec![PanelWidget::Clock, PanelWidget::Workspaces];
    assert!(c.validate().is_err());
    c.panel.widgets = vec![PanelWidget::Battery, PanelWidget::Battery];
    assert!(c.panel.validate_widgets().is_err());
}

#[test]
fn unrelated_settings_apply_preserves_widget_list_comments_and_monitor_rules() {
    let d=tempfile::tempdir().unwrap();
    let p=d.path().join("config.toml");
    let source="# local configuration\n[panel]\nenabled=true\nwidgets=['workspaces','clock'] # intentionally minimal\n[[panel.monitors]]\nselector='primary'\nheight_px=41 # laptop\n";
    std::fs::write(&p,source).unwrap();
    let mut editor=SettingsEditor::open(Some(&p)).unwrap();
    editor.apply(editor.settings()).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(),source);
    let mut settings=editor.settings();
    settings.wallpaper=Wallpaper::Amber;
    editor.apply(settings).unwrap();
    let saved=std::fs::read_to_string(&p).unwrap();
    for kept in ["# local configuration","widgets=['workspaces','clock'] # intentionally minimal","height_px=41 # laptop"] {
        assert!(saved.contains(kept),"missing {kept}");
    }
    let c=Config::from_toml(&saved).unwrap();
    assert_eq!(c.panel.widgets,vec![PanelWidget::Workspaces,PanelWidget::Clock]);
    assert_eq!(c.desktop.wallpaper,Wallpaper::Amber);
}
