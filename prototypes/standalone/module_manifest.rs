//! Pure declarative Hoek module manifest model (future 2.x/3.x).
//!
//! No wire/file parser, filesystem, decoder, native API, network, script,
//! executable loading, rendering, app launch or code execution. A future
//! decoder must enforce byte/depth/allocation caps *before* producing typed
//! values. The host supplies origin, grants and approved local catalog IDs;
//! none is taken from the manifest. Validation is not a sandbox or consent.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

pub const SCHEMA: u16 = 1;
pub const SDK_MAJOR: u16 = 1;
pub const SDK_MINOR: u16 = 0;
pub const MAX_ID_BYTES: usize = 64;
pub const MAX_LABEL_BYTES: usize = 128;
pub const MAX_LABEL_CHARS: usize = 64;
pub const MAX_MODULES: usize = 32;
pub const MAX_DEPENDENCIES: usize = 8;
pub const MAX_ICONS: usize = 32;
pub const MAX_ICON_DIMENSION: u16 = 256;
pub const MAX_ICON_BYTES: u32 = 256 * 1024;
pub const MAX_TOTAL_ENCODED: u64 = 1024 * 1024;
pub const MAX_TOTAL_DECODED: u64 = 2 * 1024 * 1024;
pub const MAX_GROUPS: usize = 8;
pub const MAX_CATALOG_ENTRIES: usize = 64;
pub const MAX_APPROVED_CATALOG: usize = 4096;
pub const MAX_WIDGET_WIDTH_DP: u16 = 2048;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManifestError {
    InvalidId, InvalidLabel, UnsupportedSchema, UnsupportedSdk, InvalidVersionRange,
    ReservedNamespace, ForeignId, DuplicateId, DuplicateCapability,
    TooManyModules, TooManyDependencies, TooManyIcons, TooManyGroups,
    TooManyCatalogEntries, TooManyApprovedCatalogEntries,
    InvalidIcon, AssetBudget, UnknownIcon, InvalidLayout, InvalidWidget,
    InvalidTheme, DuplicateToken, UnknownDependency, WrongDependencyKind,
    DependencyCycle, ColorCycle, CapabilityMismatch, CapabilityDenied,
    UnknownCatalogEntry, EmptyPack, EmptyGroup,
}

fn valid_id(s: &str) -> bool {
    if s.is_empty() || s.len() > MAX_ID_BYTES { return false; }
    let parts: Vec<_> = s.split('.').collect();
    (2..=8).contains(&parts.len()) && parts.iter().all(|p| {
        !p.is_empty() && p.as_bytes()[0].is_ascii_lowercase() &&
        p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    })
}

macro_rules! namespaced_id {
    ($name:ident) => {
        #[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
        pub struct $name(String);
        impl $name {
            pub fn new(s: &str) -> Result<Self, ManifestError> {
                if valid_id(s) { Ok(Self(s.to_owned())) } else { Err(ManifestError::InvalidId) }
            }
            pub fn as_str(&self) -> &str { &self.0 }
        }
    };
}

namespaced_id!(PackId);
namespaced_id!(ModuleId);
namespaced_id!(IconId);
namespaced_id!(CatalogId);
namespaced_id!(GroupId);

fn is_child(namespace: &str, id: &str) -> bool {
    id.strip_prefix(namespace).is_some_and(|suffix| suffix.starts_with('.') && suffix.len() > 1)
}
fn reserved(id: &str) -> bool { id == "hoek" || id.starts_with("hoek.") }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Label(String);
impl Label {
    /// Display only. Never interpreted as a path, URL, markup or command.
    /// Support non-English text; reject control and bidi formatting chars.
    pub fn new(s: &str) -> Result<Self, ManifestError> {
        if s.is_empty() || s.len() > MAX_LABEL_BYTES || s.chars().count() > MAX_LABEL_CHARS ||
            s.trim() != s || s.chars().any(|c| c.is_control() ||
                matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        {
            return Err(ManifestError::InvalidLabel);
        }
        Ok(Self(s.to_owned()))
    }
    pub fn as_str(&self) -> &str { &self.0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Version { pub major: u16, pub minor: u16, pub patch: u16 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SdkRange {
    pub major: u16,
    pub min_minor: u16,
    pub max_minor: u16,
}
impl SdkRange {
    fn validate(self) -> Result<(), ManifestError> {
        if self.min_minor > self.max_minor { return Err(ManifestError::InvalidVersionRange); }
        if self.major != SDK_MAJOR || !(self.min_minor..=self.max_minor).contains(&SDK_MINOR) {
            return Err(ManifestError::UnsupportedSdk);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Capability {
    Render, DesktopSummary, LayoutSummary, HealthSummary, LocalClock,
    BatteryStatus, ResourceMetrics, CatalogView,
    SelectExistingDesktop, OpenHoekSettings,
}
impl Capability {
    fn is_control(self) -> bool {
        matches!(self, Self::SelectExistingDesktop | Self::OpenHoekSettings)
    }
}

/// Supplied by host's audited registry/owner grant, not pack data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin { BuiltIn, OwnerDataOnly }

/// External data-only packs cannot get control capabilities in this schema,
/// even if a caller accidentally enables such grants. Owner resource metrics
/// are explicitly opt-in. The catalog holds opaque IDs, not app launch paths.
pub struct Policy {
    origin: Origin,
    grants: BTreeSet<Capability>,
    approved_catalog: BTreeSet<CatalogId>,
}
impl Policy {
    pub fn new(origin: Origin, grants: &[Capability], approved_catalog: Vec<CatalogId>) -> Result<Self, ManifestError> {
        if approved_catalog.len() > MAX_APPROVED_CATALOG { return Err(ManifestError::TooManyApprovedCatalogEntries); }
        let count = approved_catalog.len();
        let approved_catalog: BTreeSet<_> = approved_catalog.into_iter().collect();
        if approved_catalog.len() != count { return Err(ManifestError::DuplicateId); }
        let set: BTreeSet<_> = grants.iter().copied().collect();
        if set.len() != grants.len() { return Err(ManifestError::DuplicateCapability); }
        Ok(Self { origin, grants: set, approved_catalog })
    }
    fn permits(&self, capability: Capability) -> bool {
        self.grants.contains(&capability) && (self.origin == Origin::BuiltIn || !capability.is_control())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RasterFormat { Png, Ico }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IconAsset {
    pub id: IconId,
    pub format: RasterFormat,
    pub width: u16,
    pub height: u16,
    pub encoded_bytes: u32,
}
impl IconAsset {
    fn decoded_bytes(&self) -> Result<u64, ManifestError> {
        if self.width == 0 || self.height == 0 || self.width > MAX_ICON_DIMENSION ||
            self.height > MAX_ICON_DIMENSION || self.encoded_bytes == 0 || self.encoded_bytes > MAX_ICON_BYTES
        {
            return Err(ManifestError::InvalidIcon);
        }
        // A metadata budget, not proof about actual encoded data. A real loader
        // must independently verify dimensions/format/bounds during decoding.
        Ok(u64::from(self.width) * u64::from(self.height) * 4)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltInIcon { Workspace, Clock, Battery, Cpu, Memory, Health, AppCatalog, Settings }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IconRef { BuiltIn(BuiltInIcon), Asset(IconId) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Placement { BottomLeft, BottomCenter, BottomRight }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetLayout {
    pub placement: Placement,
    pub order: i16,
    pub min_width_dp: u16,
    pub max_width_dp: u16,
    pub padding_dp: u8,
    pub gap_dp: u8,
}
impl WidgetLayout {
    fn validate(self) -> Result<(), ManifestError> {
        if self.order.unsigned_abs() > 1000 || self.min_width_dp < 8 ||
            self.max_width_dp < self.min_width_dp || self.max_width_dp > MAX_WIDGET_WIDTH_DP ||
            self.padding_dp > 64 || self.gap_dp > 64
        {
            return Err(ManifestError::InvalidLayout);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataSource {
    DesktopSummary, LayoutSummary, HealthSummary, LocalClock, BatteryStatus,
    ResourceMetrics,
}
impl DataSource {
    fn capability(self) -> Capability {
        match self {
            Self::DesktopSummary => Capability::DesktopSummary,
            Self::LayoutSummary => Capability::LayoutSummary,
            Self::HealthSummary => Capability::HealthSummary,
            Self::LocalClock => Capability::LocalClock,
            Self::BatteryStatus => Capability::BatteryStatus,
            Self::ResourceMetrics => Capability::ResourceMetrics,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetRenderer { Workspaces, ManagedCount, Health, Clock, Battery, Cpu, Memory }
impl WidgetRenderer {
    fn source(self) -> DataSource {
        match self {
            Self::Workspaces => DataSource::DesktopSummary,
            Self::ManagedCount => DataSource::LayoutSummary,
            Self::Health => DataSource::HealthSummary,
            Self::Clock => DataSource::LocalClock,
            Self::Battery => DataSource::BatteryStatus,
            Self::Cpu | Self::Memory => DataSource::ResourceMetrics,
        }
    }
}

/// These annotate the trusted renderer's *explicit user interaction*.
/// There is no automatic command on load/update, raw command or payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetAction { SelectExistingDesktop, OpenHoekSettings }
impl WidgetAction {
    fn capability(self) -> Capability {
        match self {
            Self::SelectExistingDesktop => Capability::SelectExistingDesktop,
            Self::OpenHoekSettings => Capability::OpenHoekSettings,
        }
    }
    fn allowed_for(self, renderer: WidgetRenderer) -> bool {
        matches!((self, renderer),
            (Self::SelectExistingDesktop, WidgetRenderer::Workspaces) |
            (Self::OpenHoekSettings, WidgetRenderer::Health))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Widget {
    pub renderer: WidgetRenderer,
    pub data: DataSource,
    pub layout: WidgetLayout,
    pub icon: Option<IconRef>,
    pub style_theme: Option<ModuleId>,
    pub interaction: Option<WidgetAction>,
}
impl Widget {
    fn required_capabilities(&self) -> Result<BTreeSet<Capability>, ManifestError> {
        self.layout.validate()?;
        if self.renderer.source() != self.data ||
            self.interaction.is_some_and(|a| !a.allowed_for(self.renderer))
        {
            return Err(ManifestError::InvalidWidget);
        }
        let mut required = BTreeSet::from([Capability::Render, self.data.capability()]);
        if let Some(action) = self.interaction { required.insert(action.capability()); }
        Ok(required)
    }
}

/// Inert organization of an owner's approved catalog. The launcher host
/// alone handles an actual user selection; no path, program/argv, URL or
/// execute operation is represented in the manifest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LauncherGroup {
    pub id: GroupId,
    pub label: Label,
    pub icon: Option<IconRef>,
    pub entries: Vec<CatalogId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Launcher { pub groups: Vec<LauncherGroup>, pub style_theme: Option<ModuleId> }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u8)]
pub enum ColorToken {
    PanelBackground, PanelForeground, Border, Accent, Focus, Disabled,
    Warning, Error,
}
impl ColorToken {
    const ALL: [Self; 8] = [
        Self::PanelBackground, Self::PanelForeground, Self::Border, Self::Accent,
        Self::Focus, Self::Disabled, Self::Warning, Self::Error,
    ];
    fn index(self) -> usize { self as usize }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb { pub r: u8, pub g: u8, pub b: u8 }
impl Rgb { pub const fn new(r: u8, g: u8, b: u8) -> Self { Self { r, g, b } } }

const STOCK_COLORS: [Rgb; 8] = [
    Rgb::new(24, 24, 24), Rgb::new(240, 240, 240), Rgb::new(80, 80, 80),
    Rgb::new(84, 166, 255), Rgb::new(255, 255, 255), Rgb::new(145, 145, 145),
    Rgb::new(255, 200, 80), Rgb::new(255, 110, 110),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorValue { Literal(Rgb), Reference(ColorToken) }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorBinding { pub token: ColorToken, pub value: ColorValue }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThemeStyle {
    pub radius_dp: u8,
    pub border_dp: u8,
    pub spacing_dp: u8,
    pub opacity_percent: u8,
    pub font_size_dp: u8,
}
impl Default for ThemeStyle {
    fn default() -> Self {
        Self { radius_dp: 0, border_dp: 1, spacing_dp: 8, opacity_percent: 100, font_size_dp: 14 }
    }
}
impl ThemeStyle {
    fn validate(self) -> Result<(), ManifestError> {
        if self.radius_dp > 32 || self.border_dp > 8 || self.spacing_dp > 64 ||
            !(70..=100).contains(&self.opacity_percent) || !(10..=40).contains(&self.font_size_dp) {
            return Err(ManifestError::InvalidTheme);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Theme {
    /// Inherit resolved colors from a theme in this same pack. Geometry
    /// properties are explicit for each theme, never inherited implicitly.
    pub base: Option<ModuleId>,
    pub palette: Vec<ColorBinding>,
    pub style: ThemeStyle,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedTheme { colors: [Rgb; 8], pub style: ThemeStyle }
impl ResolvedTheme {
    pub fn color(&self, token: ColorToken) -> Rgb { self.colors[token.index()] }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ModuleKind { Widget(Widget), Launcher(Launcher), Theme(Theme) }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Module {
    pub id: ModuleId,
    pub display_name: Label,
    pub version: Version,
    /// Exact least-privilege required set, not permission to grant itself
    /// access. Redundant capability entries and unused grants are rejected.
    pub capabilities: Vec<Capability>,
    /// Local data-only dependency ordering. No executable imports or remote
    /// packages. Theme references add separate implicit dependencies.
    pub depends_on: Vec<ModuleId>,
    pub kind: ModuleKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pack {
    pub schema: u16,
    pub sdk: SdkRange,
    pub id: PackId,
    pub version: Version,
    pub modules: Vec<Module>,
    /// Metadata keyed by inert asset IDs. No filesystem paths or URLs.
    pub icons: Vec<IconAsset>,
}

/// Successful pure validation. Host still needs independent decoder/file,
/// provenance and user grant checks. No executable functionality in a pack.
#[derive(Clone, Debug)]
pub struct ValidatedPack {
    ordered: Vec<ModuleId>,
    themes: BTreeMap<ModuleId, ResolvedTheme>,
    required_capabilities: BTreeMap<ModuleId, BTreeSet<Capability>>,
}
impl ValidatedPack {
    pub fn ordered_modules(&self) -> &[ModuleId] { &self.ordered }
    pub fn theme(&self, id: &ModuleId) -> Option<&ResolvedTheme> { self.themes.get(id) }
    pub fn capabilities(&self, id: &ModuleId) -> Option<&BTreeSet<Capability>> { self.required_capabilities.get(id) }
}

fn check_icon(icon: Option<&IconRef>, icons: &BTreeSet<IconId>) -> Result<(), ManifestError> {
    if let Some(IconRef::Asset(id)) = icon {
        if !icons.contains(id) { return Err(ManifestError::UnknownIcon); }
    }
    Ok(())
}

fn visit(
    id: &ModuleId, edges: &BTreeMap<ModuleId, Vec<ModuleId>>,
    visiting: &mut BTreeSet<ModuleId>, visited: &mut BTreeSet<ModuleId>, out: &mut Vec<ModuleId>,
) -> Result<(), ManifestError> {
    if visited.contains(id) { return Ok(()); }
    if !visiting.insert(id.clone()) { return Err(ManifestError::DependencyCycle); }
    for target in edges.get(id).ok_or(ManifestError::UnknownDependency)? {
        visit(target, edges, visiting, visited, out)?;
    }
    visiting.remove(id);
    visited.insert(id.clone());
    out.push(id.clone());
    Ok(())
}

/// Resolve local aliases against final local overrides, or inherited stock/
/// concrete ancestor colors. Ancestor aliases are resolved before inheritance;
/// child overrides do not re-evaluate ancestor expressions. Bounded 8 tokens.
fn resolve_theme(theme: &Theme, base: [Rgb; 8]) -> Result<ResolvedTheme, ManifestError> {
    theme.style.validate()?;
    if theme.palette.len() > ColorToken::ALL.len() { return Err(ManifestError::InvalidTheme); }
    let mut local = [None; 8];
    for binding in &theme.palette {
        if local[binding.token.index()].replace(binding.value).is_some() {
            return Err(ManifestError::DuplicateToken);
        }
    }
    fn eval(index: usize, local: &[Option<ColorValue>; 8], base: &[Rgb; 8],
        visiting: &mut [bool; 8], done: &mut [Option<Rgb>; 8]) -> Result<Rgb, ManifestError>
    {
        if let Some(color) = done[index] { return Ok(color); }
        if visiting[index] { return Err(ManifestError::ColorCycle); }
        visiting[index] = true;
        let result = match local[index] {
            None => base[index],
            Some(ColorValue::Literal(c)) => c,
            Some(ColorValue::Reference(token)) => eval(token.index(), local, base, visiting, done)?,
        };
        visiting[index] = false;
        done[index] = Some(result);
        Ok(result)
    }
    let mut visiting = [false; 8];
    let mut done = [None; 8];
    let mut colors = base;
    for token in ColorToken::ALL {
        colors[token.index()] = eval(token.index(), &local, &base, &mut visiting, &mut done)?;
    }
    Ok(ResolvedTheme { colors, style: theme.style })
}

pub fn validate(pack: &Pack, policy: &Policy) -> Result<ValidatedPack, ManifestError> {
    if pack.schema != SCHEMA { return Err(ManifestError::UnsupportedSchema); }
    pack.sdk.validate()?;
    if reserved(pack.id.as_str()) && policy.origin != Origin::BuiltIn {
        return Err(ManifestError::ReservedNamespace);
    }
    if pack.modules.is_empty() { return Err(ManifestError::EmptyPack); }
    if pack.modules.len() > MAX_MODULES { return Err(ManifestError::TooManyModules); }
    if pack.icons.len() > MAX_ICONS { return Err(ManifestError::TooManyIcons); }

    let namespace = pack.id.as_str();
    let mut icons = BTreeSet::new();
    let mut encoded = 0u64;
    let mut decoded = 0u64;
    for icon in &pack.icons {
        if !is_child(namespace, icon.id.as_str()) { return Err(ManifestError::ForeignId); }
        if !icons.insert(icon.id.clone()) { return Err(ManifestError::DuplicateId); }
        encoded += u64::from(icon.encoded_bytes);
        decoded += icon.decoded_bytes()?;
        if encoded > MAX_TOTAL_ENCODED || decoded > MAX_TOTAL_DECODED { return Err(ManifestError::AssetBudget); }
    }
    let mut modules = BTreeMap::new();
    let mut all_ids = BTreeSet::new();
    for icon in &pack.icons { all_ids.insert(icon.id.as_str()); }
    for module in &pack.modules {
        if !is_child(namespace, module.id.as_str()) { return Err(ManifestError::ForeignId); }
        if !all_ids.insert(module.id.as_str()) || modules.insert(module.id.clone(), module).is_some() {
            return Err(ManifestError::DuplicateId);
        }
    }

    let mut edges = BTreeMap::new();
    let mut required_capabilities = BTreeMap::new();
    let mut catalog_total = 0usize;
    for module in &pack.modules {
        if module.depends_on.len() > MAX_DEPENDENCIES { return Err(ManifestError::TooManyDependencies); }
        let mut local_edges: BTreeSet<_> = module.depends_on.iter().cloned().collect();
        if local_edges.len() != module.depends_on.len() { return Err(ManifestError::DuplicateId); }
        let mut implicit_theme: Option<&ModuleId> = None;
        let required = match &module.kind {
            ModuleKind::Widget(w) => {
                check_icon(w.icon.as_ref(), &icons)?;
                implicit_theme = w.style_theme.as_ref();
                w.required_capabilities()?
            }
            ModuleKind::Launcher(l) => {
                implicit_theme = l.style_theme.as_ref();
                if l.groups.is_empty() { return Err(ManifestError::EmptyGroup); }
                if l.groups.len() > MAX_GROUPS { return Err(ManifestError::TooManyGroups); }
                let mut entries = BTreeSet::new();
                for group in &l.groups {
                    if !is_child(module.id.as_str(), group.id.as_str()) { return Err(ManifestError::ForeignId); }
                    if !all_ids.insert(group.id.as_str()) { return Err(ManifestError::DuplicateId); }
                    if group.entries.is_empty() { return Err(ManifestError::EmptyGroup); }
                    // Bound before extending a set/allocating from entries.
                    if group.entries.len() > MAX_CATALOG_ENTRIES ||
                        catalog_total + group.entries.len() > MAX_CATALOG_ENTRIES {
                        return Err(ManifestError::TooManyCatalogEntries);
                    }
                    catalog_total += group.entries.len();
                    check_icon(group.icon.as_ref(), &icons)?;
                    for id in &group.entries {
                        if !entries.insert(id.clone()) { return Err(ManifestError::DuplicateId); }
                        if !policy.approved_catalog.contains(id) { return Err(ManifestError::UnknownCatalogEntry); }
                    }
                }
                BTreeSet::from([Capability::Render, Capability::CatalogView])
            }
            ModuleKind::Theme(t) => {
                t.style.validate()?;
                if t.palette.len() > ColorToken::ALL.len() { return Err(ManifestError::InvalidTheme); }
                implicit_theme = t.base.as_ref();
                BTreeSet::from([Capability::Render])
            }
        };
        if let Some(theme_id) = implicit_theme {
            match modules.get(theme_id).map(|m| &m.kind) {
                Some(ModuleKind::Theme(_)) => {}
                Some(_) => return Err(ManifestError::WrongDependencyKind),
                None => return Err(ManifestError::UnknownDependency),
            }
            if !local_edges.insert(theme_id.clone()) { return Err(ManifestError::DuplicateId); }
        }
        if local_edges.len() > MAX_DEPENDENCIES { return Err(ManifestError::TooManyDependencies); }
        if local_edges.iter().any(|id| !modules.contains_key(id)) { return Err(ManifestError::UnknownDependency); }
        // At most ten distinct enum capabilities, validate duplicates before
        // comparing exact requirements. Vec may have been decoded externally.
        if module.capabilities.len() > 10 { return Err(ManifestError::CapabilityMismatch); }
        let declared: BTreeSet<_> = module.capabilities.iter().copied().collect();
        if declared.len() != module.capabilities.len() { return Err(ManifestError::DuplicateCapability); }
        if declared != required { return Err(ManifestError::CapabilityMismatch); }
        if required.iter().any(|&cap| !policy.permits(cap)) { return Err(ManifestError::CapabilityDenied); }

        edges.insert(module.id.clone(), local_edges.into_iter().collect());
        required_capabilities.insert(module.id.clone(), required);
    }

    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut ordered = Vec::with_capacity(pack.modules.len());
    // BTreeMap and sorted dependency edges give deterministic order,
    // independent of source array order.
    for id in modules.keys() { visit(id, &edges, &mut visiting, &mut visited, &mut ordered)?; }

    let mut themes: BTreeMap<ModuleId, ResolvedTheme> = BTreeMap::new();
    for id in &ordered {
        if let ModuleKind::Theme(theme) = &modules[id].kind {
            let base = match &theme.base {
                Some(id) => themes.get(id).ok_or(ManifestError::UnknownDependency)?.colors,
                None => STOCK_COLORS,
            };
            themes.insert(id.clone(), resolve_theme(theme, base)?);
        }
    }
    Ok(ValidatedPack { ordered, themes, required_capabilities })
}

/// Registry-wide uniqueness before combining independently valid packs.
/// Does not automatically install/merge/enable any pack. A malicious pack
/// claiming another owner namespace is rejected by trusted registry policy,
/// not by reverse-domain naming alone.
pub fn unique_pack_ids(packs: &[PackId]) -> bool {
    if packs.len() > MAX_MODULES { return false; }
    let ids: BTreeSet<_> = packs.iter().map(|id| id.as_str()).collect();
    if ids.len() != packs.len() { return false; }
    // Disallow overlapping namespaces; one pack cannot masquerade as a
    // subnamespace of another enabled pack.
    !ids.iter().any(|&a| ids.iter().any(|&b| a != b && is_child(a, b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn module(s: &str) -> ModuleId { ModuleId::new(s).unwrap() }
    fn icon(s: &str) -> IconId { IconId::new(s).unwrap() }
    fn catalog(s: &str) -> CatalogId { CatalogId::new(s).unwrap() }
    fn label(s: &str) -> Label { Label::new(s).unwrap() }
    fn version() -> Version { Version { major: 1, minor: 0, patch: 0 } }
    fn policy(origin: Origin, extra: &[Capability]) -> Policy {
        let mut caps = vec![Capability::Render, Capability::DesktopSummary, Capability::LayoutSummary,
            Capability::HealthSummary, Capability::LocalClock, Capability::BatteryStatus, Capability::CatalogView];
        caps.extend_from_slice(extra);
        Policy::new(origin, &caps, vec![catalog("local.editor"), catalog("local.terminal")]).unwrap()
    }
    fn owner_policy() -> Policy { policy(Origin::OwnerDataOnly, &[]) }
    fn base_widget() -> Widget {
        Widget {
            renderer: WidgetRenderer::Clock, data: DataSource::LocalClock,
            layout: WidgetLayout { placement: Placement::BottomRight, order: 20,
                min_width_dp: 72, max_width_dp: 180, padding_dp: 4, gap_dp: 8 },
            icon: Some(IconRef::BuiltIn(BuiltInIcon::Clock)),
            style_theme: Some(module("owner.pack.base")), interaction: None,
        }
    }
    fn theme_module(id: &str, base: Option<ModuleId>, palette: Vec<ColorBinding>) -> Module {
        Module { id: module(id), display_name: label("Square"), version: version(),
            capabilities: vec![Capability::Render], depends_on: vec![],
            kind: ModuleKind::Theme(Theme { base, palette, style: ThemeStyle::default() }) }
    }
    fn pack() -> Pack {
        Pack {
            schema: SCHEMA, sdk: SdkRange { major: SDK_MAJOR, min_minor: 0, max_minor: 1 },
            id: PackId::new("owner.pack").unwrap(), version: version(),
            modules: vec![
                Module { id: module("owner.pack.clock"), display_name: label("Время"), version: version(),
                    capabilities: vec![Capability::Render, Capability::LocalClock], depends_on: vec![],
                    kind: ModuleKind::Widget(base_widget()) },
                theme_module("owner.pack.base", None, vec![
                    ColorBinding { token: ColorToken::Accent, value: ColorValue::Literal(Rgb::new(20, 40, 60)) }]),
                Module { id: module("owner.pack.apps"), display_name: label("Applications"), version: version(),
                    capabilities: vec![Capability::Render, Capability::CatalogView], depends_on: vec![],
                    kind: ModuleKind::Launcher(Launcher { style_theme: Some(module("owner.pack.base")),
                        groups: vec![LauncherGroup { id: GroupId::new("owner.pack.apps.tools").unwrap(),
                            label: label("Tools"), icon: Some(IconRef::Asset(icon("owner.pack.icon.tools"))),
                            entries: vec![catalog("local.editor"), catalog("local.terminal")] }] }) },
            ],
            icons: vec![IconAsset { id: icon("owner.pack.icon.tools"), format: RasterFormat::Png,
                width: 64, height: 64, encoded_bytes: 4096 }],
        }
    }
    fn widget(p: &mut Pack) -> &mut Widget {
        match &mut p.modules[0].kind { ModuleKind::Widget(w) => w, _ => unreachable!() }
    }
    fn launcher(p: &mut Pack) -> &mut Launcher {
        match &mut p.modules[2].kind { ModuleKind::Launcher(l) => l, _ => unreachable!() }
    }
    fn err(p: &Pack) -> ManifestError { validate(p, &owner_policy()).unwrap_err() }

    #[test]
    fn bounded_names_and_display_labels() {
        for s in ["", "single", "A.pack", "owner..pack", "owner.pack.", "owner./pack",
            "owner.\\pack", "owner.pack\0", "owner. pack", "owner://path", "owner.1pack"] {
            assert_eq!(ModuleId::new(s), Err(ManifestError::InvalidId), "{s:?}");
        }
        assert!(ModuleId::new("owner.pack.theme_v1").is_ok());
        assert_eq!(PackId::new(&format!("owner.{}", "a".repeat(64))), Err(ManifestError::InvalidId));
        assert!(Label::new("日本語 и русский").is_ok());
        for s in ["", " ", " padded", "tail ", "line\nnext", "x\u{202e}exe", "x\0y"] {
            assert_eq!(Label::new(s), Err(ManifestError::InvalidLabel));
        }
        assert_eq!(Label::new(&"a".repeat(MAX_LABEL_CHARS + 1)), Err(ManifestError::InvalidLabel));
        assert_eq!(Label::new(&"界".repeat(44)), Err(ManifestError::InvalidLabel));
    }

    #[test]
    fn version_and_namespace_gates() {
        let mut p = pack();
        p.schema = 2; assert_eq!(err(&p), ManifestError::UnsupportedSchema);
        p = pack(); p.sdk.major = 2; assert_eq!(err(&p), ManifestError::UnsupportedSdk);
        p = pack(); p.sdk.min_minor = 1; assert_eq!(err(&p), ManifestError::UnsupportedSdk);
        p = pack(); p.sdk.min_minor = 2; assert_eq!(err(&p), ManifestError::InvalidVersionRange);
        p = pack(); p.id = PackId::new("hoek.pack").unwrap();
        assert_eq!(err(&p), ManifestError::ReservedNamespace);
        p = pack(); p.modules[0].id = module("other.pack.clock");
        assert_eq!(err(&p), ManifestError::ForeignId);
        p = pack(); p.modules[0].id = module("owner.packother.clock");
        assert_eq!(err(&p), ManifestError::ForeignId);
        let ids = [PackId::new("owner.pack").unwrap(), PackId::new("owner.other").unwrap()];
        assert!(unique_pack_ids(&ids));
        assert!(!unique_pack_ids(&[ids[0].clone(), ids[0].clone()]));
        assert!(!unique_pack_ids(&[ids[0].clone(), PackId::new("owner.pack.child").unwrap()]));
    }

    #[test]
    fn valid_pack_topological_order_and_stock_square() {
        let p = pack();
        let result = validate(&p, &owner_policy()).unwrap();
        assert_eq!(result.ordered_modules(), [module("owner.pack.base"), module("owner.pack.apps"), module("owner.pack.clock")]);
        let base = result.theme(&module("owner.pack.base")).unwrap();
        assert_eq!(base.style.radius_dp, 0);
        assert_eq!(base.color(ColorToken::Accent), Rgb::new(20, 40, 60));
        assert_eq!(base.color(ColorToken::PanelForeground), STOCK_COLORS[1]);
        let mut reversed = p.clone(); reversed.modules.reverse();
        assert_eq!(validate(&reversed, &owner_policy()).unwrap().ordered_modules(), result.ordered_modules());
    }

    #[test]
    fn reject_empty_overlong_duplicate_and_unknown_refs() {
        let mut p = pack(); p.modules.clear(); assert_eq!(err(&p), ManifestError::EmptyPack);
        p = pack(); p.modules = vec![p.modules[0].clone(); MAX_MODULES + 1];
        assert_eq!(err(&p), ManifestError::TooManyModules);
        p = pack(); p.modules.push(p.modules[0].clone()); assert_eq!(err(&p), ManifestError::DuplicateId);
        p = pack(); p.icons.push(p.icons[0].clone()); assert_eq!(err(&p), ManifestError::DuplicateId);
        p = pack(); p.modules[0].id = module("owner.pack.icon.tools"); assert_eq!(err(&p), ManifestError::DuplicateId);
        p = pack(); p.modules[0].depends_on = vec![module("owner.pack.base"); MAX_DEPENDENCIES + 1];
        assert_eq!(err(&p), ManifestError::TooManyDependencies);
        p = pack(); p.modules[0].depends_on.push(module("other.pack.external"));
        assert_eq!(err(&p), ManifestError::UnknownDependency);
        p = pack(); p.modules[0].depends_on.push(module("owner.pack.base"));
        assert_eq!(err(&p), ManifestError::DuplicateId); // also implicit
        p = pack(); widget(&mut p).style_theme = Some(module("owner.pack.apps"));
        assert_eq!(err(&p), ManifestError::WrongDependencyKind);
    }

    #[test]
    fn graph_cycles_including_inherited_theme_and_mixed_dependencies() {
        let mut p = pack();
        p.modules[1].depends_on.push(module("owner.pack.clock"));
        assert_eq!(err(&p), ManifestError::DependencyCycle);
        p = pack(); p.modules[0].depends_on.push(module("owner.pack.clock"));
        assert_eq!(err(&p), ManifestError::DependencyCycle);
        p = pack();
        if let ModuleKind::Theme(t) = &mut p.modules[1].kind { t.base = Some(module("owner.pack.child")); }
        p.modules.push(theme_module("owner.pack.child", Some(module("owner.pack.base")), vec![]));
        assert_eq!(err(&p), ManifestError::DependencyCycle);
    }

    #[test]
    fn theme_alias_resolution_inheritance_and_cycle_rejection() {
        let mut p = pack();
        p.modules.push(theme_module("owner.pack.child", Some(module("owner.pack.base")), vec![
            ColorBinding { token: ColorToken::Focus, value: ColorValue::Reference(ColorToken::Accent) },
            ColorBinding { token: ColorToken::Border, value: ColorValue::Reference(ColorToken::Focus) },
        ]));
        let v = validate(&p, &owner_policy()).unwrap();
        let t = v.theme(&module("owner.pack.child")).unwrap();
        assert_eq!(t.color(ColorToken::Focus), Rgb::new(20, 40, 60));
        assert_eq!(t.color(ColorToken::Border), Rgb::new(20, 40, 60));
        if let ModuleKind::Theme(t) = &mut p.modules[3].kind {
            t.palette.push(ColorBinding { token: ColorToken::Accent, value: ColorValue::Reference(ColorToken::Border) });
        }
        assert_eq!(err(&p), ManifestError::ColorCycle);
        if let ModuleKind::Theme(t) = &mut p.modules[3].kind {
            t.palette.pop();
            t.palette.push(ColorBinding { token: ColorToken::Focus, value: ColorValue::Literal(Rgb::new(1, 2, 3)) });
        }
        assert_eq!(err(&p), ManifestError::DuplicateToken);
        p = pack();
        if let ModuleKind::Theme(t) = &mut p.modules[1].kind { t.style.opacity_percent = 0; }
        assert_eq!(err(&p), ManifestError::InvalidTheme);
        p = pack();
        if let ModuleKind::Theme(t) = &mut p.modules[1].kind {
            t.palette = vec![ColorBinding { token: ColorToken::Accent, value: ColorValue::Reference(ColorToken::Accent) }];
        }
        assert_eq!(err(&p), ManifestError::ColorCycle);
    }

    #[test]
    fn capability_exactness_owner_grants_and_no_external_control() {
        let mut p = pack();
        p.modules[0].capabilities.push(Capability::Render);
        assert_eq!(err(&p), ManifestError::DuplicateCapability);
        p = pack(); p.modules[0].capabilities.push(Capability::ResourceMetrics);
        assert_eq!(err(&p), ManifestError::CapabilityMismatch);
        p = pack(); p.modules[0].capabilities.pop();
        assert_eq!(err(&p), ManifestError::CapabilityMismatch);
        p = pack(); widget(&mut p).renderer = WidgetRenderer::Cpu; widget(&mut p).data = DataSource::ResourceMetrics;
        p.modules[0].capabilities = vec![Capability::Render, Capability::ResourceMetrics];
        assert_eq!(err(&p), ManifestError::CapabilityDenied);
        assert!(validate(&p, &policy(Origin::OwnerDataOnly, &[Capability::ResourceMetrics])).is_ok());

        let w = widget(&mut p); w.renderer = WidgetRenderer::Workspaces; w.data = DataSource::DesktopSummary;
        w.interaction = Some(WidgetAction::SelectExistingDesktop);
        p.modules[0].capabilities = vec![Capability::Render, Capability::DesktopSummary, Capability::SelectExistingDesktop];
        assert_eq!(validate(&p, &policy(Origin::OwnerDataOnly, &[Capability::SelectExistingDesktop])).unwrap_err(),
            ManifestError::CapabilityDenied);
        assert!(validate(&p, &policy(Origin::BuiltIn, &[Capability::SelectExistingDesktop])).is_ok());
        assert_eq!(validate(&p, &policy(Origin::BuiltIn, &[])).unwrap_err(), ManifestError::CapabilityDenied);
        // No arbitrary automatic command, only matching renderer interaction.
        widget(&mut p).interaction = Some(WidgetAction::OpenHoekSettings);
        assert_eq!(validate(&p, &policy(Origin::BuiltIn, &[Capability::OpenHoekSettings])).unwrap_err(),
            ManifestError::InvalidWidget);
    }

    #[test]
    fn malformed_widget_geometry_and_source() {
        let mut p = pack(); widget(&mut p).data = DataSource::DesktopSummary;
        assert_eq!(err(&p), ManifestError::InvalidWidget);
        for (min, max, pad, order) in [(0, 64, 0, 0), (64, 32, 0, 0), (8, 2049, 0, 0),
            (8, 64, 65, 0), (8, 64, 0, i16::MIN)] {
            p = pack(); let l = &mut widget(&mut p).layout;
            l.min_width_dp = min; l.max_width_dp = max; l.padding_dp = pad; l.order = order;
            assert_eq!(err(&p), ManifestError::InvalidLayout);
        }
    }

    #[test]
    fn icon_budget_ids_dimensions_and_refs() {
        let mut p = pack(); p.icons[0].width = 0; assert_eq!(err(&p), ManifestError::InvalidIcon);
        p = pack(); p.icons[0].height = MAX_ICON_DIMENSION + 1; assert_eq!(err(&p), ManifestError::InvalidIcon);
        p = pack(); p.icons[0].encoded_bytes = MAX_ICON_BYTES + 1; assert_eq!(err(&p), ManifestError::InvalidIcon);
        p = pack(); p.icons[0].id = icon("other.pack.icon.tools"); assert_eq!(err(&p), ManifestError::ForeignId);
        p = pack(); p.icons.clear(); assert_eq!(err(&p), ManifestError::UnknownIcon);
        p = pack(); p.icons = vec![p.icons[0].clone(); MAX_ICONS + 1]; assert_eq!(err(&p), ManifestError::TooManyIcons);
        p = pack();
        p.icons = (0..5).map(|i| IconAsset { id: icon(&format!("owner.pack.icon.i{i}")),
            format: RasterFormat::Ico, width: 1, height: 1, encoded_bytes: MAX_ICON_BYTES }).collect();
        assert_eq!(err(&p), ManifestError::AssetBudget);
        p = pack();
        p.icons = (0..9).map(|i| IconAsset { id: icon(&format!("owner.pack.icon.i{i}")),
            format: RasterFormat::Png, width: MAX_ICON_DIMENSION, height: MAX_ICON_DIMENSION, encoded_bytes: 1 }).collect();
        assert_eq!(err(&p), ManifestError::AssetBudget);
    }

    #[test]
    fn launcher_groups_use_only_approved_ids_and_caps() {
        let mut p = pack(); launcher(&mut p).groups[0].entries.push(catalog("local.unapproved"));
        assert_eq!(err(&p), ManifestError::UnknownCatalogEntry);
        p = pack(); launcher(&mut p).groups[0].entries.push(catalog("local.editor"));
        assert_eq!(err(&p), ManifestError::DuplicateId);
        p = pack(); launcher(&mut p).groups[0].entries.clear();
        assert_eq!(err(&p), ManifestError::EmptyGroup);
        p = pack(); launcher(&mut p).groups[0].entries = vec![catalog("local.editor"); MAX_CATALOG_ENTRIES + 1];
        assert_eq!(err(&p), ManifestError::TooManyCatalogEntries);
        p = pack(); let group = launcher(&mut p).groups[0].clone();
        launcher(&mut p).groups = vec![group; MAX_GROUPS + 1];
        assert_eq!(err(&p), ManifestError::TooManyGroups);
        p = pack(); launcher(&mut p).groups[0].id = GroupId::new("owner.pack.group").unwrap();
        assert_eq!(err(&p), ManifestError::ForeignId);
        assert!(matches!(Policy::new(Origin::OwnerDataOnly, &[Capability::Render],
            vec![catalog("local.editor"), catalog("local.editor")]), Err(ManifestError::DuplicateId)));
    }
}
