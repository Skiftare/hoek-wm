//! Future 2.x declarative layout preference model. Isolated from the current
//! config loader and native window manager. All dimensions below are logical
//! requests (gap in DIPs, width as a percent); this module never touches
//! windows, physical coordinates, DPI scaling, or disk.
//!
//! Future raw TOML adapter can add optional default_width_preset,
//! [[layout.width_presets]] and [[layout.monitors]] alongside the existing
//! LayoutConfig leaves. The same verified monitor observation and selector
//! matching contract as monitor_prefs is reused instead of persisting an
//! HMONITOR, DISPLAYn or ordinal.
use super::{LayoutConfig, PanelConfig};
use super::monitor_prefs::{
    MonitorObservation, MonitorPrefs, MonitorPrefsError, MonitorRule, PanelScope, RuleStatus, MAX_MONITOR_RULES,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;

pub const MAX_CUSTOM_WIDTH_PRESETS: usize = 16;
pub const MAX_WIDTH_PRESET_NAME_BYTES: usize = 32;
pub const BUILTIN_WIDTH_PRESETS: [(&str, u8);4] = [
    ("compact",32), ("half",48), ("wide",64), ("full",100),
];

/// Optional additional configuration. No fields are required for an old
/// file. The base LayoutConfig supplies the legacy numeric values first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutPrefs {
    /// Explicit new opt-in; when present, beats the legacy numeric default
    /// width. Otherwise the old default_width_percent is used unchanged.
    pub default_width_preset: Option<String>,
    /// Flat named widths, kept in user-declared order; no inheritance/scripts.
    pub width_presets: Vec<NamedWidthPreset>,
    pub monitors: Vec<MonitorLayoutRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedWidthPreset {
    pub name: String,
    pub width_percent: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorLayoutRule {
    /// Same exact "primary" or "device:<verified CCD path>" as panel prefs.
    pub selector: String,
    pub gap_px: Option<i32>,
    /// Specify a direct width OR a named preset here, never both.
    pub default_width_percent: Option<u8>,
    pub default_width_preset: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveLayout {
    pub gap_px: i32,
    pub default_width_percent: u8,
    /// None means a direct numeric width; a name is informational metadata
    /// for the selected preset. Layout consumers use the resolved percentage.
    pub width_preset: Option<String>,
    /// Retains the old global semantics, not an independent monitor override.
    pub prevent_minimize: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveMonitorLayout {
    pub runtime_id: u64,
    pub stable_path: Option<String>,
    pub primary: bool,
    /// Observation metadata only; no coordinate scaling performed here.
    pub dpi: u32,
    pub layout: EffectiveLayout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLayouts {
    pub global: EffectiveLayout,
    /// Runtime ID order, not a persistent ordering or selector.
    pub monitors: Vec<EffectiveMonitorLayout>,
    /// Original user rule order, including disconnected/ambiguous selectors.
    pub rule_status: Vec<RuleStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutPrefsError {
    TooManyPresets { count: usize },
    InvalidName(String),
    ReservedName(String),
    DuplicateName(String),
    UnknownPreset { location:String, name:String },
    InvalidGap { location:String, value:i32 },
    InvalidWidth { location:String, value:u8 },
    ConflictingWidth { index:usize },
    Monitor(MonitorPrefsError),
}

impl fmt::Display for LayoutPrefsError {
    fn fmt(&self, f:&mut fmt::Formatter<'_>)->fmt::Result {
        match self {
            Self::TooManyPresets{count}=>write!(f,"layout.width_presets: {count} custom presets; maximum {MAX_CUSTOM_WIDTH_PRESETS}"),
            Self::InvalidName(name)=>write!(f,"layout width preset {name:?}: expected 1..{MAX_WIDTH_PRESET_NAME_BYTES} ASCII lowercase letters/digits, with _ or - allowed after the first character"),
            Self::ReservedName(name)=>write!(f,"layout.width_presets.{name}: cannot redefine a built-in width"),
            Self::DuplicateName(name)=>write!(f,"layout.width_presets: duplicate name {name:?}"),
            Self::UnknownPreset{location,name}=>write!(f,"{location}: unknown width preset {name:?}"),
            Self::InvalidGap{location,value}=>write!(f,"{location}: {value}; expected 0..96"),
            Self::InvalidWidth{location,value}=>write!(f,"{location}: {value}; expected 10..100"),
            Self::ConflictingWidth{index}=>write!(f,"layout.monitors[{index}]: specify default_width_percent or default_width_preset, not both"),
            Self::Monitor(e)=>write!(f,"layout monitor selector/topology: {}",e.to_string().replace("panel.monitors","layout.monitors")),
        }
    }
}
impl std::error::Error for LayoutPrefsError {}

impl From<MonitorPrefsError> for LayoutPrefsError {
    fn from(value:MonitorPrefsError)->Self { Self::Monitor(value) }
}

fn validate_name(name:&str)->Result<(),LayoutPrefsError>{
    let bytes=name.as_bytes();
    if bytes.len()>MAX_WIDTH_PRESET_NAME_BYTES
        || !bytes.first().is_some_and(|b|b.is_ascii_lowercase()||b.is_ascii_digit())
        || !bytes.iter().skip(1).all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||matches!(*b,b'_'|b'-'))
    {
        return Err(LayoutPrefsError::InvalidName(name.into()));
    }
    Ok(())
}
fn validate_gap(value:i32,location:&str)->Result<(),LayoutPrefsError>{
    if !(0..=96).contains(&value){
        return Err(LayoutPrefsError::InvalidGap{location:location.into(),value});
    }
    Ok(())
}
fn validate_width(value:u8,location:&str)->Result<(),LayoutPrefsError>{
    if !(10..=100).contains(&value){
        return Err(LayoutPrefsError::InvalidWidth{location:location.into(),value});
    }
    Ok(())
}

struct Prepared {
    widths:BTreeMap<String,u8>,
    global:EffectiveLayout,
    matcher:MonitorPrefs,
}
fn named_width(widths:&BTreeMap<String,u8>,name:&str,location:&str)
    ->Result<u8,LayoutPrefsError>
{
    validate_name(name)?;
    widths.get(name).copied().ok_or_else(||LayoutPrefsError::UnknownPreset{
        location:location.into(),name:name.into()
    })
}

impl LayoutPrefs {
    fn prepare(&self,base:&LayoutConfig)->Result<Prepared,LayoutPrefsError>{
        validate_gap(base.gap_px,"layout.gap_px")?;
        validate_width(base.default_width_percent,"layout.default_width_percent")?;
        if self.width_presets.len()>MAX_CUSTOM_WIDTH_PRESETS{
            return Err(LayoutPrefsError::TooManyPresets{count:self.width_presets.len()});
        }
        let mut widths:BTreeMap<String,u8>=BUILTIN_WIDTH_PRESETS.iter()
            .map(|(name,value)|((*name).to_owned(),*value)).collect();
        for (index,preset) in self.width_presets.iter().enumerate(){
            validate_name(&preset.name)?;
            if BUILTIN_WIDTH_PRESETS.iter().any(|(name,_)|*name==preset.name.as_str()){
                return Err(LayoutPrefsError::ReservedName(preset.name.clone()));
            }
            validate_width(preset.width_percent,&format!("layout.width_presets[{index}].width_percent"))?;
            if widths.insert(preset.name.clone(),preset.width_percent).is_some(){
                return Err(LayoutPrefsError::DuplicateName(preset.name.clone()));
            }
        }
        let default_width_percent=match self.default_width_preset.as_deref(){
            Some(name)=>named_width(&widths,name,"layout.default_width_preset")?,
            None=>base.default_width_percent,
        };
        let global=EffectiveLayout{
            gap_px:base.gap_px,default_width_percent,
            width_preset:self.default_width_preset.clone(),
            prevent_minimize:base.prevent_minimize,
        };

        // Reuse the panel selector validator/normalizer exactly, without any
        // panel behavior, height requests, coordinates or runtime mutations.
        // This decoupled model can later share a lower-level selector module
        // if needed, rather than maintaining a second implementation.
        if self.monitors.len()>MAX_MONITOR_RULES{
            return Err(MonitorPrefsError::TooManyRules{count:self.monitors.len()}.into());
        }
        let matcher=MonitorPrefs{
            scope:PanelScope::All,
            monitors:self.monitors.iter().map(|rule|MonitorRule{
                selector:rule.selector.clone(),enabled:None,edge:None,height_px:None,
            }).collect(),
        };
        matcher.validate(&PanelConfig::default())?;
        for (index,rule) in self.monitors.iter().enumerate(){
            if let Some(gap)=rule.gap_px{
                validate_gap(gap,&format!("layout.monitors[{index}].gap_px"))?;
            }
            if rule.default_width_percent.is_some() && rule.default_width_preset.is_some(){
                return Err(LayoutPrefsError::ConflictingWidth{index});
            }
            if let Some(width)=rule.default_width_percent{
                validate_width(width,&format!("layout.monitors[{index}].default_width_percent"))?;
            }
            if let Some(name)=rule.default_width_preset.as_deref(){
                named_width(&widths,name,&format!("layout.monitors[{index}].default_width_preset"))?;
            }
        }
        Ok(Prepared{widths,global,matcher})
    }

    /// Offline validation, including disconnected rules and inactive presets.
    pub fn validate(&self,base:&LayoutConfig)->Result<(),LayoutPrefsError>{
        self.prepare(base).map(|_|())
    }

    /// The legacy/global layout is computable without an attached display.
    pub fn resolve_global(&self,base:&LayoutConfig)->Result<EffectiveLayout,LayoutPrefsError>{
        Ok(self.prepare(base)?.global)
    }

    /// Resolve logical preferences for all observed monitors. Device > primary
    /// > global, independently per field. Identity ambiguity never assigns a
    /// device-specific rule to an arbitrary output. No action to change an
    /// existing window/column is implied by this configuration preview.
    pub fn resolve(
        &self,base:&LayoutConfig,observations:&[MonitorObservation],
    )->Result<ResolvedLayouts,LayoutPrefsError>{
        let prepared=self.prepare(base)?;
        let matched=prepared.matcher.resolve(&PanelConfig::default(),observations)?;
        let mut monitors=Vec::with_capacity(matched.panels.len());
        for monitor in matched.panels{
            let mut effective=prepared.global.clone();
            // Always apply the dynamic primary rule first, then the exact
            // device rule, independent of user table ordering.
            for primary_pass in [true,false]{
                for (index,(rule,status)) in self.monitors.iter().zip(&matched.rule_status).enumerate(){
                    if (rule.selector=="primary")!=primary_pass ||
                        *status!=(RuleStatus::Matched{runtime_id:monitor.runtime_id})
                    {
                        continue;
                    }
                    apply_rule(rule,&prepared.widths,index,&mut effective)?;
                }
            }
            monitors.push(EffectiveMonitorLayout{
                runtime_id:monitor.runtime_id,stable_path:monitor.stable_path,
                primary:monitor.primary,dpi:monitor.dpi,layout:effective,
            });
        }
        Ok(ResolvedLayouts{
            global:prepared.global,monitors,rule_status:matched.rule_status,
        })
    }
}

fn apply_rule(
    rule:&MonitorLayoutRule,widths:&BTreeMap<String,u8>,index:usize,target:&mut EffectiveLayout,
)->Result<(),LayoutPrefsError>{
    if let Some(gap)=rule.gap_px{
        target.gap_px=gap;
    }
    if let Some(width)=rule.default_width_percent{
        target.default_width_percent=width;
        target.width_preset=None;
    }else if let Some(name)=rule.default_width_preset.as_deref(){
        target.default_width_percent=named_width(widths,name,&format!("layout.monitors[{index}].default_width_preset"))?;
        target.width_preset=Some(name.to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    fn preset(name:&str,width:u8)->NamedWidthPreset{
        NamedWidthPreset{name:name.into(),width_percent:width}
    }
    fn rule(selector:&str)->MonitorLayoutRule{
        MonitorLayoutRule{selector:selector.into(),gap_px:None,default_width_percent:None,default_width_preset:None}
    }
    fn monitor(id:u64,path:Option<&str>,primary:bool,dpi:u32)->MonitorObservation{
        MonitorObservation{runtime_id:id,stable_path:path.map(str::to_owned),primary,dpi}
    }
    fn by_id(r:&ResolvedLayouts,id:u64)->&EffectiveMonitorLayout{
        r.monitors.iter().find(|m|m.runtime_id==id).unwrap()
    }

    #[test]
    fn exact_old_default_and_numeric_layout_remain_unchanged(){
        let prefs=LayoutPrefs::default();
        let base=LayoutConfig::default();
        let effective=prefs.resolve_global(&base).unwrap();
        assert_eq!(effective.gap_px,8);
        assert_eq!(effective.default_width_percent,48);
        assert_eq!(effective.width_preset,None);
        assert!(effective.prevent_minimize);
        assert!(matches!(prefs.resolve(&base,&[]),Err(LayoutPrefsError::Monitor(MonitorPrefsError::EmptyTopology))));
        let custom=LayoutConfig{gap_px:13,default_width_percent:57,prevent_minimize:false,..LayoutConfig::default()};
        let r=prefs.resolve(&custom,&[monitor(6,Some("fixture"),true,192)]).unwrap();
        assert_eq!(r.global,EffectiveLayout{gap_px:13,default_width_percent:57,width_preset:None,prevent_minimize:false});
        assert_eq!(r.monitors[0].layout,r.global);
        assert_eq!(r.monitors[0].dpi,192); // gap stays in DIPs, not 26 px
    }

    #[test]
    fn builtin_and_custom_named_widths_are_explicit_opt_in(){
        let base=LayoutConfig{default_width_percent:55,..LayoutConfig::default()};
        for (name,width) in BUILTIN_WIDTH_PRESETS{
            let prefs=LayoutPrefs{default_width_preset:Some(name.into()),..LayoutPrefs::default()};
            let r=prefs.resolve_global(&base).unwrap();
            assert_eq!(r.default_width_percent,width);
            assert_eq!(r.width_preset.as_deref(),Some(name));
            assert_eq!(r.gap_px,base.gap_px);
        }
        let prefs=LayoutPrefs{width_presets:vec![preset("coding",62),preset("notes",39)],
            default_width_preset:Some("coding".into()),monitors:vec![]};
        let copy=prefs.clone();
        let r=prefs.resolve_global(&base).unwrap();
        assert_eq!(r.default_width_percent,62);
        assert_eq!(r.width_preset.as_deref(),Some("coding"));
        assert_eq!(prefs,copy);
    }

    #[test]
    fn monitor_field_precedence_and_mixed_dpi_preserve_logical_sizes(){
        let prefs=LayoutPrefs{
            default_width_preset:Some("half".into()),
            width_presets:vec![preset("coding",61)],
            // device appears before primary to verify field precedence is
            // structural, not order-dependent.
            monitors:vec![
                MonitorLayoutRule{gap_px:Some(4),..rule("device:PRIMARY-a")},
                MonitorLayoutRule{gap_px:Some(12),default_width_preset:Some("coding".into()),..rule("primary")},
                MonitorLayoutRule{default_width_percent:Some(72),..rule("device:SECONDARY-b")},
            ],
        };
        let observations=[
            monitor(20,Some("secondary-B"),false,144),
            monitor(3,Some("primary-A"),true,96),
        ];
        let base=LayoutConfig::default();
        let r=prefs.resolve(&base,&observations).unwrap();
        assert_eq!(r.monitors.iter().map(|m|m.runtime_id).collect::<Vec<_>>(),vec![3,20]);
        assert_eq!((by_id(&r,3).layout.gap_px,by_id(&r,3).layout.default_width_percent),(4,61));
        assert_eq!(by_id(&r,3).layout.width_preset.as_deref(),Some("coding"));
        assert_eq!((by_id(&r,20).layout.gap_px,by_id(&r,20).layout.default_width_percent),(8,72));
        assert_eq!(by_id(&r,20).layout.width_preset,None);
        assert_eq!(by_id(&r,20).dpi,144);
        assert_eq!(r.rule_status,vec![RuleStatus::Matched{runtime_id:3},RuleStatus::Matched{runtime_id:3},RuleStatus::Matched{runtime_id:20}]);
        let mut reversed=observations.clone();reversed.reverse();
        assert_eq!(prefs.resolve(&base,&reversed).unwrap(),r);
    }

    #[test]
    fn disconnected_monitor_rule_never_retargets_and_primary_is_dynamic(){
        let prefs=LayoutPrefs{monitors:vec![
            MonitorLayoutRule{gap_px:Some(3),..rule("primary")},
            MonitorLayoutRule{default_width_preset:Some("wide".into()),..rule(r"device:\\?\DISPLAY#ABC#XYZ#{GUID}")},
        ],..LayoutPrefs::default()};
        let base=LayoutConfig::default();
        let before=[monitor(1,Some("fixture-one"),true,96),monitor(2,Some("fixture-two"),false,120)];
        let r=prefs.resolve(&base,&before).unwrap();
        assert_eq!(r.rule_status,vec![RuleStatus::Matched{runtime_id:1},RuleStatus::Disconnected]);
        assert_eq!(by_id(&r,1).layout.gap_px,3);
        assert_eq!(by_id(&r,2).layout.default_width_percent,48);
        let after=[monitor(1,Some("fixture-one"),false,96),
            monitor(95,Some(r"\\?\display#abc#xyz#{guid}"),true,144)];
        let r=prefs.resolve(&base,&after).unwrap();
        assert_eq!(r.rule_status,vec![RuleStatus::Matched{runtime_id:95},RuleStatus::Matched{runtime_id:95}]);
        assert_eq!(by_id(&r,1).layout.gap_px,8);
        assert_eq!((by_id(&r,95).layout.gap_px,by_id(&r,95).layout.default_width_percent),(3,64));
    }

    #[test]
    fn ambiguous_device_path_uses_only_global_and_primary(){
        let prefs=LayoutPrefs{monitors:vec![
            MonitorLayoutRule{gap_px:Some(0),default_width_percent:Some(100),..rule("device:duplicate")},
            MonitorLayoutRule{gap_px:Some(9),..rule("primary")},
        ],..LayoutPrefs::default()};
        let obs=[monitor(1,Some("DUPLICATE"),true,96),monitor(2,Some("duplicate"),false,192)];
        let r=prefs.resolve(&LayoutConfig::default(),&obs).unwrap();
        assert_eq!(r.rule_status,vec![RuleStatus::Ambiguous,RuleStatus::Matched{runtime_id:1}]);
        assert_eq!(by_id(&r,1).layout.gap_px,9);
        assert_eq!(by_id(&r,2).layout.gap_px,8);
        assert!(r.monitors.iter().all(|m|m.layout.default_width_percent==48));
    }

    #[test]
    fn names_widths_counts_and_missing_presets_fail_even_inactive(){
        let base=LayoutConfig::default();
        for name in ["","UPPER","a/b"," two","-start","ё","a\u{0}"]{
            let p=LayoutPrefs{width_presets:vec![preset(name,50)],..LayoutPrefs::default()};
            assert!(matches!(p.validate(&base),Err(LayoutPrefsError::InvalidName(_))),"{name:?}");
        }
        let p=LayoutPrefs{width_presets:vec![preset("half",50)],..LayoutPrefs::default()};
        assert!(matches!(p.validate(&base),Err(LayoutPrefsError::ReservedName(_))));
        let p=LayoutPrefs{width_presets:vec![preset("same",30),preset("same",60)],..LayoutPrefs::default()};
        assert_eq!(p.validate(&base),Err(LayoutPrefsError::DuplicateName("same".into())));
        for width in [0,9,101,255]{
            let p=LayoutPrefs{width_presets:vec![preset("inactive",width)],..LayoutPrefs::default()};
            assert!(matches!(p.validate(&base),Err(LayoutPrefsError::InvalidWidth{value,..}) if value==width));
        }
        let mut p=LayoutPrefs{width_presets:(0..MAX_CUSTOM_WIDTH_PRESETS).map(|n|preset(&format!("custom-{n}"),100)).collect(),
            default_width_preset:Some("custom-0".into()),monitors:vec![]};
        assert_eq!(p.resolve_global(&base).unwrap().default_width_percent,100);
        p.width_presets.push(preset("overflow",25));
        assert_eq!(p.validate(&base),Err(LayoutPrefsError::TooManyPresets{count:MAX_CUSTOM_WIDTH_PRESETS+1}));
        let missing=LayoutPrefs{default_width_preset:Some("missing".into()),..LayoutPrefs::default()};
        assert!(matches!(missing.validate(&base),Err(LayoutPrefsError::UnknownPreset{..})));
    }

    #[test]
    fn monitor_validation_reuses_panel_selector_contract_and_width_conflicts(){
        let base=LayoutConfig::default();
        for invalid in ["DISPLAY2","device:DISPLAY2","device:0x1234","device:42","device:foo*",""]{
            let p=LayoutPrefs{monitors:vec![rule(invalid)],..LayoutPrefs::default()};
            assert!(matches!(p.validate(&base),Err(LayoutPrefsError::Monitor(_))),"{invalid:?}");
        }
        let p=LayoutPrefs{monitors:vec![rule("device:CCD-X"),rule("device:ccd-x")],..LayoutPrefs::default()};
        assert!(matches!(p.validate(&base),Err(LayoutPrefsError::Monitor(MonitorPrefsError::DuplicateSelector{..}))));
        let p=LayoutPrefs{monitors:vec![MonitorLayoutRule{default_width_percent:Some(40),default_width_preset:Some("wide".into()),..rule("primary")}],..LayoutPrefs::default()};
        assert_eq!(p.validate(&base),Err(LayoutPrefsError::ConflictingWidth{index:0}));
        for gap in [-1,97]{
            let p=LayoutPrefs{monitors:vec![MonitorLayoutRule{gap_px:Some(gap),..rule("device:disconnected")}],..LayoutPrefs::default()};
            assert!(matches!(p.validate(&base),Err(LayoutPrefsError::InvalidGap{value,..}) if value==gap));
        }
        let p=LayoutPrefs{monitors:vec![MonitorLayoutRule{default_width_preset:Some("missing".into()),..rule("device:disconnected")}],..LayoutPrefs::default()};
        assert!(matches!(p.validate(&base),Err(LayoutPrefsError::UnknownPreset{..})));
        assert!(LayoutPrefs::default().validate(&LayoutConfig{gap_px:-1,..base.clone()}).is_err());
        assert!(LayoutPrefs::default().validate(&LayoutConfig{default_width_percent:9,..base}).is_err());
    }

    #[test]
    fn strict_raw_optional_toml_and_bounds(){
        let parsed:LayoutPrefs=toml::from_str(r#"
default_width_preset="coding"
[[width_presets]]
name="coding"
width_percent=63
[[monitors]]
selector="primary"
gap_px=0
default_width_percent=10
"#).unwrap();
        let r=parsed.resolve(&LayoutConfig::default(),&[monitor(1,Some("fixture"),true,120)]).unwrap();
        assert_eq!(r.global.default_width_percent,63);
        assert_eq!(r.monitors[0].layout.default_width_percent,10);
        assert_eq!(r.monitors[0].layout.gap_px,0);
        for bad in ["unknown=true","[[width_presets]]\nname='x'","[[width_presets]]\nname='x'\nwidth_percent=-1",
            "[[monitors]]\nselector='primary'\ncommand='calc'","[[monitors]]\ngap_px=4"]
        {
            assert!(toml::from_str::<LayoutPrefs>(bad).is_err(),"{bad}");
        }
        let duplicate:LayoutPrefs=toml::from_str("[[width_presets]]\nname='x'\nwidth_percent=20\n[[width_presets]]\nname='x'\nwidth_percent=30").unwrap();
        assert!(matches!(duplicate.validate(&LayoutConfig::default()),Err(LayoutPrefsError::DuplicateName(_))));
    }
}
