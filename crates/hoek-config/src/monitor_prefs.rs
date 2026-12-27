//! Future 0.2.x pure panel preference resolver. A native discovery adapter
//! supplies runtime-only IDs and verified opaque CCD monitor target-device
//! paths. This module does not enumerate monitors, persist runtime IDs or
//! coordinates, register AppBars, scale geometry, or hide the Windows taskbar.
//! Runtime topology/geometry/readiness and recovery remain the panel owner's
//! responsibility; a complete configuration coverage result is not permission
//! to hide anything.
use super::{Edge, PanelConfig};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub const MAX_MONITOR_RULES: usize = 32;
pub const MAX_DEVICE_PATH_BYTES: usize = 4096;
const MAX_OBSERVED_MONITORS: usize = 64;
const MIN_PANEL_HEIGHT: u16 = 20;
const MAX_PANEL_HEIGHT: u16 = 96;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelScope {
    #[default]
    Primary,
    All,
}

/// Additional optional panel preference fields. Future integration should
/// deserialize these alongside the existing PanelConfig, not replace its
/// enabled/edge/height fields. No file migration is performed here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonitorPrefs {
    pub scope: PanelScope,
    pub monitors: Vec<MonitorRule>,
}

/// The user chooses an observed selector from a diagnostic list/GUI. A
/// disconnected selector is retained, not silently redirected to another
/// display. Missing fields inherit individually.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorRule {
    /// "primary" or "device:<opaque verified CCD monitor device path>".
    pub selector: String,
    pub enabled: Option<bool>,
    pub edge: Option<Edge>,
    /// Logical pixels at 96 DPI, not a physical rectangle or monitor coordinate.
    pub height_px: Option<u16>,
}

/// Native adapter observation. These fields are runtime-only; deliberately
/// no Deserialize/Serialize implementation. A stable_path is Some only when
/// the adapter verified a target-device path correlated to the active source.
/// Duplicates across observations still invalidate device-specific matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorObservation {
    pub runtime_id: u64,
    pub stable_path: Option<String>,
    pub primary: bool,
    pub dpi: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPanel {
    pub runtime_id: u64,
    /// Normalized opaque ID; missing/malformed paths become None. Duplicate
    /// normalized paths are kept visible to the runtime coverage checker.
    pub stable_path: Option<String>,
    pub primary: bool,
    /// Runtime DPI metadata only, passed through without coordinate scaling.
    pub dpi: u32,
    pub enabled: bool,
    pub edge: Edge,
    pub height_dip: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleStatus {
    Matched { runtime_id: u64 },
    Disconnected,
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverageIssue {
    UnverifiedDevice { runtime_id: u64 },
    AmbiguousDevice { runtime_id: u64 },
    PanelDisabled { runtime_id: u64 },
    NonBottomPanel { runtime_id: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPanels {
    /// Stable deterministic ordering by runtime_id, independent of discovery
    /// enumeration ordering. Never use this order as a persistent selector.
    pub panels: Vec<ResolvedPanel>,
    /// One status per input preference rule, in the original rule order.
    pub rule_status: Vec<RuleStatus>,
    /// Configuration/identity reasons that prevent full coverage. Actual
    /// AppBar registration, geometry, DPI, topology generation and recovery
    /// proof are separate prerequisites in the native panel/session.
    pub coverage_issues: Vec<CoverageIssue>,
}

impl ResolvedPanels {
    /// Necessary but NOT sufficient for a future full-hide mode. This is
    /// merely a pure predicate on the supplied observation and preferences.
    pub fn full_hide_config_covered(&self) -> bool {
        !self.panels.is_empty() && self.coverage_issues.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitorPrefsError {
    TooManyRules { count: usize },
    InvalidSelector { index: usize, reason: &'static str },
    DuplicateSelector { index: usize },
    InvalidHeight { index: Option<usize>, value: u16 },
    EmptyTopology,
    TooManyObservedMonitors { count: usize },
    InvalidRuntimeId,
    DuplicateRuntimeId { id: u64 },
    InvalidDpi { id: u64 },
    PrimaryCount { count: usize },
}

impl fmt::Display for MonitorPrefsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyRules { count } => write!(
                f, "panel.monitors: {count} rules; maximum {MAX_MONITOR_RULES}"
            ),
            Self::InvalidSelector { index, reason } => write!(
                f, "panel.monitors[{index}].selector: {reason}"
            ),
            Self::DuplicateSelector { index } => write!(
                f, "panel.monitors[{index}].selector: duplicate canonical selector"
            ),
            Self::InvalidHeight { index: Some(index), value } => write!(
                f, "panel.monitors[{index}].height_px: {value}; expected {MIN_PANEL_HEIGHT}..{MAX_PANEL_HEIGHT}"
            ),
            Self::InvalidHeight { index: None, value } => write!(
                f, "panel.height_px: {value}; expected {MIN_PANEL_HEIGHT}..{MAX_PANEL_HEIGHT}"
            ),
            Self::EmptyTopology => f.write_str("monitor topology has no active logical displays"),
            Self::TooManyObservedMonitors { count } => write!(
                f, "monitor topology has {count} displays; maximum {MAX_OBSERVED_MONITORS}"
            ),
            Self::InvalidRuntimeId => f.write_str("monitor topology contains a zero runtime ID"),
            Self::DuplicateRuntimeId { id } => write!(f, "duplicate runtime monitor ID {id}"),
            Self::InvalidDpi { id } => write!(f, "monitor {id} has invalid zero DPI"),
            Self::PrimaryCount { count } => write!(
                f, "monitor topology has {count} primary displays; expected exactly one"
            ),
        }
    }
}

impl std::error::Error for MonitorPrefsError {}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Selector {
    Primary,
    Device(String),
}

fn ordinal_like(s: &str) -> bool {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Keep normalization identical to the native panel model's opaque CCD path
/// normalization (lowercase, no trimming or fuzzy comparison), rejecting
/// known volatile IDs/ordinals and wildcards. The adapter, not this function,
/// establishes that an observed identifier is a genuine CCD target path.
/// Synthetic opaque fixture IDs are permitted for pure model tests.
fn normalize_device_path(path: &str) -> Result<String, &'static str> {
    if path.is_empty() || path.len() > MAX_DEVICE_PATH_BYTES || path.trim() != path
        || path.chars().any(|c| c.is_control())
    {
        return Err("expected a nonempty verified opaque device path");
    }
    let normalized = path.to_lowercase();
    if normalized.len() > MAX_DEVICE_PATH_BYTES {
        return Err("canonical device path is too long");
    }
    let display_ordinal = normalized.strip_prefix("display").is_some_and(ordinal_like);
    let pointer_like = normalized.strip_prefix("0x")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit()));
    if normalized == "primary" || ordinal_like(&normalized) || display_ordinal
        || normalized.starts_with(r"\\.\display")
        || normalized.starts_with("hmonitor") || pointer_like
    {
        return Err("volatile display number, handle or ordinal is not a stable device selector");
    }
    // A real Windows device interface path may begin with the literal \\?\
    // prefix. A question mark elsewhere and any asterisk are wildcards.
    let payload = normalized.strip_prefix(r"\\?\").unwrap_or(&normalized);
    if payload.is_empty() || payload.contains(['*', '?']) {
        return Err("wildcards are not allowed in stable device selectors");
    }
    Ok(normalized)
}

fn parse_selector(raw: &str) -> Result<Selector, &'static str> {
    if raw == "primary" {
        return Ok(Selector::Primary);
    }
    let path = raw.strip_prefix("device:")
        .ok_or("expected primary or device:<verified CCD device path>")?;
    normalize_device_path(path).map(Selector::Device)
}

fn validate_height(value: u16, index: Option<usize>) -> Result<(), MonitorPrefsError> {
    if !(MIN_PANEL_HEIGHT..=MAX_PANEL_HEIGHT).contains(&value) {
        return Err(MonitorPrefsError::InvalidHeight { index, value });
    }
    Ok(())
}

impl MonitorPrefs {
    fn validated_selectors(&self, base: &PanelConfig) -> Result<Vec<Selector>, MonitorPrefsError> {
        validate_height(base.height_px, None)?;
        if self.monitors.len() > MAX_MONITOR_RULES {
            return Err(MonitorPrefsError::TooManyRules { count: self.monitors.len() });
        }
        let mut selectors = Vec::with_capacity(self.monitors.len());
        let mut seen = BTreeSet::new();
        for (index, rule) in self.monitors.iter().enumerate() {
            let selector = parse_selector(&rule.selector)
                .map_err(|reason| MonitorPrefsError::InvalidSelector { index, reason })?;
            if !seen.insert(selector.clone()) {
                return Err(MonitorPrefsError::DuplicateSelector { index });
            }
            if let Some(value) = rule.height_px {
                validate_height(value, Some(index))?;
            }
            selectors.push(selector);
        }
        Ok(selectors)
    }

    /// Validate stored preferences even for disconnected monitors.
    pub fn validate(&self, base: &PanelConfig) -> Result<(), MonitorPrefsError> {
        self.validated_selectors(base).map(|_| ())
    }

    /// Resolve existing preferences against one observed native topology.
    ///
    /// For every field: exact uniquely matched device rule > primary rule >
    /// global value/scope. Global enabled=false is always a master switch.
    /// Missing/disconnected device rules are inert. Ambiguous devices use only
    /// global/primary values and block full-hide configuration coverage.
    pub fn resolve(
        &self,
        base: &PanelConfig,
        observations: &[MonitorObservation],
    ) -> Result<ResolvedPanels, MonitorPrefsError> {
        let selectors = self.validated_selectors(base)?;
        if observations.is_empty() {
            return Err(MonitorPrefsError::EmptyTopology);
        }
        if observations.len() > MAX_OBSERVED_MONITORS {
            return Err(MonitorPrefsError::TooManyObservedMonitors { count: observations.len() });
        }

        let mut ordered: Vec<&MonitorObservation> = observations.iter().collect();
        ordered.sort_by_key(|m| m.runtime_id);
        let mut seen = BTreeSet::new();
        let mut primary_id = None;
        let mut primary_count = 0;
        // A malformed observed path is an unverified identity, not a reason to
        // discard all keep-native panel placement. Geometry is absent here.
        let mut paths: BTreeMap<u64, Option<String>> = BTreeMap::new();
        let mut by_path: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for m in &ordered {
            if m.runtime_id == 0 {
                return Err(MonitorPrefsError::InvalidRuntimeId);
            }
            if !seen.insert(m.runtime_id) {
                return Err(MonitorPrefsError::DuplicateRuntimeId { id: m.runtime_id });
            }
            if m.dpi == 0 {
                return Err(MonitorPrefsError::InvalidDpi { id: m.runtime_id });
            }
            if m.primary {
                primary_count += 1;
                primary_id = Some(m.runtime_id);
            }
            let normalized = m.stable_path.as_deref().and_then(|path| normalize_device_path(path).ok());
            if let Some(path) = &normalized {
                by_path.entry(path.clone()).or_default().push(m.runtime_id);
            }
            paths.insert(m.runtime_id, normalized);
        }
        if primary_count != 1 {
            return Err(MonitorPrefsError::PrimaryCount { count: primary_count });
        }
        let primary_id = primary_id.ok_or(MonitorPrefsError::PrimaryCount { count: 0 })?;

        let mut statuses = Vec::with_capacity(selectors.len());
        let mut primary_rule = None;
        let mut device_rules: BTreeMap<u64, usize> = BTreeMap::new();
        for (index, selector) in selectors.iter().enumerate() {
            let status = match selector {
                Selector::Primary => {
                    primary_rule = Some(index);
                    RuleStatus::Matched { runtime_id: primary_id }
                }
                Selector::Device(path) => match by_path.get(path).map(Vec::as_slice) {
                    None => RuleStatus::Disconnected,
                    Some([id]) => {
                        device_rules.insert(*id, index);
                        RuleStatus::Matched { runtime_id: *id }
                    }
                    Some(_) => RuleStatus::Ambiguous,
                },
            };
            statuses.push(status);
        }

        let mut panels = Vec::with_capacity(ordered.len());
        let mut coverage_issues = Vec::new();
        for m in ordered {
            let stable_path = paths.remove(&m.runtime_id).flatten();
            let mut panel = ResolvedPanel {
                runtime_id: m.runtime_id,
                stable_path,
                primary: m.primary,
                dpi: m.dpi,
                enabled: self.scope == PanelScope::All || m.primary,
                edge: base.edge,
                height_dip: base.height_px,
            };
            // Apply lower-precedence primary first, then exact device leaves.
            if m.primary {
                if let Some(index) = primary_rule {
                    apply_rule(&self.monitors[index], &mut panel);
                }
            }
            if let Some(&index) = device_rules.get(&m.runtime_id) {
                apply_rule(&self.monitors[index], &mut panel);
            }
            panel.enabled &= base.enabled;
            match &panel.stable_path {
                None => coverage_issues.push(CoverageIssue::UnverifiedDevice { runtime_id: m.runtime_id }),
                Some(path) if by_path.get(path).map_or(true, |ids| ids.len() != 1) =>
                    coverage_issues.push(CoverageIssue::AmbiguousDevice { runtime_id: m.runtime_id }),
                Some(_) => {}
            }
            if !panel.enabled {
                coverage_issues.push(CoverageIssue::PanelDisabled { runtime_id: m.runtime_id });
            }
            if panel.edge != Edge::Bottom {
                coverage_issues.push(CoverageIssue::NonBottomPanel { runtime_id: m.runtime_id });
            }
            panels.push(panel);
        }
        Ok(ResolvedPanels { panels, rule_status: statuses, coverage_issues })
    }
}

fn apply_rule(rule: &MonitorRule, target: &mut ResolvedPanel) {
    if let Some(value) = rule.enabled {
        target.enabled = value;
    }
    if let Some(value) = rule.edge {
        target.edge = value;
    }
    if let Some(value) = rule.height_px {
        target.height_dip = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(enabled: bool) -> PanelConfig {
        PanelConfig { enabled, ..PanelConfig::default() }
    }

    fn monitor(id: u64, path: Option<&str>, primary: bool, dpi: u32) -> MonitorObservation {
        MonitorObservation { runtime_id: id, stable_path: path.map(str::to_owned), primary, dpi }
    }

    fn rule(selector: &str) -> MonitorRule {
        MonitorRule { selector: selector.to_owned(), enabled:None, edge:None, height_px:None }
    }

    fn all(rules: Vec<MonitorRule>) -> MonitorPrefs {
        MonitorPrefs { scope: PanelScope::All, monitors: rules }
    }

    fn by_id(resolved: &ResolvedPanels, id: u64) -> &ResolvedPanel {
        resolved.panels.iter().find(|p| p.runtime_id == id).unwrap()
    }

    #[test]
    fn old_global_panel_settings_preserved_and_master_off_wins() {
        let observations = [
            monitor(1, Some("ccd-primary"), true, 96),
            monitor(2, Some("ccd-secondary"), false, 144),
        ];
        let prefs = MonitorPrefs::default();
        let off = prefs.resolve(&base(false), &observations).unwrap();
        assert!(off.panels.iter().all(|p| !p.enabled));
        assert!(!off.full_hide_config_covered());
        let on = prefs.resolve(&base(true), &observations).unwrap();
        assert!(by_id(&on, 1).enabled);
        assert!(!by_id(&on, 2).enabled);
        assert_eq!(by_id(&on, 1).edge, Edge::Bottom);
        assert_eq!(by_id(&on, 1).height_dip, 38);
        assert_eq!(by_id(&on, 2).height_dip, 38);
        assert_eq!(by_id(&on, 2).dpi, 144);
        assert!(!on.full_hide_config_covered());
    }

    #[test]
    fn partial_device_overrides_win_per_field_and_master_controls_every_panel() {
        let observations = [
            monitor(12, Some("ccd-B"), false, 120),
            monitor(4, Some("CCD-a"), true, 192),
        ];
        let prefs = all(vec![
            MonitorRule { selector:"primary".into(), height_px:Some(44), edge:Some(Edge::Top), enabled:Some(false) },
            MonitorRule { selector:"device:ccd-A".into(), height_px:None, edge:Some(Edge::Bottom), enabled:Some(true) },
            MonitorRule { selector:"device:ccd-b".into(), enabled:Some(false), ..rule("device:ccd-b") },
        ]);
        let r = prefs.resolve(&base(true), &observations).unwrap();
        assert_eq!(r.panels.iter().map(|p| p.runtime_id).collect::<Vec<_>>(), vec![4,12]);
        assert_eq!((by_id(&r,4).edge,by_id(&r,4).height_dip),(Edge::Bottom,44));
        assert_eq!(by_id(&r,4).dpi,192); // DIP request not scaled to 88 physical pixels
        assert!(by_id(&r,4).enabled);
        assert!(!by_id(&r,12).enabled);
        assert_eq!(r.rule_status, vec![
            RuleStatus::Matched { runtime_id:4 },
            RuleStatus::Matched { runtime_id:4 },
            RuleStatus::Matched { runtime_id:12 },
        ]);
        assert_eq!(r.coverage_issues, vec![CoverageIssue::PanelDisabled { runtime_id:12 }]);

        let mut reversed = observations.clone();
        reversed.reverse();
        assert_eq!(prefs.resolve(&base(true), &reversed).unwrap(), r);

        let off = prefs.resolve(&base(false), &observations).unwrap();
        assert!(off.panels.iter().all(|p| !p.enabled));

        let prefs = MonitorPrefs { scope:PanelScope::Primary, monitors:vec![
            MonitorRule { selector:"device:ccd-b".into(), enabled:Some(true), ..rule("device:ccd-b") }
        ] };
        assert!(prefs.resolve(&base(true), &observations).unwrap().full_hide_config_covered());
        assert!(!prefs.resolve(&base(false), &observations).unwrap().full_hide_config_covered());
    }

    #[test]
    fn disconnected_rules_do_not_retarget_and_primary_changes_dynamically() {
        let prefs = all(vec![
            MonitorRule { height_px:Some(45), ..rule("primary") },
            MonitorRule { height_px:Some(30), ..rule(r"device:\\?\DISPLAY#ABC#XYZ#{GUID}") },
        ]);
        let before = [
            monitor(1, Some("opaque-one"), true, 96),
            monitor(2, Some("opaque-two"), false, 120),
        ];
        let r = prefs.resolve(&base(true), &before).unwrap();
        assert_eq!(r.rule_status, vec![RuleStatus::Matched { runtime_id:1 }, RuleStatus::Disconnected]);
        assert_eq!(by_id(&r,2).height_dip,38);
        let reconnected = [
            monitor(1, Some("opaque-one"), false, 96),
            monitor(987, Some(r"\\?\display#abc#xyz#{guid}"), true, 144),
        ];
        let r = prefs.resolve(&base(true), &reconnected).unwrap();
        assert_eq!(r.rule_status, vec![RuleStatus::Matched { runtime_id:987 }, RuleStatus::Matched { runtime_id:987 }]);
        assert_eq!(by_id(&r,1).height_dip,38);
        assert_eq!(by_id(&r,987).height_dip,30); // device overrides dynamic primary
        assert_eq!(by_id(&r,987).dpi,144);
        assert!(r.full_hide_config_covered());
    }

    #[test]
    fn duplicate_paths_are_ambiguous_and_never_choose_one_output() {
        let prefs = all(vec![
            MonitorRule { edge:Some(Edge::Top), ..rule("device:clone-id") },
            MonitorRule { height_px:Some(41), ..rule("primary") },
        ]);
        let topology = [
            monitor(1, Some("CLONE-ID"), true, 96),
            monitor(2, Some("clone-id"), false, 144),
        ];
        let r = prefs.resolve(&base(true), &topology).unwrap();
        assert_eq!(r.rule_status, vec![RuleStatus::Ambiguous, RuleStatus::Matched { runtime_id:1 }]);
        assert!(r.panels.iter().all(|p| p.enabled && p.edge==Edge::Bottom));
        assert_eq!(by_id(&r,1).height_dip,41);
        assert_eq!(by_id(&r,2).height_dip,38);
        assert_eq!(r.coverage_issues, vec![
            CoverageIssue::AmbiguousDevice { runtime_id:1 },
            CoverageIssue::AmbiguousDevice { runtime_id:2 },
        ]);
        assert!(!r.full_hide_config_covered());
    }

    #[test]
    fn unverified_or_volatile_observations_fall_back_without_full_hide() {
        let prefs=all(vec![MonitorRule { enabled:Some(false), ..rule("device:known-id") }]);
        for bad in [None, Some(""), Some("DISPLAY1"), Some("0x1234"), Some(r"\\.\DISPLAY2"), Some("bad*")] {
            let topology=[monitor(1,bad,true,120),monitor(2,Some("independent-id"),false,144)];
            let r=prefs.resolve(&base(true),&topology).unwrap();
            assert_eq!(r.rule_status,vec![RuleStatus::Disconnected]);
            assert!(by_id(&r,1).stable_path.is_none());
            assert!(by_id(&r,1).enabled);
            assert_eq!(r.coverage_issues, vec![CoverageIssue::UnverifiedDevice { runtime_id:1 }]);
            assert!(!r.full_hide_config_covered());
        }
    }

    #[test]
    fn malformed_runtime_topology_is_an_error_not_an_arbitrary_choice() {
        let prefs=MonitorPrefs::default();
        assert_eq!(prefs.resolve(&base(true),&[]),Err(MonitorPrefsError::EmptyTopology));
        assert_eq!(prefs.resolve(&base(true),&[monitor(0,None,true,96)]),Err(MonitorPrefsError::InvalidRuntimeId));
        assert_eq!(prefs.resolve(&base(true),&[monitor(9,None,true,96),monitor(9,None,false,96)]),
            Err(MonitorPrefsError::DuplicateRuntimeId { id:9 }));
        assert_eq!(prefs.resolve(&base(true),&[monitor(1,None,true,0)]),
            Err(MonitorPrefsError::InvalidDpi { id:1 }));
        assert_eq!(prefs.resolve(&base(true),&[monitor(1,None,false,96)]),
            Err(MonitorPrefsError::PrimaryCount { count:0 }));
        assert_eq!(prefs.resolve(&base(true),&[monitor(1,None,true,96),monitor(2,None,true,96)]),
            Err(MonitorPrefsError::PrimaryCount { count:2 }));
    }

    #[test]
    fn selector_and_height_validation_is_strict_even_for_disconnected_rules() {
        for bad in ["", "Primary", "DISPLAY1", "device:", "device: DISPLAY1",
            "device:DISPLAY1", "device:42", "device:-3", "device:0xdead",
            r"device:\\.\DISPLAY2", "device:HMONITOR=1", "device:abc*", "device:x?y", "device:a\nb"]
        {
            assert!(matches!(all(vec![rule(bad)]).validate(&base(true)),
                Err(MonitorPrefsError::InvalidSelector { index:0, .. })), "{bad:?}");
        }
        let duplicate=all(vec![rule("device:CCD-X"),rule("device:ccd-x")]);
        assert_eq!(duplicate.validate(&base(true)),Err(MonitorPrefsError::DuplicateSelector { index:1 }));
        assert_eq!(all(vec![rule("primary"),rule("primary")]).validate(&base(true)),
            Err(MonitorPrefsError::DuplicateSelector { index:1 }));
        let oversized = format!("device:{}", "x".repeat(MAX_DEVICE_PATH_BYTES+1));
        assert!(all(vec![rule(&oversized)]).validate(&base(true)).is_err());

        for height in [19,97] {
            let prefs=all(vec![MonitorRule { height_px:Some(height), ..rule("device:disconnected") }]);
            assert_eq!(prefs.validate(&base(true)),Err(MonitorPrefsError::InvalidHeight { index:Some(0), value:height }));
            let invalid=PanelConfig { height_px:height,..base(true) };
            assert_eq!(MonitorPrefs::default().validate(&invalid),Err(MonitorPrefsError::InvalidHeight { index:None,value:height }));
        }
        for height in [20,96] {
            all(vec![MonitorRule { height_px:Some(height), ..rule("primary") }]).validate(&base(true)).unwrap();
        }
    }

    #[test]
    fn bounded_rule_count_and_strict_optional_toml_fields() {
        let rules=(0..MAX_MONITOR_RULES).map(|n|rule(&format!("device:fixture-{n}"))).collect::<Vec<_>>();
        let mut prefs=all(rules);
        prefs.validate(&base(true)).unwrap();
        prefs.monitors.push(rule("device:overflow"));
        assert_eq!(prefs.validate(&base(true)),Err(MonitorPrefsError::TooManyRules { count:MAX_MONITOR_RULES+1 }));
        let parsed:MonitorPrefs=toml::from_str("scope='all'\n[[monitors]]\nselector='primary'\nheight_px=41").unwrap();
        assert_eq!(parsed.scope,PanelScope::All);
        assert_eq!(parsed.monitors[0].enabled,None);
        assert_eq!(parsed.monitors[0].edge,None);
        assert_eq!(parsed.monitors[0].height_px,Some(41));
        for malformed in ["scope='secondary'","unknown=true","[[monitors]]\nheight_px=38",
            "[[monitors]]\nselector='primary'\nunknown=true",
            "[[monitors]]\nselector='primary'\nedge='left'"]
        {
            assert!(toml::from_str::<MonitorPrefs>(malformed).is_err(), "{malformed}");
        }
    }

    #[test]
    fn full_hide_config_coverage_requires_every_output_enabled_bottom_and_verified() {
        let topology=[monitor(1,Some("stable-one"),true,96),monitor(2,Some("stable-two"),false,192)];
        let r=all(vec![]).resolve(&base(true),&topology).unwrap();
        assert!(r.full_hide_config_covered());
        // This is not a runtime-ready signal: no AppBar, coordinates, shell
        // state, overlapping clone geometry or recovery guard were inspected.
        let prefs=all(vec![MonitorRule { edge:Some(Edge::Top), ..rule("device:stable-two") }]);
        let r=prefs.resolve(&base(true),&topology).unwrap();
        assert_eq!(r.coverage_issues,vec![CoverageIssue::NonBottomPanel { runtime_id:2 }]);
        assert!(!r.full_hide_config_covered());
    }
}
