//! Future 0.2.x pure appearance resolver. This module is deliberately isolated
//! from the 0.1.x config loader/editor: integration should deserialize raw
//! optional leaf values (ThemePatch), not a default-filled AppearanceConfig,
//! then resolve exactly once. No filesystem, system settings or GUI access.
use super::{AppearanceConfig, Rgb};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;

pub const DEFAULT_THEME: &str = "graphite";
pub const BUILTIN_THEMES: [&str; 4] = ["graphite", "amber-night", "paper", "contrast"];
pub const MAX_CUSTOM_THEMES: usize = 16;
pub const MAX_THEME_NAME_BYTES: usize = 32;
pub const MAX_RADIUS_PX: u8 = 32;

/// Only explicitly present values. Do not populate from deserialization
/// defaults: a value identical to graphite may be an intentional override.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemePatch {
    pub radius_px: Option<u8>,
    pub background: Option<Rgb>,
    pub foreground: Option<Rgb>,
    pub accent: Option<Rgb>,
    pub muted: Option<Rgb>,
}

impl ThemePatch {
    pub fn is_empty(self) -> bool {
        self.radius_px.is_none()
            && self.background.is_none()
            && self.foreground.is_none()
            && self.accent.is_none()
            && self.muted.is_none()
    }

    fn validate(self, location: &str) -> Result<(), ThemeError> {
        if let Some(value) = self.radius_px {
            if value > MAX_RADIUS_PX {
                return Err(ThemeError::InvalidRadius {
                    location: location.to_owned(),
                    value,
                });
            }
        }
        Ok(())
    }

    fn apply(self, target: &mut AppearanceConfig) {
        if let Some(value) = self.radius_px {
            target.radius_px = value;
        }
        if let Some(value) = self.background {
            target.background = value;
        }
        if let Some(value) = self.foreground {
            target.foreground = value;
        }
        if let Some(value) = self.accent {
            target.accent = value;
        }
        if let Some(value) = self.muted {
            target.muted = value;
        }
    }

    fn is_complete_legacy_teal(self) -> bool {
        self.background == Some(Rgb::new(16, 20, 25))
            && self.foreground == Some(Rgb::new(231, 236, 240))
            && self.accent == Some(Rgb::new(114, 222, 209))
            && self.muted == Some(Rgb::new(149, 160, 173))
    }

    fn without_colors(self) -> Self {
        Self {
            radius_px: self.radius_px,
            ..Self::default()
        }
    }
}

/// Raw theme selection, supplied by a future TOML adapter.
///
/// Precedence: graphite → selected built-in or flat custom preset → explicitly
/// supplied legacy appearance fields. No inheritance between custom themes.
/// None means the old config did not explicitly select a preset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemeSpec {
    pub preset: Option<String>,
    pub presets: BTreeMap<String, ThemePatch>,
    pub explicit: ThemePatch,
}

/// Effective values and the actual overriding fields for a preview.
/// The source ThemeSpec is left unchanged, including old migrated colors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTheme {
    pub name: String,
    pub appearance: AppearanceConfig,
    pub explicit_overrides: ThemePatch,
    pub migrated_legacy_palette: bool,
}

impl ResolvedTheme {
    /// Diagnostic only. A deliberate custom low-contrast theme is not silently
    /// rejected, rewritten, or replaced. Real system high contrast is a
    /// renderer concern and should not persist a palette change to TOML.
    pub fn contrast_warnings(&self) -> Vec<ContrastWarning> {
        let a = &self.appearance;
        [
            (ContrastRole::ForegroundText, a.foreground, 4.5),
            (ContrastRole::MutedText, a.muted, 4.5),
            (ContrastRole::AccentIndicator, a.accent, 3.0),
        ]
        .into_iter()
        .filter_map(|(role, color, minimum)| {
            let ratio = contrast_ratio(color, a.background);
            (ratio < minimum).then_some(ContrastWarning { role, ratio, minimum })
        })
        .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContrastRole {
    ForegroundText,
    MutedText,
    AccentIndicator,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastWarning {
    pub role: ContrastRole,
    pub ratio: f64,
    pub minimum: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeError {
    TooManyCustomThemes { count: usize },
    InvalidName(String),
    ReservedName(String),
    UnknownPreset(String),
    InvalidRadius { location: String, value: u8 },
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyCustomThemes { count } => write!(
                f, "appearance.presets: {count} custom presets; maximum {MAX_CUSTOM_THEMES}"
            ),
            Self::InvalidName(name) => write!(
                f, "appearance preset {name:?}: expected 1..{MAX_THEME_NAME_BYTES} ASCII lowercase letters/digits, with _ or - allowed after the first character"
            ),
            Self::ReservedName(name) => write!(
                f, "appearance.presets.{name}: cannot redefine a built-in preset"
            ),
            Self::UnknownPreset(name) => write!(f, "appearance.preset: unknown preset {name:?}"),
            Self::InvalidRadius { location, value } => write!(
                f, "{location}.radius_px: {value}; expected 0..{MAX_RADIUS_PX}"
            ),
        }
    }
}

impl std::error::Error for ThemeError {}

impl ThemeSpec {
    /// Validate every custom preset, including inactive ones, and the explicit
    /// base leaf values. Resolve validates the selected preset and returns a
    /// preview; invalid input never modifies the caller's ThemeSpec.
    pub fn resolve(&self) -> Result<ResolvedTheme, ThemeError> {
        if self.presets.len() > MAX_CUSTOM_THEMES {
            return Err(ThemeError::TooManyCustomThemes { count: self.presets.len() });
        }
        self.explicit.validate("appearance")?;
        for (name, patch) in &self.presets {
            validate_name(name)?;
            if BUILTIN_THEMES.contains(&name.as_str()) {
                return Err(ThemeError::ReservedName(name.clone()));
            }
            patch.validate(&format!("appearance.presets.{name}"))?;
        }

        let name = self.preset.as_deref().unwrap_or(DEFAULT_THEME);
        validate_name(name)?;
        let mut appearance = if let Some(built_in) = builtin_theme(name) {
            built_in
        } else if let Some(custom) = self.presets.get(name) {
            let mut base = graphite();
            custom.apply(&mut base);
            base
        } else {
            return Err(ThemeError::UnknownPreset(name.to_owned()));
        };

        // Preserve the established exact legacy default migration, only when
        // the old configuration did not explicitly select any preset. An
        // explicit preset and/or a partial/custom teal tuple is user intent.
        let migrated_legacy_palette =
            self.preset.is_none() && self.explicit.is_complete_legacy_teal();
        let explicit_overrides = if migrated_legacy_palette {
            self.explicit.without_colors()
        } else {
            self.explicit
        };
        explicit_overrides.apply(&mut appearance);

        Ok(ResolvedTheme {
            name: name.to_owned(),
            appearance,
            explicit_overrides,
            migrated_legacy_palette,
        })
    }

    pub fn validate(&self) -> Result<(), ThemeError> {
        self.resolve().map(|_| ())
    }
}

fn validate_name(name: &str) -> Result<(), ThemeError> {
    let bytes = name.as_bytes();
    let first_ok = bytes.first().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let rest_ok = bytes.iter().skip(1).all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(*b, b'_' | b'-')
    });
    if !first_ok || !rest_ok || bytes.len() > MAX_THEME_NAME_BYTES {
        return Err(ThemeError::InvalidName(name.to_owned()));
    }
    Ok(())
}

fn palette(background: Rgb, foreground: Rgb, accent: Rgb, muted: Rgb) -> AppearanceConfig {
    AppearanceConfig { radius_px: 0, background, foreground, accent, muted }
}

fn graphite() -> AppearanceConfig {
    // Exact 0.1.x default. Do not derive it from a future mutable preset
    // default, because old configs depend on this specific visual baseline.
    palette(
        Rgb::new(27, 27, 29),
        Rgb::new(236, 232, 225),
        Rgb::new(198, 155, 100),
        Rgb::new(160, 154, 146),
    )
}

/// Built-in palettes are deliberately distinct yet geometric, and each
/// defaults to square corners. "contrast" is a built-in high-contrast color
/// choice, not a substitute for OS high contrast or accessibility settings.
pub fn builtin_theme(name: &str) -> Option<AppearanceConfig> {
    Some(match name {
        "graphite" => graphite(),
        "amber-night" => palette(
            Rgb::new(36, 32, 28),
            Rgb::new(241, 232, 220),
            Rgb::new(219, 173, 115),
            Rgb::new(180, 168, 154),
        ),
        "paper" => palette(
            Rgb::new(242, 238, 231),
            Rgb::new(39, 37, 34),
            Rgb::new(128, 82, 31),
            Rgb::new(98, 94, 88),
        ),
        "contrast" => palette(
            Rgb::new(16, 16, 16),
            Rgb::new(255, 255, 255),
            Rgb::new(255, 210, 139),
            Rgb::new(213, 213, 213),
        ),
        _ => return None,
    })
}

fn relative_luminance(rgb: Rgb) -> f64 {
    fn linear(v: u8) -> f64 {
        let s = f64::from(v) / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    }
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

/// Pure sRGB relative-luminance contrast. Useful for preview warnings; never
/// changes palette values or interacts with a system setting.
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec_for(name: &str) -> ThemeSpec {
        ThemeSpec { preset: Some(name.to_owned()), ..ThemeSpec::default() }
    }

    #[test]
    fn graphite_is_previous_default_and_no_implicit_overrides() {
        let default = ThemeSpec::default().resolve().unwrap();
        assert_eq!(default.name, DEFAULT_THEME);
        assert_eq!(default.appearance, AppearanceConfig::default());
        assert_eq!(default.appearance.radius_px, 0);
        assert!(default.explicit_overrides.is_empty());
        assert!(!default.migrated_legacy_palette);
        assert!(default.contrast_warnings().is_empty());
    }

    #[test]
    fn all_builtins_distinct_square_and_readable() {
        let mut palettes = Vec::new();
        for name in BUILTIN_THEMES {
            let r = spec_for(name).resolve().unwrap();
            assert_eq!(r.name, name);
            assert_eq!(r.appearance.radius_px, 0);
            assert!(r.contrast_warnings().is_empty(), "{name}: {:?}", r.contrast_warnings());
            assert!(!palettes.contains(&r.appearance), "duplicate built-in {name}");
            palettes.push(r.appearance);
        }
        assert_eq!(palettes.len(), 4);
        assert!((contrast_ratio(Rgb::new(0,0,0), Rgb::new(255,255,255)) - 21.0).abs() < 1e-9);
    }

    #[test]
    fn custom_flat_preset_inherits_graphite_and_explicit_leaves_win() {
        let mut spec = spec_for("desk-warm");
        let custom = ThemePatch {
            background: Some(Rgb::new(36,33,32)),
            radius_px: Some(3),
            ..ThemePatch::default()
        };
        spec.presets.insert("desk-warm".into(), custom);
        // An explicitly supplied value equal to graphite is not erased as
        // "default"; the selected preset's radius must be overridden.
        spec.explicit = ThemePatch {
            radius_px: Some(0),
            accent: Some(Rgb::new(22,33,44)),
            ..ThemePatch::default()
        };
        let before = spec.clone();
        let r = spec.resolve().unwrap();
        assert_eq!(r.appearance.background, custom.background.unwrap());
        assert_eq!(r.appearance.foreground, graphite().foreground);
        assert_eq!(r.appearance.muted, graphite().muted);
        assert_eq!(r.appearance.radius_px, 0);
        assert_eq!(r.appearance.accent, spec.explicit.accent.unwrap());
        assert_eq!(r.explicit_overrides, spec.explicit);
        assert_eq!(spec, before);
    }

    #[test]
    fn explicit_legacy_values_preserved_except_exact_unselected_old_palette() {
        let old = ThemePatch {
            background: Some(Rgb::new(16,20,25)),
            foreground: Some(Rgb::new(231,236,240)),
            accent: Some(Rgb::new(114,222,209)),
            muted: Some(Rgb::new(149,160,173)),
            radius_px: Some(7),
        };
        let mut spec = ThemeSpec { explicit: old, ..ThemeSpec::default() };
        let r = spec.resolve().unwrap();
        assert!(r.migrated_legacy_palette);
        let mut expected = graphite();
        expected.radius_px = 7;
        assert_eq!(r.appearance, expected);
        assert_eq!(r.explicit_overrides, ThemePatch { radius_px: Some(7), ..ThemePatch::default() });
        assert_eq!(spec.explicit, old); // in-memory preview only

        // Once the user explicitly selects a new base, former colors are
        // truly explicit overrides, even if they happen to match old teal.
        spec.preset = Some("amber-night".into());
        let r = spec.resolve().unwrap();
        assert!(!r.migrated_legacy_palette);
        assert_eq!(r.appearance.accent, old.accent.unwrap());
        assert_eq!(r.appearance.background, old.background.unwrap());
        assert_eq!(r.explicit_overrides, old);

        spec.preset = None;
        spec.explicit.background = None;
        let r = spec.resolve().unwrap();
        assert!(!r.migrated_legacy_palette);
        assert_eq!(r.appearance.background, graphite().background);
        assert_eq!(r.appearance.accent, old.accent.unwrap());

        spec.explicit = ThemePatch { accent: old.accent, ..ThemePatch::default() };
        assert_eq!(spec.resolve().unwrap().appearance.accent, old.accent.unwrap());
    }

    #[test]
    fn validation_includes_inactive_presets_and_bounded_names() {
        for name in ["", "-first", "_first", "UPPER", "two words", "a/b", "ё", "x\u{0}"] {
            let s = spec_for(name);
            assert!(matches!(s.resolve(), Err(ThemeError::InvalidName(_))), "{name:?}");
        }
        let long = "x".repeat(MAX_THEME_NAME_BYTES + 1);
        assert!(matches!(spec_for(&long).resolve(), Err(ThemeError::InvalidName(_))));
        assert!(matches!(spec_for("missing").resolve(), Err(ThemeError::UnknownPreset(_))));
        let mut spec = ThemeSpec::default();
        for name in BUILTIN_THEMES {
            spec.presets.insert(name.to_owned(), ThemePatch::default());
            assert!(matches!(spec.resolve(), Err(ThemeError::ReservedName(_))));
            spec.presets.clear();
        }
        spec.presets.insert("bad name".into(), ThemePatch::default());
        assert!(matches!(spec.resolve(), Err(ThemeError::InvalidName(_))));
        spec.presets.clear();
        spec.presets.insert("inactive".into(), ThemePatch { radius_px: Some(33), ..ThemePatch::default() });
        assert!(matches!(spec.resolve(), Err(ThemeError::InvalidRadius { location, value: 33 }) if location == "appearance.presets.inactive"));
        spec.presets.clear();
        spec.explicit.radius_px = Some(33);
        assert!(matches!(spec.resolve(), Err(ThemeError::InvalidRadius { location, value: 33 }) if location == "appearance"));
    }

    #[test]
    fn maximum_preset_count_and_radius_boundaries() {
        let mut spec = spec_for("custom-0");
        for i in 0..MAX_CUSTOM_THEMES {
            spec.presets.insert(format!("custom-{i}"), ThemePatch { radius_px: Some(32), ..ThemePatch::default() });
        }
        assert_eq!(spec.resolve().unwrap().appearance.radius_px, 32);
        spec.presets.insert("one-too-many".into(), ThemePatch::default());
        assert_eq!(spec.resolve(), Err(ThemeError::TooManyCustomThemes { count: MAX_CUSTOM_THEMES+1 }));
        spec.presets.remove("one-too-many");
        let name = "a".repeat(MAX_THEME_NAME_BYTES);
        spec.presets.remove("custom-0");
        spec.presets.insert(name.clone(), ThemePatch::default());
        spec.preset = Some(name);
        assert_eq!(spec.resolve().unwrap().appearance, graphite());
    }

    #[test]
    fn optional_patch_deserialization_is_strict_without_filling_defaults() {
        let p: ThemePatch = toml::from_str("accent='#123456'\nradius_px=0").unwrap();
        assert_eq!(p.accent, Some(Rgb::new(0x12,0x34,0x56)));
        assert_eq!(p.radius_px, Some(0));
        assert_eq!(p.background, None);
        for malformed in ["accent='blue'", "background='#12345'", "foreground='#xy0000'",
            "unknown=true", "radius_px=-1", "radius_px=256", "radius_px='3'"]
        {
            assert!(toml::from_str::<ThemePatch>(malformed).is_err(), "{malformed}");
        }
        let p: ThemePatch = toml::from_str("radius_px=33").unwrap();
        let s = ThemeSpec { explicit: p, ..ThemeSpec::default() };
        assert!(s.validate().is_err());
    }

    #[test]
    fn contrast_warnings_are_advisory_and_do_not_mutate_theme() {
        let c = Rgb::new(50,50,50);
        let s = ThemeSpec {
            explicit: ThemePatch {
                background: Some(c), foreground: Some(c), accent: Some(c), muted: Some(c),
                radius_px: None,
            },
            ..ThemeSpec::default()
        };
        let before = s.clone();
        let r = s.resolve().unwrap();
        assert_eq!(r.appearance.foreground, c);
        assert_eq!(r.appearance.accent, c);
        let warnings = r.contrast_warnings();
        assert_eq!(warnings.len(),3);
        assert!(warnings.iter().all(|w| w.ratio == 1.0));
        assert_eq!(s,before);
    }
}
