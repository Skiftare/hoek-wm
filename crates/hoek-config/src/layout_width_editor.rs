//! Future 2.x explicit named-width selection editor, not a GUI or runtime
//! command. Integrate only with the manager's effective layout consumption.
//! Existing numeric baseline, custom preset definitions, per-monitor rules,
//! other settings and their comments are kept. No live layout/OS mutation.
use super::{error, formatted, set_value, SettingsEditor};
use crate::{
    Config, ConfigError, EffectiveLayout, LayoutConfig, ResolvedLayouts,
    layout_presets::BUILTIN_WIDTH_PRESETS,
    monitor_prefs::MonitorObservation,
};
use std::path::{Path,PathBuf};
use toml_edit::DocumentMut;

#[derive(Debug,Clone,PartialEq,Eq)]
pub enum LayoutWidthSelection {
    /// Remove only the named selection leaf; the stored legacy numeric
    /// default_width_percent (and gap/prevent_minimize) is already present.
    NumericBaseline,
    Preset(String),
}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct LayoutWidthOption {
    pub name:String,
    pub width_percent:u8,
    pub builtin:bool,
}

/// Private candidate bytes bound to one exact snapshot. Display the effective
/// before/after values and explicit selection before applying. This does not
/// prove an actual monitor/placement is available.
pub struct LayoutWidthPreview {
    path:PathBuf,
    original:Option<Vec<u8>>,
    candidate:Vec<u8>,
    config:Config,
    old_layout:LayoutConfig,
    before:EffectiveLayout,
    after:EffectiveLayout,
    selection:LayoutWidthSelection,
    changed:bool,
}
impl LayoutWidthPreview {
    pub fn before(&self)->&EffectiveLayout{&self.before}
    pub fn after(&self)->&EffectiveLayout{&self.after}
    pub fn selection(&self)->&LayoutWidthSelection{&self.selection}
    pub fn changed(&self)->bool{self.changed}
    /// Pure configuration resolution for supplied observations. The manager
    /// additionally requires verified live identity/geometry; this preview
    /// never grants permission to apply a window operation.
    pub fn resolve_monitors(&self,observations:&[MonitorObservation])
        ->Result<(ResolvedLayouts,ResolvedLayouts),ConfigError>
    {
        Ok((self.old_layout.resolve_monitors(observations)?,
            self.config.layout.resolve_monitors(observations)?))
    }
}

pub struct LayoutWidthEditor {
    inner:SettingsEditor,
}
impl LayoutWidthEditor {
    pub fn open(path:Option<&Path>)->Result<Self,ConfigError>{
        Ok(Self{inner:SettingsEditor::open(path)?})
    }
    pub fn path(&self)->&Path{self.inner.path()}
    pub fn numeric_baseline(&self)->u8{self.inner.config.layout.default_width_percent}
    pub fn selection(&self)->LayoutWidthSelection{
        match self.inner.config.layout.default_width_preset.as_ref(){
            Some(name)=>LayoutWidthSelection::Preset(name.clone()),
            None=>LayoutWidthSelection::NumericBaseline,
        }
    }
    /// Built-ins in declared order, followed by existing valid custom names
    /// in user order. This editor deliberately cannot create or rename a
    /// custom definition or overwrite the legacy numeric baseline.
    pub fn options(&self)->Vec<LayoutWidthOption>{
        let mut out=BUILTIN_WIDTH_PRESETS.iter().map(|(name,percent)|LayoutWidthOption{
            name:(*name).to_owned(),width_percent:*percent,builtin:true,
        }).collect::<Vec<_>>();
        out.extend(self.inner.config.layout.width_presets.iter().map(|p|LayoutWidthOption{
            name:p.name.clone(),width_percent:p.width_percent,builtin:false,
        }));
        out
    }

    /// Prepare one named base selection. No directory creation, file write or
    /// live manager communication on open/preview/no-op.
    pub fn preview(&self,selection:LayoutWidthSelection)->Result<LayoutWidthPreview,ConfigError>{
        let current=&self.inner.config;
        let old_layout=current.layout.clone();
        let before=old_layout.resolve_global()?;
        let mut desired=current.clone();
        desired.layout.default_width_preset=match &selection{
            LayoutWidthSelection::NumericBaseline=>None,
            LayoutWidthSelection::Preset(name)=>Some(name.clone()),
        };
        // Validate the entire configuration, including all inactive named
        // definitions and disconnected monitor rules, before any file edit.
        desired.validate()?;
        let after=desired.layout.resolve_global()?;
        if desired.layout.default_width_preset==old_layout.default_width_preset{
            return Ok(LayoutWidthPreview{
                path:self.inner.path.clone(),original:self.inner.original.clone(),
                candidate:self.inner.original.clone().unwrap_or_default(),config:desired,
                old_layout,before,after,selection,changed:false,
            });
        }
        let source=self.inner.original.as_deref().map(std::str::from_utf8).transpose()
            .map_err(|_|error("Settings editor requires UTF-8 TOML"))?.unwrap_or("");
        let had_bom=source.starts_with('\u{feff}');
        let mut doc:DocumentMut=source.trim_start_matches('\u{feff}').parse()
            .map_err(|e|error(format!("Cannot edit TOML: {e}")))?;
        match &selection{
            LayoutWidthSelection::Preset(name)=>{
                set_value(&mut doc,&["layout"],"default_width_preset",name.as_str().into())?;
            }
            LayoutWidthSelection::NumericBaseline=>{
                // Explicit Reset removes only this leaf (including a comment
                // attached directly to that leaf), not other layout comments.
                if let Some(item)=doc.as_table_mut().get_mut("layout"){
                    let table=item.as_table_like_mut().ok_or_else(||error("Cannot edit layout; expected TOML table"))?;
                    if table.get("default_width_preset").is_some_and(|item|item.as_value().is_none()){
                        return Err(error("Cannot reset default_width_preset; expected TOML value"));
                    }
                    table.remove("default_width_preset");
                }
            }
        }
        let text=formatted(&doc,had_bom);
        let updated=Config::from_toml(&text)?;
        if updated!=desired{
            return Err(error("Width selection would change an unrelated configuration value; edit manually"));
        }
        let candidate=text.into_bytes();
        if candidate.len() as u64>super::MAX_CONFIG_BYTES{
            return Err(error("Edited configuration exceeds the 1 MiB settings limit"));
        }
        Ok(LayoutWidthPreview{
            path:self.inner.path.clone(),original:self.inner.original.clone(),candidate,config:updated,
            old_layout,before,after,selection,changed:true,
        })
    }

    /// Explicit Apply after presenting the preview, for NEXT activation.
    /// No running manager, monitor or window is contacted by this helper.
    pub fn apply(&mut self,preview:LayoutWidthPreview)->Result<(),ConfigError>{
        if preview.path!=self.inner.path || preview.original!=self.inner.original{
            return Err(error("Width preview belongs to a different or stale settings snapshot; reopen and preview again"));
        }
        self.inner.ensure_unchanged()?;
        if !preview.changed{return Ok(());}
        self.inner.commit_validated_bytes(preview.candidate,preview.config)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::fs;
    fn fixture(text:&str)->(tempfile::TempDir,PathBuf){
        let dir=tempfile::tempdir().unwrap();
        let p=dir.path().join("config.toml");
        fs::write(&p,text).unwrap();
        (dir,p)
    }
    #[test]
    fn named_preview_and_apply_preserve_numeric_baseline_custom_rules_and_comments(){
        let source="\u{feff}# saved layout\n[layout]\ngap_px=13 # numeric baseline\ndefault_width_percent=57\n[[layout.width_presets]]\nname='coding'\nwidth_percent=64 # own preset\n[[layout.monitors]]\nselector='primary'\ngap_px=4 # laptop\n[[layout.monitors]]\nselector='device:fixture-secondary'\ndefault_width_percent=72 # PC\n[theme]\npreset='paper'\n[hotkeys.bindings]\ngrow='Mod+F10' # custom key\n";
        let (_d,p)=fixture(source);
        let mut editor=LayoutWidthEditor::open(Some(&p)).unwrap();
        assert_eq!(editor.numeric_baseline(),57);
        assert_eq!(editor.selection(),LayoutWidthSelection::NumericBaseline);
        let options=editor.options();
        assert_eq!(options.len(),5);
        assert_eq!(options.last().unwrap(),&LayoutWidthOption{name:"coding".into(),width_percent:64,builtin:false});
        let preview=editor.preview(LayoutWidthSelection::Preset("coding".into())).unwrap();
        assert!(preview.changed());
        assert_eq!(preview.before().default_width_percent,57);
        assert_eq!(preview.after().default_width_percent,64);
        assert_eq!(preview.after().gap_px,13);
        let observed=[
            MonitorObservation{runtime_id:1,stable_path:Some("fixture-primary".into()),primary:true,dpi:96},
            MonitorObservation{runtime_id:2,stable_path:Some("fixture-secondary".into()),primary:false,dpi:144},
        ];
        let (before,after)=preview.resolve_monitors(&observed).unwrap();
        assert_eq!(before.monitors[0].layout.default_width_percent,57);
        assert_eq!(after.monitors[0].layout.default_width_percent,64);
        assert_eq!(after.monitors[0].layout.gap_px,4);
        assert_eq!(before.monitors[1].layout,after.monitors[1].layout); // explicit width override wins
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
        editor.apply(preview).unwrap();
        let saved=fs::read_to_string(&p).unwrap();
        assert!(saved.starts_with('\u{feff}'));
        for kept in ["# saved layout","gap_px=13 # numeric baseline","default_width_percent=57",
            "width_percent=64 # own preset","gap_px=4 # laptop","default_width_percent=72 # PC",
            "preset='paper'","grow='Mod+F10' # custom key"]
        {assert!(saved.contains(kept),"missing {kept}");}
        let c=Config::from_toml(&saved).unwrap();
        assert_eq!(c.layout.default_width_percent,57);
        assert_eq!(c.layout.default_width_preset.as_deref(),Some("coding"));
        assert_eq!(c.layout.resolve_global().unwrap().default_width_percent,64);
    }

    #[test]
    fn reset_restores_exact_numeric_baseline_and_leaves_other_comments(){
        let source="# explicit width\n[layout]\ndefault_width_percent=58 # keep this\ndefault_width_preset='wide' # selected\n[[layout.width_presets]]\nname='coding'\nwidth_percent=62 # keep preset\n";
        let (_d,p)=fixture(source);
        let mut editor=LayoutWidthEditor::open(Some(&p)).unwrap();
        let preview=editor.preview(LayoutWidthSelection::NumericBaseline).unwrap();
        assert_eq!(preview.before().default_width_percent,64);
        assert_eq!(preview.after().default_width_percent,58);
        editor.apply(preview).unwrap();
        let saved=fs::read_to_string(&p).unwrap();
        assert!(saved.contains("# explicit width"));
        assert!(saved.contains("default_width_percent=58 # keep this"));
        assert!(saved.contains("width_percent=62 # keep preset"));
        assert!(!saved.contains("default_width_preset"));
        assert_eq!(editor.selection(),LayoutWidthSelection::NumericBaseline);
    }

    #[test]
    fn invalid_selection_noop_and_competing_edits_never_write(){
        let source="# old config\n[layout]\ndefault_width_percent=48\n";
        let (_d,p)=fixture(source);
        let mut editor=LayoutWidthEditor::open(Some(&p)).unwrap();
        let none=editor.preview(LayoutWidthSelection::NumericBaseline).unwrap();
        assert!(!none.changed());
        editor.apply(none).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
        for name in ["","unknown","UPPER","a/b"]{
            assert!(editor.preview(LayoutWidthSelection::Preset(name.into())).is_err());
            assert_eq!(fs::read_to_string(&p).unwrap(),source);
        }
        // Explicit named choice is meaningful even if width is currently
        // identical to the numeric baseline; preserve the user's selection.
        let preview=editor.preview(LayoutWidthSelection::Preset("half".into())).unwrap();
        assert!(preview.changed());
        assert_eq!(preview.before().default_width_percent,preview.after().default_width_percent);
        fs::write(&p,"# changed by another editor\n").unwrap();
        assert!(editor.apply(preview).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(),"# changed by another editor\n");
    }

    #[test]
    fn absent_default_selection_reset_is_read_only_and_wrong_snapshot_is_rejected(){
        let d=tempfile::tempdir().unwrap();
        let p=d.path().join("nested").join("config.toml");
        let mut editor=LayoutWidthEditor{inner:SettingsEditor{path:p.clone(),original:None,config:Config::default()}};
        let reset=editor.preview(LayoutWidthSelection::NumericBaseline).unwrap();
        assert!(!reset.changed());
        editor.apply(reset).unwrap();
        assert!(!p.parent().unwrap().exists());
        let (_other,q)=fixture("");
        let other=LayoutWidthEditor::open(Some(&q)).unwrap();
        let wrong=other.preview(LayoutWidthSelection::Preset("wide".into())).unwrap();
        assert!(editor.apply(wrong).is_err());
        assert!(!p.exists());
        assert_eq!(fs::read_to_string(&q).unwrap(),"");
        let valid=editor.preview(LayoutWidthSelection::Preset("wide".into())).unwrap();
        editor.apply(valid).unwrap();
        assert_eq!(Config::from_toml(&fs::read_to_string(&p).unwrap()).unwrap().layout.resolve_global().unwrap().default_width_percent,64);
    }
}
