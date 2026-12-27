//! Shared configuration: loading is read-only. User-supplied paths must exist.
//! See `config.example.toml` for the public on-disk format.
use serde::{de::Error as _, Deserialize, Deserializer};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    pub layout: LayoutConfig,
    /// Effective palette/corners for existing panel, hub, launcher and daemon
    /// consumers. Raw explicit leaves are retained separately in theme.explicit.
    pub appearance: AppearanceConfig,
    pub theme: ThemeSpec,
    pub panel: PanelConfig,
    pub launcher: LauncherConfig,
    pub terminal: TerminalConfig,
    pub desktop: DesktopConfig,
    pub hotkeys: HotkeyConfig,
    pub rules: Vec<WindowRule>,
}

/// The on-disk [theme] table contains only selection and custom presets.
/// Explicit appearance leaves retain their historical [appearance] location.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawTheme {
    preset: Option<String>,
    presets: BTreeMap<String, ThemePatch>,
}

/// Deserialize optional appearance leaves BEFORE defaults are filled in.
/// Deserializing directly into AppearanceConfig would erase the distinction
/// between a missing leaf and a legitimate explicitly chosen graphite color.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawConfig {
    layout: LayoutConfig,
    appearance: ThemePatch,
    theme: RawTheme,
    panel: PanelConfig,
    launcher: LauncherConfig,
    terminal: TerminalConfig,
    desktop: DesktopConfig,
    hotkeys: HotkeyConfig,
    rules: Vec<WindowRule>,
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = RawConfig::deserialize(d)?;
        let theme = ThemeSpec {
            preset: raw.theme.preset,
            presets: raw.theme.presets,
            explicit: raw.appearance,
        };
        let appearance = theme.resolve().map_err(D::Error::custom)?.appearance;
        Ok(Self {
            layout: raw.layout, appearance, theme, panel: raw.panel,
            launcher: raw.launcher, terminal: raw.terminal, desktop: raw.desktop,
            hotkeys: raw.hotkeys, rules: raw.rules,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutConfig {
    /// Legacy numeric baseline (DIPs); no automatic effective mutation.
    pub gap_px: i32,
    /// Legacy numeric baseline; preserved even with an explicit named preset.
    pub default_width_percent: u8,
    /// Restore user-minimized tiled windows; Hoek-managed parking remains allowed.
    pub prevent_minimize: bool,
    /// Optional future declarative width selection; consumers must explicitly
    /// resolve it, not treat the stored legacy numeric width as rewritten.
    pub default_width_preset: Option<String>,
    pub width_presets: Vec<NamedWidthPreset>,
    /// Optional per-monitor logical preferences, using verified device/primary selectors.
    pub monitors: Vec<MonitorLayoutRule>,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            gap_px: 8,
            default_width_percent: 48,
            prevent_minimize: true,
            default_width_preset: None,
            width_presets: Vec::new(),
            monitors: Vec::new(),
        }
    }
}

impl LayoutConfig {
    pub fn layout_prefs(&self) -> LayoutPrefs {
        LayoutPrefs {
            default_width_preset: self.default_width_preset.clone(),
            width_presets: self.width_presets.clone(),
            monitors: self.monitors.clone(),
        }
    }

    /// Future manager foundation: validated effective logical global layout.
    /// No OS action, no file mutation, and no existing column state change.
    pub fn resolve_global(&self) -> Result<EffectiveLayout, ConfigError> {
        self.layout_prefs().resolve_global(self)
            .map_err(|e| ConfigError(e.to_string()))
    }

    /// Future manager foundation: resolve a supplied native observation,
    /// preserving exact primary/device matching and ambiguity diagnostics.
    /// Actual geometry/DPI scaling and window management remain with the host.
    pub fn resolve_monitors(
        &self, observations: &[monitor_prefs::MonitorObservation],
    ) -> Result<ResolvedLayouts, ConfigError> {
        self.layout_prefs().resolve(self, observations)
            .map_err(|e| ConfigError(e.to_string()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let hex = s
            .strip_prefix('#')
            .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| D::Error::custom("expected a six-digit color, e.g. \"#0e1116\""))?;
        let n = u32::from_str_radix(hex, 16).map_err(D::Error::custom)?;
        Ok(Self::new((n >> 16) as u8, (n >> 8) as u8, n as u8))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppearanceConfig {
    pub radius_px: u8,
    pub background: Rgb,
    pub foreground: Rgb,
    pub accent: Rgb,
    pub muted: Rgb,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            radius_px: 0,
            background: Rgb::new(27, 27, 29),
            foreground: Rgb::new(236, 232, 225),
            accent: Rgb::new(198, 155, 100),
            muted: Rgb::new(160, 154, 146),
        }
    }
}


/// A bundled original desktop background or an explicit no-change selection.
/// Untrusted external filenames are not accepted as wallpaper selectors.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wallpaper {
    #[default]
    Keep,
    Graphite,
    Amber,
    Monolith,
}

impl Wallpaper {
    pub const fn asset_name(self) -> Option<&'static str> {
        match self {
            Self::Keep => None,
            Self::Graphite => Some("graphite.jpg"),
            Self::Amber => Some("amber.jpg"),
            Self::Monolith => Some("monolith.jpg"),
        }
    }
}

/// Select the native taskbar behavior only when replacement is explicitly enabled.
/// Existing configurations without the setting retain standard Windows auto-hide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarMode {
    #[default]
    AutoHide,
    Hide,
}

/// The native workspace implementation is the only supported backend.
/// A host unable to use it must report it as unavailable, not silently
/// substitute artificial workspaces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceBackend {
    #[default]
    Native,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DesktopConfig {
    pub workspace_backend: WorkspaceBackend,
    /// Opt in to native taskbar replacement for an enabled bottom panel.
    /// Session owner restores original native state when Hoek exits.
    pub replace_taskbar: bool,
    /// Ignored until replace_taskbar is explicitly enabled.
    pub taskbar_mode: TaskbarMode,
    /// Keep the original wallpaper unless a bundled asset is explicitly selected.
    pub wallpaper: Wallpaper,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Top,
    Bottom,
}

/// Fixed first-party bottom-panel widgets. This is data-only configuration:
/// no plugin names, paths, command strings, scripts or external providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelWidget {
    Workspaces,
    ManagedCount,
    Controller,
    Battery,
    Clock,
}

impl PanelWidget {
    pub const DEFAULT_ORDER: [Self; 5] = [
        Self::Workspaces, Self::ManagedCount, Self::Controller, Self::Battery, Self::Clock,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Workspaces => "workspaces",
            Self::ManagedCount => "managed_count",
            Self::Controller => "controller",
            Self::Battery => "battery",
            Self::Clock => "clock",
        }
    }

    /// Left = 0, center = 1, right = 2. Layout remains in its existing
    /// ownership group; users may reorder only within a group.
    pub const fn group_rank(self) -> u8 {
        match self {
            Self::Workspaces => 0,
            Self::ManagedCount | Self::Controller => 1,
            Self::Battery | Self::Clock => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PanelConfig {
    /// Master switch: per-monitor rules cannot override false.
    pub enabled: bool,
    pub edge: Edge,
    pub height_px: u16,
    /// Optional ordered built-in module strip for bottom panels only.
    /// Omitted preserves the entire stock registry; [] disables all modules.
    /// Apps, active-window label, date and Deactivate remain shell controls.
    pub widgets: Vec<PanelWidget>,
    /// Phase A defaults to the previous primary-only panel.
    pub scope: PanelScope,
    /// Durable primary/verified CCD device selectors; never runtime handles or
    /// volatile display numbers. Disconnected rules remain in the file.
    pub monitors: Vec<MonitorRule>,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            edge: Edge::Bottom,
            height_px: 38,
            widgets: PanelWidget::DEFAULT_ORDER.to_vec(),
            scope: PanelScope::Primary,
            monitors: Vec::new(),
        }
    }
}

impl PanelConfig {
    /// Validate the complete fixed widget list before renderer use. Empty is
    /// valid; a cross-group move is an error rather than silently reordered.
    pub fn validate_widgets(&self) -> Result<(), ConfigError> {
        ensure(self.widgets.len() <= PanelWidget::DEFAULT_ORDER.len(),
            "panel.widgets: at most five built-in widgets")?;
        for (i, widget) in self.widgets.iter().enumerate() {
            ensure(!self.widgets[..i].contains(widget),
                format!("panel.widgets: duplicate '{}'", widget.slug()))?;
        }
        ensure(self.widgets.windows(2).all(|pair| pair[0].group_rank() <= pair[1].group_rank()),
            "panel.widgets: preserve left/center/right groups (workspaces; managed_count/controller; battery/clock)")?;
        Ok(())
    }

    /// Snapshot of the pure monitor preferences used by the future panel
    /// host. The runtime adapter owns discovery and AppBar/recovery readiness.
    pub fn monitor_prefs(&self) -> MonitorPrefs {
        MonitorPrefs {
            scope: self.scope,
            monitors: self.monitors.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LauncherConfig {
    pub max_results: usize,
    /// Additional launcher font scale, applied once to the already
    /// DPI-resolved font height. Does not modify Windows text scale.
    pub text_scale_percent: u16,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self { max_results: 8, text_scale_percent: 100 }
    }
}

impl LauncherConfig {
    fn validate_text_scale(&self) -> Result<(), ConfigError> {
        ensure((100..=200).contains(&self.text_scale_percent),
            "launcher.text_scale_percent: expected 100..200")
    }

    /// Scale a signed font height (e.g. LOGFONT.lfHeight) exactly once.
    /// Input is the renderer's already-DPI-resolved height, not an unscaled
    /// logical pixel size. Preserve negative character-height semantics,
    /// round to the nearest integer, and reject overflow/invalid percentages.
    /// This pure helper never changes the OS or allocates a font.
    pub fn scale_font_height(&self, base: i32) -> Result<i32, ConfigError> {
        self.validate_text_scale()?;
        let magnitude = i64::from(base).abs() * i64::from(self.text_scale_percent);
        let rounded = (magnitude + 50) / 100;
        let signed = if base < 0 { -rounded } else { rounded };
        i32::try_from(signed).map_err(|_| ConfigError("launcher: scaled font height out of range".into()))
    }
}

/// Optional user-selected terminal. Omitting program uses the native fallback order.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalConfig {
    pub program: Option<String>,
    pub args: Vec<String>,
    /// Offer the Windows Terminal installation page at most once per session.
    pub suggest_install: bool,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            program: None,
            args: Vec::new(),
            suggest_install: true,
        }
    }
}

impl TerminalConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(program) = &self.program {
            ensure(
                valid_terminal_exe(program),
                "terminal.program: expected an absolute local-drive .exe path, without quotes or traversal",
            )?;
        } else {
            ensure(
                self.args.is_empty(),
                "terminal.args: requires terminal.program",
            )?;
        }
        ensure(
            self.args.len() <= 64
                && self.args.iter().all(|arg| arg.encode_utf16().count() <= 4096
                    && !arg.chars().any(|c| c.is_control()))
                && self.args.iter().map(|arg| arg.encode_utf16().count() + 1).sum::<usize>() <= 12000,
            "terminal.args: expected at most 64 literal arguments, without control characters (12000 UTF-16 units total)",
        )
    }
}

/// Lexically validate a local Windows path on every build host without opening it.
/// Availability is checked only when the user requests a terminal launch.
fn valid_terminal_exe(program: &str) -> bool {
    let b = program.as_bytes();
    if b.len() < 7
        || program.encode_utf16().count() > 4096
        || !b[0].is_ascii_alphabetic()
        || b[1] != b':'
        || !matches!(b[2], b'/' | b'\\')
    {
        return false;
    }
    let rest = &program[3..];
    if rest
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    let mut components = rest.split(['/', '\\']);
    let Some(last) = components.next_back() else {
        return false;
    };
    let valid_component =
        |component: &str| !component.trim().is_empty() && !component.ends_with([' ', '.']);
    valid_component(last)
        && last.len() > 4
        && last.to_ascii_lowercase().ends_with(".exe")
        && components.all(valid_component)
}

/// Opt-in logical keyboard modifier sources. Stock does not consume any
/// physical Windows key through a hook. F24 assumes an externally mapped key;
/// choosing it does not install a system-wide key map.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardProfile {
    #[default]
    Stock,
    HoekMod,
    F24Mod,
}

/// Internal logical modifier bit. NEVER pass this bit to RegisterHotKey.
pub const MOD_HOEK: u32 = 16;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HotkeyConfig {
    pub profile: KeyboardProfile,
    #[serde(rename = "mod")]
    pub modifier: String,
    /// Overrides, keyed by action slug. An empty string disables an optional action.
    pub bindings: BTreeMap<String, String>,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            profile: KeyboardProfile::Stock,
            modifier: "Win+Ctrl+Alt".to_owned(),
            bindings: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowPolicy {
    Tile,
    Float,
    Ignore,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowRule {
    /// Case-insensitive basename, with an optional leading/trailing '*'.
    pub exe: Option<String>,
    /// Case-insensitive window class, with an optional leading/trailing '*'.
    pub class: Option<String>,
    pub action: WindowPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub action: String,
    /// MOD_ALT=1, MOD_CONTROL=2, MOD_SHIFT=4, MOD_WIN=8;
    /// MOD_HOEK=16 is internal and must not be sent to RegisterHotKey.
    pub modifiers: u32,
    /// Windows virtual-key code. No keyboard hooks/Win32 dependencies in this crate.
    pub vk: u32,
}

impl Binding {
    pub fn is_logical(&self) -> bool {
        self.modifiers & MOD_HOEK != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(String);
impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ConfigError {}

/// Returns None when LOCALAPPDATA is missing or empty. No directory is created.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(|s| PathBuf::from(s).join("Hoek").join("config.toml"))
}

/// Explicit --config paths must exist; a missing default file means built-ins.
/// Syntax and IO errors never result in rewriting the file.
pub fn load(explicit: Option<&Path>) -> Result<Config, ConfigError> {
    let path = explicit.map(Path::to_owned).or_else(default_path);
    match path {
        None => Ok(Config::default()),
        Some(p) => load_at(&p, explicit.is_none()),
    }
}

fn load_at(path: &Path, allow_missing: bool) -> Result<Config, ConfigError> {
    match fs::read_to_string(path) {
        Ok(s) => Config::from_toml(&s).map_err(|e| ConfigError(format!("{}: {e}", path.display()))),
        Err(e) if allow_missing && e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(ConfigError(format!("{}: {e}", path.display()))),
    }
}

fn ensure(ok: bool, message: impl Into<String>) -> Result<(), ConfigError> {
    if ok {
        Ok(())
    } else {
        Err(ConfigError(message.into()))
    }
}

impl Config {
    pub fn from_toml(input: &str) -> Result<Self, ConfigError> {
        let mut cfg: Self = toml::from_str(input.trim_start_matches('\u{feff}'))
            .map_err(|e| ConfigError(e.to_string()))?;
        cfg.hotkeys.migrate_legacy_navigation(input);
        cfg.validate()?;
        Ok(cfg)
    }

    /// Resolve the selected theme without touching disk. Call refresh after a
    /// programmatic change to raw theme selection or explicit leaves.
    pub fn resolved_theme(&self) -> Result<ResolvedTheme, ConfigError> {
        self.theme.resolve().map_err(|e| ConfigError(e.to_string()))
    }

    pub fn refresh_appearance(&mut self) -> Result<(), ConfigError> {
        self.appearance = self.resolved_theme()?.appearance;
        Ok(())
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        self.layout.layout_prefs().validate(&self.layout)
            .map_err(|e| ConfigError(e.to_string()))?;
        self.theme.validate().map_err(|e| ConfigError(e.to_string()))?;
        ensure(
            self.appearance.radius_px <= 32,
            "appearance.radius_px: expected 0..32",
        )?;
        self.panel.validate_widgets()?;
        self.panel.monitor_prefs().validate(&self.panel)
            .map_err(|e| ConfigError(e.to_string()))?;
        ensure(
            (1..=64).contains(&self.launcher.max_results),
            "launcher.max_results: expected 1..64",
        )?;
        self.launcher.validate_text_scale()?;
        self.terminal.validate()?;
        ensure(!self.desktop.replace_taskbar || (self.panel.enabled && self.panel.edge == Edge::Bottom),
            "desktop.replace_taskbar: requires panel.enabled=true and panel.edge=bottom")?;
        if self.desktop.replace_taskbar {
            // Phase A: do not infer multi-monitor native taskbar replacement.
            // Runtime must still require a supported actual topology and the
            // resolved primary AppBar ready before performing any mutation.
            ensure(self.panel.scope == PanelScope::Primary,
                "desktop.replace_taskbar: panel.scope=all is unsupported in Phase A; keep native taskbars")?;
            for (index, rule) in self.panel.monitors.iter().enumerate() {
                if rule.selector == "primary" {
                    ensure(rule.enabled != Some(false) && rule.edge != Some(Edge::Top),
                        format!("desktop.replace_taskbar: panel.monitors[{index}] disables or moves the primary panel to top"))?;
                } else {
                    // A device rule may name a secondary output at any future
                    // topology; explicit activation of another device must
                    // not coexist with the old single-panel replacement.
                    ensure(rule.enabled != Some(true),
                        format!("desktop.replace_taskbar: panel.monitors[{index}] enables a device-specific panel; unsupported in Phase A"))?;
                }
            }
        }
        ensure(self.rules.len() <= 256, "rules: maximum 256 entries")?;
        for (i, rule) in self.rules.iter().enumerate() {
            ensure(
                rule.exe.is_some() || rule.class.is_some(),
                format!("rules[{i}]: specify exe and/or class"),
            )?;
            for (name, value) in [("exe", &rule.exe), ("class", &rule.class)] {
                if let Some(s) = value {
                    let interior = s.strip_prefix('*').unwrap_or(s);
                    let interior = interior.strip_suffix('*').unwrap_or(interior);
                    ensure(!s.trim().is_empty() && s.len() <= 256 && !interior.contains('*')
                           && !s.chars().any(|c| c.is_control() || c == '?') && s != "**",
                           format!("rules[{i}].{name}: expected an exact name or pattern with '*' only at the ends"))?;
                }
            }
        }
        self.bindings()?;
        Ok(())
    }

    /// The first rule matching every supplied selector wins. No process access is performed.
    pub fn window_policy(&self, exe: &str, class: &str) -> WindowPolicy {
        let base = exe.rsplit(['/', '\\']).next().unwrap_or(exe).to_lowercase();
        let class = class.to_lowercase();
        self.rules
            .iter()
            .find(|r| {
                r.exe.as_deref().map_or(true, |s| matches_name(s, &base))
                    && r.class.as_deref().map_or(true, |s| matches_name(s, &class))
            })
            .map_or(WindowPolicy::Tile, |r| r.action)
    }

    /// One conservative alternative for a stock Windows chord that the OS
    /// refused to register. The host decides whether to try it after all
    /// requested primary chords, and reports the actual mapping.
    /// No fallback for custom action/chord choices or protected Win+L.
    pub fn fallback_binding(&self, binding: &Binding) -> Option<Binding> {
        if self.hotkeys.profile != KeyboardProfile::Stock || binding.is_logical() {
            return None;
        }
        let modifier = parse_modifiers(&self.hotkeys.modifier).ok()?;
        let defaults = default_bindings();
        let primary = defaults.get(&binding.action)?;
        if self.hotkeys.bindings.get(&binding.action).is_some_and(|custom| custom != primary) {
            return None;
        }
        let (primary_mods, primary_vk) = parse_chord(primary, modifier).ok()?;
        if (primary_mods, primary_vk) != (binding.modifiers, binding.vk) {
            return None;
        }
        let key = match binding.action.as_str() {
            "terminal" => 0x0d,
            "launcher" if modifier == 11 => 0x20,
            // A custom Mod profile has its own legacy navigation defaults.
            // Never silently substitute chords in that profile.
            "focus-left" if modifier == 11 => u32::from(b'H'),
            "focus-down" if modifier == 11 => u32::from(b'J'),
            "focus-up" if modifier == 11 => u32::from(b'K'),
            "focus-right" if modifier == 11 => u32::from(b'L'),
            action if modifier == 11 && action.starts_with("workspace-") => {
                let n: u32 = action.strip_prefix("workspace-")?.parse().ok()?;
                if !(1..=9).contains(&n) { return None; }
                u32::from(b'0') + n
            }
            _ => return None,
        };
        if (modifier, key) == (primary_mods, primary_vk) { return None; }
        Some(Binding {action: binding.action.clone(), modifiers: modifier, vk: key})
    }

    /// A reported, native-only alternative if the optional logical hook
    /// itself failed to install. The host MUST first attempt regular native
    /// primaries, avoid duplicates, and diagnose fallback activation.
    /// Custom logical choices are never silently translated.
    pub fn logical_fallback_binding(&self, binding: &Binding) -> Option<Binding> {
        if self.hotkeys.profile == KeyboardProfile::Stock || !binding.is_logical() {
            return None;
        }
        let modifier = parse_modifiers(&self.hotkeys.modifier).ok()?;
        let mut logical = default_bindings();
        logical_defaults(&mut logical);
        let primary = logical.get(&binding.action)?;
        if !self.hotkeys.is_exact_stock_table(modifier)
            && self.hotkeys.bindings.get(&binding.action).is_some_and(|custom| custom != primary)
        {
            return None;
        }
        if parse_chord(primary, modifier).ok()? != (binding.modifiers, binding.vk) {
            return None;
        }
        let mut legacy = default_bindings();
        legacy_navigation(&mut legacy);
        legacy.insert("launcher".into(), "Mod+Space".into());
        legacy.insert("terminal".into(), "Mod+Enter".into());
        let (mods, vk) = parse_chord(legacy.get(&binding.action)?, modifier).ok()?;
        if mods & MOD_HOEK != 0 { return None; }
        Some(Binding {action: binding.action.clone(), modifiers: mods, vk})
    }

    pub fn bindings(&self) -> Result<Vec<Binding>, ConfigError> {
        let modifier = parse_modifiers(&self.hotkeys.modifier)
            .map_err(|e| ConfigError(format!("hotkeys.mod: {e}")))?;
        let mut map = default_bindings();
        // A pre-existing custom Mod profile continues to move all its ordinary
        // navigation bindings with Mod; stock uses independent Win arrows/digits.
        if modifier != 11 {
            legacy_navigation(&mut map);
            map.insert("launcher".into(), "Mod+Space".into());
        }
        // A pre-existing custom chord may already use Win+D. Do not steal it
        // or make a previously valid custom profile unloadable by changing a
        // previously implicit launcher binding.
        if modifier == 11 && !self.hotkeys.bindings.contains_key("launcher")
            && self.hotkeys.bindings.values().any(|chord| parse_chord(chord, modifier).ok() == Some((8, u32::from(b'D'))))
        {
            map.insert("launcher".into(), "Mod+Space".into());
        }
        // The logical profile changes built-ins, not explicit custom values.
        // A complete exact shipped/full stock table is treated as built-ins
        // only after explicit profile selection. Partial or modified tables
        // retain every explicit override, even if an override uses native Win.
        let logical = self.hotkeys.profile != KeyboardProfile::Stock;
        let exact_stock = self.hotkeys.is_exact_stock_table(modifier);
        if logical {
            logical_defaults(&mut map);
        }
        for (action, chord) in &self.hotkeys.bindings {
            ensure(
                map.contains_key(action),
                format!("hotkeys.bindings: unknown action '{action}'"),
            )?;
            if !logical || !exact_stock {
                map.insert(action.clone(), chord.clone());
            }
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for (action, chord) in map {
            if chord.trim().is_empty() {
                ensure(
                    action != "quit",
                    "hotkeys.bindings.quit: choose a quit chord; it cannot be disabled",
                )?;
                continue;
            }
            let (mods, vk) = parse_chord(&chord, modifier)
                .map_err(|e| ConfigError(format!("hotkeys.bindings.{action}: {e}")))?;
            ensure(
                logical || mods & MOD_HOEK == 0,
                format!("hotkeys.bindings.{action}: Hoek requires an opt-in keyboard profile"),
            )?;
            ensure(
                action != "quit" || !logical || mods & (MOD_HOEK | 8) == 0,
                "hotkeys.bindings.quit: logical profiles require a native emergency quit chord without Hoek or Win (e.g. Ctrl+Alt+Shift+Q)",
            )?;
            ensure(
                self.hotkeys.profile != KeyboardProfile::F24Mod || vk != 0x87,
                format!("hotkeys.bindings.{action}: F24 is the logical modifier source in f24_mod"),
            )?;
            ensure(
                seen.insert((mods, vk)),
                format!("hotkeys.bindings.{action}: duplicate chord '{chord}'"),
            )?;
            out.push(Binding {
                action,
                modifiers: mods,
                vk,
            });
        }
        Ok(out)
    }
}

fn matches_name(pattern: &str, lowercase_name: &str) -> bool {
    let p = pattern.to_lowercase();
    let core = p.trim_matches('*');
    match (p.starts_with('*'), p.ends_with('*')) {
        (true, true) => lowercase_name.contains(core),
        (true, false) => lowercase_name.ends_with(core),
        (false, true) => lowercase_name.starts_with(core),
        (false, false) => lowercase_name == core,
    }
}

fn legacy_navigation(m: &mut BTreeMap<String, String>) {
    for (direction,key) in [("left","H"),("right","L"),("up","K"),("down","J")] {
        m.insert(format!("focus-{direction}"), format!("Mod+{key}"));
    }
    for n in 1..=9 { m.insert(format!("workspace-{n}"), format!("Mod+{n}")); }
}

impl HotkeyConfig {
    fn is_exact_stock_table(&self, modifier: u32) -> bool {
        if modifier != 11 { return false; }
        let stock_table = default_bindings();
        let sample = sample_bindings(&stock_table);
        let mut early_full = stock_table.clone();
        early_full.remove("terminal");
        let mut early_sample = sample.clone();
        early_sample.remove("terminal");
        self.bindings == stock_table || self.bindings == sample
            || self.bindings == early_full || self.bindings == early_sample
    }

    // Migrate only complete exact prior stock tables (full or shipped sample).
    // New schema markers let a copied new sample intentionally retain old
    // values. No migration writes the user's file.
    fn migrate_legacy_navigation(&mut self, input: &str) {
        if self.modifier != "Win+Ctrl+Alt" { return; }
        let desktop = toml::from_str::<toml::Value>(input.trim_start_matches('\u{feff}')).ok();
        let has_marker = |key: &str| desktop.as_ref()
            .and_then(|v| v.get("desktop"))
            .and_then(|d| d.get(key))
            .is_some();

        // All pre-0.1.4 defaults used Mod+Space (including older nav tables).
        let mut previous = default_bindings();
        previous.insert("launcher".into(), "Mod+Space".into());
        let previous_sample = sample_bindings(&previous);
        let mut legacy = previous.clone();
        legacy_navigation(&mut legacy);
        let legacy_sample = sample_bindings(&legacy);
        let mut early_full = legacy.clone();
        early_full.remove("terminal");
        let mut early_sample = legacy_sample.clone();
        early_sample.remove("terminal");

        let old_navigation = !has_marker("replace_taskbar")
            && (self.bindings == legacy || self.bindings == legacy_sample
                || self.bindings == early_full || self.bindings == early_sample);
        let old_launcher = !has_marker("taskbar_mode")
            && (old_navigation || self.bindings == previous || self.bindings == previous_sample);
        if old_navigation {
            for (direction, arrow) in [("left","Left"),("right","Right"),("up","Up"),("down","Down")] {
                self.bindings.insert(format!("focus-{direction}"), format!("Win+{arrow}"));
            }
            for n in 1..=9 {
                let name = format!("workspace-{n}");
                if let Some(binding) = self.bindings.get_mut(&name) {
                    *binding = format!("Win+{n}");
                }
            }
        }
        if old_launcher {
            self.bindings.insert("launcher".into(), "Win+D".into());
        }
    }
}

fn sample_bindings(full: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut sample = full.clone();
    sample.retain(|name, _| {
        (!name.starts_with("workspace-") && !name.starts_with("send-to-workspace-"))
            || name == "workspace-1" || name == "send-to-workspace-1"
    });
    sample
}

fn logical_defaults(m: &mut BTreeMap<String, String>) {
    for (direction, key) in [("left","Left"),("right","Right"),("up","Up"),("down","Down")] {
        m.insert(format!("focus-{direction}"), format!("Hoek+{key}"));
        m.insert(format!("move-{direction}"), format!("Hoek+Shift+{key}"));
    }
    for (action, chord) in [
        ("stack-left", "Hoek+U"),
        ("stack-right", "Hoek+I"),
        ("unstack", "Hoek+O"),
        ("launcher", "Hoek+D"),
        ("terminal", "Hoek+Enter"),
        ("grow", "Hoek+Period"),
        ("shrink", "Hoek+Comma"),
        ("toggle-float", "Hoek+F"),
    ] {
        m.insert(action.into(), chord.into());
    }
    for n in 1..=9 {
        m.insert(format!("workspace-{n}"), format!("Hoek+{n}"));
        m.insert(format!("send-to-workspace-{n}"), format!("Hoek+F{n}"));
    }
    // A laptop may lack RWin and the hook consumes LWin. Emergency exit must
    // be ordinary native input with no physical/logical Windows modifier.
    m.insert("quit".into(), "Ctrl+Alt+Shift+Q".into());
}

fn default_bindings() -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for (direction, arrow) in [
        ("left","Left"),("right","Right"),("up","Up"),("down","Down"),
    ] {
        m.insert(format!("focus-{direction}"), format!("Win+{arrow}"));
        m.insert(format!("move-{direction}"), format!("Mod+{arrow}"));
    }
    for (action, key) in [
        ("stack-left", "Mod+U"),
        ("stack-right", "Mod+I"),
        ("unstack", "Mod+O"),
        ("launcher", "Win+D"),
        ("terminal", "Win+Enter"),
        ("grow", "Mod+Period"),
        ("shrink", "Mod+Comma"),
        ("toggle-float", "Mod+F"),
        ("quit", "Mod+Q"),
    ] {
        m.insert(action.into(), key.into());
    }
    for n in 1..=9 {
        m.insert(format!("workspace-{n}"), format!("Win+{n}"));
        m.insert(format!("send-to-workspace-{n}"), format!("Mod+F{n}"));
    }
    m
}

fn modifier_bit(s: &str) -> Option<u32> {
    match s.trim().to_ascii_lowercase().as_str() {
        "alt" => Some(1),
        "ctrl" | "control" => Some(2),
        "shift" => Some(4),
        "win" | "super" => Some(8),
        _ => None,
    }
}
fn parse_modifiers(s: &str) -> Result<u32, ConfigError> {
    let mut bits = 0;
    for part in s.split('+') {
        let b =
            modifier_bit(part).ok_or_else(|| ConfigError(format!("unknown modifier '{part}'")))?;
        ensure(bits & b == 0, format!("duplicate modifier '{part}'"))?;
        bits |= b;
    }
    Ok(bits)
}
fn parse_chord(s: &str, configured_mod: u32) -> Result<(u32, u32), ConfigError> {
    let mut bits = 0;
    let mut pieces = s.split('+').map(str::trim).peekable();
    while let Some(p) = pieces.next() {
        if pieces.peek().is_none() {
            let vk = vk(p).ok_or_else(|| ConfigError(format!("unknown key '{p}'")))?;
            ensure(bits != 0, "a global hotkey must include a modifier")?;
            ensure(bits & (MOD_HOEK | 8) != (MOD_HOEK | 8), "logical Hoek and native Win cannot be combined")?;
            return Ok((bits, vk));
        }
        let b = if p.eq_ignore_ascii_case("mod") {
            configured_mod
        } else if p.eq_ignore_ascii_case("hoek") {
            MOD_HOEK
        } else {
            modifier_bit(p).ok_or_else(|| ConfigError(format!("unknown modifier '{p}'")))?
        };
        ensure(bits & b == 0, format!("duplicate modifier '{p}'"))?;
        bits |= b;
    }
    Err(ConfigError("empty chord".into()))
}
fn vk(s: &str) -> Option<u32> {
    let s = s.to_ascii_uppercase();
    if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(u32::from(s.as_bytes()[0]));
    }
    if let Some(n) = s
        .strip_prefix('F')
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(0x70 + n - 1);
    }
    Some(match s.as_str() {
        "LEFT" => 0x25,
        "UP" => 0x26,
        "RIGHT" => 0x27,
        "DOWN" => 0x28,
        "ENTER" | "RETURN" => 0x0d,
        "SPACE" => 0x20,
        "TAB" => 9,
        "ESC" | "ESCAPE" => 0x1b,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" => 0x21,
        "PAGEDOWN" => 0x22,
        "COMMA" | "," => 0xbc,
        "PERIOD" | "." => 0xbe,
        "MINUS" | "-" => 0xbd,
        "EQUAL" | "=" => 0xbb,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;


// Future Phase A resolver, separate from runtime/native AppBar handling.
pub mod monitor_prefs;
pub use monitor_prefs::{MonitorPrefs, MonitorRule, PanelScope};

pub mod theme_presets;
pub use theme_presets::{ResolvedTheme, ThemePatch, ThemeSpec};

pub mod layout_presets;
pub use layout_presets::{EffectiveLayout, EffectiveMonitorLayout, LayoutPrefs,
    MonitorLayoutRule, NamedWidthPreset, ResolvedLayouts};

mod settings_editor;
pub use settings_editor::{
    DesktopSettings, SettingsEditor, ThemePresetChoice,
    HotkeyEdit, HotkeyEditor, HotkeyPreview, HotkeyRow,
    LayoutWidthEditor, LayoutWidthOption, LayoutWidthPreview, LayoutWidthSelection,
    PanelWidgetEditor, PanelWidgetPreview, PanelWidgetSelection,
};
