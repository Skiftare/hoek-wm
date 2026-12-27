//! Future 0.2.3 typed hotkey editor. Integrate as a child of settings_editor
//! (#[path = "hotkey_editor.rs"] mod hotkey_editor;), so it reuses the same
//! bounded snapshot, permission checks, TOML leaf editing and Config parser.
//! No global keyboard capture, registration, hooks, live session changes or
//! automatic Apply. A preview is tied to one unchanged file snapshot.
use super::{error, formatted, io_error, set_value, SettingsEditor, MAX_CONFIG_BYTES};
use crate::{
    default_bindings, logical_defaults, parse_chord, parse_modifiers,
    Binding, Config, ConfigError, KeyboardProfile, MOD_HOEK,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, TableLike};

const MAX_CHORD_BYTES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyEdit {
    /// An explicit nonempty chord. Use Disable to deliberately clear an
    /// optional action, or Reset to remove its override.
    Set { action: String, chord: String },
    Disable { action: String },
    Reset { action: String },
}
impl HotkeyEdit {
    fn action(&self) -> &str {
        match self {
            Self::Set { action, .. } | Self::Disable { action } | Self::Reset { action } => action,
        }
    }
}

/// Stored text and effective parsed binding are separate: an old exact stock
/// table may have been migrated in memory or interpreted as logical defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyRow {
    pub action: String,
    pub stored_override: Option<String>,
    pub effective: Option<Binding>,
    pub effective_text: Option<String>,
    pub protected_native: bool,
}

/// A candidate prepared against a byte-exact snapshot. Private candidate
/// bytes/config prevent a caller from replacing validated content. A GUI
/// should display before/after and materialized_actions before explicit Apply.
pub struct HotkeyPreview {
    path: PathBuf,
    original: Option<Vec<u8>>,
    candidate: Vec<u8>,
    config: Config,
    action: String,
    before: Option<Binding>,
    after: Option<Binding>,
    materialized_actions: Vec<String>,
    changed: bool,
}
impl HotkeyPreview {
    pub fn action(&self) -> &str { &self.action }
    pub fn before(&self) -> Option<&Binding> { self.before.as_ref() }
    pub fn after(&self) -> Option<&Binding> { self.after.as_ref() }
    pub fn changed(&self) -> bool { self.changed }
    /// Exact old stock overrides that must be materialized to keep every
    /// unrelated effective action unchanged. This is a visible migration
    /// preview, not a change to those actions' effective chords.
    pub fn materialized_actions(&self) -> &[String] { &self.materialized_actions }
}

pub struct HotkeyEditor {
    inner: SettingsEditor,
}
impl HotkeyEditor {
    pub fn open(path: Option<&Path>) -> Result<Self, ConfigError> {
        Ok(Self { inner: SettingsEditor::open(path)? })
    }
    pub fn path(&self) -> &Path { self.inner.path() }
    pub fn profile(&self) -> KeyboardProfile { self.inner.config.hotkeys.profile }
    pub fn modifier(&self) -> &str { &self.inner.config.hotkeys.modifier }

    fn source(&self) -> Result<&str,ConfigError> {
        self.inner.original.as_deref().map(std::str::from_utf8).transpose()
            .map_err(|_| error("Hotkey editor requires UTF-8 TOML"))
            .map(|s|s.unwrap_or(""))
    }

    fn raw_config(&self) -> Result<Config,ConfigError> {
        // Deserialize raw overrides without the explicit read-time hotkey
        // migration. Theme resolution and strict schema parsing still apply.
        toml::from_str(self.source()?.trim_start_matches('\u{feff}'))
            .map_err(|e|error(format!("Cannot inspect raw hotkeys: {e}")))
    }

    pub fn rows(&self) -> Result<Vec<HotkeyRow>,ConfigError> {
        let raw=self.raw_config()?;
        let effective=by_action(&self.inner.config)?;
        Ok(default_bindings().keys().map(|action|{
            let binding=effective.get(action).cloned();
            HotkeyRow {
                action:action.clone(),
                stored_override:raw.hotkeys.bindings.get(action).cloned(),
                effective_text:binding.as_ref().map(display_binding),
                protected_native:binding.as_ref().is_some_and(protected_native),
                effective:binding,
            }
        }).collect())
    }

    /// Prepare one action edit with no filesystem mutation. Known exact old
    /// stock/migrated tables may be materialized so editing just one key does
    /// not unexpectedly revert the other logical or native defaults.
    pub fn preview(&self, edit:HotkeyEdit)->Result<HotkeyPreview,ConfigError>{
        let action=edit.action().to_owned();
        if !default_bindings().contains_key(&action){
            return Err(error(format!("Unknown hotkey action {action:?}")));
        }
        let current=&self.inner.config;
        let modifier=parse_modifiers(&current.hotkeys.modifier)
            .map_err(|e|error(format!("hotkeys.mod: {e}")))?;
        if let HotkeyEdit::Set{chord,..}=&edit{
            if chord.trim().is_empty() || chord.len()>MAX_CHORD_BYTES
                || chord.chars().any(|c|c.is_control())
            {
                return Err(error("Enter a nonempty chord (up to 128 bytes), or use Disable"));
            }
            let (mods,vk)=parse_chord(chord,modifier)
                .map_err(|e|error(format!("hotkeys.bindings.{action}: {e}")))?;
            if protected_native(&Binding{action:action.clone(),modifiers:mods,vk}){
                return Err(error("Native Win+L is protected by Windows; choose another chord"));
            }
        }
        if matches!(&edit,HotkeyEdit::Disable{..}) && action=="quit"{
            return Err(error("The independent quit action cannot be disabled"));
        }

        let source=self.source()?;
        let raw=self.raw_config()?;
        let before=by_action(current)?;
        // An explicitly requested no-op should not materialize old stock
        // defaults, create an absent config, or rewrite an unchanged leaf.
        let stored=raw.hotkeys.bindings.get(&action);
        let already=match &edit{
            HotkeyEdit::Reset{..}=>stored.is_none(),
            HotkeyEdit::Disable{..}=>stored.is_some_and(|s|s.trim().is_empty()) && !before.contains_key(&action),
            HotkeyEdit::Set{chord,..}=>stored==Some(chord) &&
                parse_chord(chord,modifier).ok().is_some_and(|(mods,vk)|
                    before.get(&action).is_some_and(|b|(b.modifiers,b.vk)==(mods,vk))),
        };
        if already{
            let effective=before.get(&action).cloned();
            return Ok(HotkeyPreview{
                path:self.inner.path.clone(),original:self.inner.original.clone(),
                candidate:self.inner.original.clone().unwrap_or_default(),config:current.clone(),
                action,before:effective.clone(),after:effective,materialized_actions:Vec::new(),changed:false,
            });
        }
        let had_bom=source.starts_with('\u{feff}');
        let mut doc:DocumentMut=source.trim_start_matches('\u{feff}').parse()
            .map_err(|e|error(format!("Cannot edit TOML: {e}")))?;
        let mut materialized=BTreeSet::new();
        materialize_known_defaults(&mut doc,&raw,current,modifier,&action,&mut materialized)?;

        match edit {
            HotkeyEdit::Set{chord,..}=>set_value(&mut doc,&["hotkeys","bindings"],&action,chord.into())?,
            HotkeyEdit::Disable{..}=>set_value(&mut doc,&["hotkeys","bindings"],&action,"".into())?,
            HotkeyEdit::Reset{..}=>remove_leaf(&mut doc,&["hotkeys","bindings"],&action)?,
        }

        let text=formatted(&doc,had_bom);
        let updated=Config::from_toml(&text)?;
        if updated.hotkeys.profile!=current.hotkeys.profile
            || updated.hotkeys.modifier!=current.hotkeys.modifier
        {
            return Err(error("Hotkey edit would change the keyboard profile or Mod"));
        }
        let mut unrelated=updated.clone();
        unrelated.hotkeys=current.hotkeys.clone();
        if &unrelated!=current {
            return Err(error("Hotkey edit would change unrelated configuration; edit manually"));
        }
        let after=by_action(&updated)?;
        for name in default_bindings().keys(){
            if name!=&action && before.get(name)!=after.get(name){
                return Err(error(format!("Hotkey edit would also change effective action {name:?}; choose another chord or edit that action explicitly first")));
            }
        }
        let quit=after.get("quit").ok_or_else(||error("A native emergency quit chord is required"))?;
        if protected_native(quit){
            return Err(error("Quit cannot use protected native Win+L; edit quit first"));
        }
        if after.get(&action).is_some_and(protected_native){
            return Err(error("Native Win+L is protected by Windows"));
        }
        let candidate=text.into_bytes();
        if candidate.len() as u64>MAX_CONFIG_BYTES{
            return Err(error("Edited configuration exceeds the 1 MiB settings limit"));
        }
        let changed=match &self.inner.original{
            Some(original)=>original!=&candidate,
            None=>!candidate.is_empty(),
        };
        Ok(HotkeyPreview{
            path:self.inner.path.clone(),original:self.inner.original.clone(),candidate,config:updated,
            before:before.get(&action).cloned(),after:after.get(&action).cloned(),
            action,materialized_actions:materialized.into_iter().collect(),changed,
        })
    }

    /// Explicit Apply of a previously displayed preview. Compare against both
    /// the editor snapshot and the current file immediately before rename.
    /// No-op Apply does not create/write the file. The same documented
    /// optimistic/atomic save limitation as SettingsEditor applies: an
    /// external editor ignoring locks can still race the final rename.
    pub fn apply(&mut self, preview:HotkeyPreview)->Result<(),ConfigError>{
        if preview.path!=self.inner.path || preview.original!=self.inner.original{
            return Err(error("Hotkey preview belongs to a different or stale settings snapshot; reopen and preview again"));
        }
        self.inner.ensure_unchanged()?;
        if !preview.changed { return Ok(()); }

        // Candidate bytes are private, but revalidate before any write.
        let text=std::str::from_utf8(&preview.candidate)
            .map_err(|_|error("Invalid candidate encoding"))?;
        if Config::from_toml(text)?!=preview.config{
            return Err(error("Hotkey preview is no longer valid"));
        }
        let path=&self.inner.path;
        let parent=path.parent().ok_or_else(||error("Configuration has no parent directory"))?;
        fs::create_dir_all(parent).map_err(|e|io_error("cannot create configuration directory",parent,e))?;
        let mut temp=tempfile::Builder::new().prefix(".hoek-config-").tempfile_in(parent)
            .map_err(|e|io_error("cannot stage configuration",parent,e))?;
        if self.inner.original.is_some(){
            let perms=fs::metadata(path).map_err(|e|io_error("cannot check configuration permissions",path,e))?.permissions();
            if perms.readonly(){return Err(error("Configuration is read-only; edit manually"));}
            temp.as_file().set_permissions(perms)
                .map_err(|e|io_error("cannot preserve configuration permissions",path,e))?;
        }
        temp.write_all(&preview.candidate).and_then(|_|temp.as_file().sync_all())
            .map_err(|e|io_error("cannot write configuration",path,e))?;
        self.inner.ensure_unchanged()?;
        if self.inner.original.is_some(){
            temp.persist(path).map_err(|e|io_error("cannot replace configuration",path,e.error))?;
        }else{
            temp.persist_noclobber(path).map_err(|e|io_error("cannot create configuration",path,e.error))?;
        }
        self.inner.original=Some(preview.candidate);
        self.inner.config=preview.config;
        Ok(())
    }
}

fn by_action(config:&Config)->Result<BTreeMap<String,Binding>,ConfigError>{
    Ok(config.bindings()?.into_iter().map(|b|(b.action.clone(),b)).collect())
}

/// Mirror the host's exact protected native chord policy (Win+L and
/// Ctrl+Alt+Delete). Additional-modifier combinations are not claimed
/// available: actual registration remains a host diagnostic.
fn protected_native(binding:&Binding)->bool{
    if binding.is_logical(){return false;}
    let mods=binding.modifiers&0x0f;
    (mods==8 && binding.vk==u32::from(b'L')) || (mods==3 && binding.vk==0x2e)
}

fn display_binding(binding:&Binding)->String{
    let mut parts:Vec<String>=Vec::new();
    if binding.modifiers&MOD_HOEK!=0{parts.push("Hoek".into());}
    if binding.modifiers&8!=0{parts.push("Win".into());}
    if binding.modifiers&2!=0{parts.push("Ctrl".into());}
    if binding.modifiers&1!=0{parts.push("Alt".into());}
    if binding.modifiers&4!=0{parts.push("Shift".into());}
    let vk=binding.vk;
    let key=if (u32::from(b'A')..=u32::from(b'Z')).contains(&vk)
        || (u32::from(b'0')..=u32::from(b'9')).contains(&vk)
    {
        char::from_u32(vk).unwrap_or('?').to_string()
    }else if (0x70..=0x87).contains(&vk){
        format!("F{}",vk-0x70+1)
    }else{
        match vk{
            0x25=>"Left",0x26=>"Up",0x27=>"Right",0x28=>"Down",
            0x0d=>"Enter",0x20=>"Space",9=>"Tab",0x1b=>"Esc",
            0x24=>"Home",0x23=>"End",0x21=>"PageUp",0x22=>"PageDown",
            0xbc=>"Comma",0xbe=>"Period",0xbd=>"Minus",0xbb=>"Equal",
            _=>return format!("{}+VK_{vk:02x}",parts.join("+")),
        }.into()
    };
    parts.push(key);parts.join("+")
}

/// Proof limited to the exact established in-memory stock migration. Any
/// unexpected difference refuses the edit, rather than rewriting the file.
fn known_legacy_change(action:&str,old:Option<&str>,new:&str)->bool{
    matches!((action,old,new),
        ("focus-left",Some("Mod+H"),"Win+Left")
        |("focus-right",Some("Mod+L"),"Win+Right")
        |("focus-up",Some("Mod+K"),"Win+Up")
        |("focus-down",Some("Mod+J"),"Win+Down")
        |("launcher",Some("Mod+Space"),"Win+D"))
        || (1..=9).any(|n|action==format!("workspace-{n}") &&
            old.is_some_and(|s|s==format!("Mod+{n}")) && new==format!("Win+{n}"))
}

fn materialize_known_defaults(
    doc:&mut DocumentMut,raw:&Config,current:&Config,modifier:u32,target:&str,
    changed:&mut BTreeSet<String>,
)->Result<(),ConfigError>{
    let old=&raw.hotkeys.bindings;
    let effective=&current.hotkeys.bindings;
    if raw.hotkeys.profile!=current.hotkeys.profile || raw.hotkeys.modifier!=current.hotkeys.modifier
        || old.len()!=effective.len()
    {
        return Err(error("Unexpected stock migration; edit config manually"));
    }
    for (name,value) in effective{
        if old.get(name)==Some(value){continue;}
        if !known_legacy_change(name,old.get(name).map(String::as_str),value){
            return Err(error("Unexpected stock migration; edit config manually"));
        }
        set_value(doc,&["hotkeys","bindings"],name,value.as_str().into())?;
        if name!=target{changed.insert(name.clone());}
    }

    // Only the complete exact previous stock table is interpreted as
    // built-ins by a logical profile. Once one leaf is changed that special
    // recognition would stop. Materialize its already-effective logical
    // defaults with per-leaf edits to keep all other chords unchanged.
    if current.hotkeys.profile!=KeyboardProfile::Stock
        && current.hotkeys.is_exact_stock_table(modifier)
    {
        let mut logical=default_bindings();
        logical_defaults(&mut logical);
        for (name,value) in effective{
            let resolved=logical.get(name).ok_or_else(||error("Unknown stock action"))?;
            if value!=resolved{
                set_value(doc,&["hotkeys","bindings"],name,resolved.as_str().into())?;
                if name!=target{changed.insert(name.clone());}
            }
        }
    }
    Ok(())
}

fn remove_leaf(doc:&mut DocumentMut,sections:&[&str],key:&str)->Result<(),ConfigError>{
    let mut table:&mut dyn TableLike=doc.as_table_mut();
    for section in sections{
        let Some(item)=table.get_mut(section) else{return Ok(());};
        table=item.as_table_like_mut().ok_or_else(||error(format!("Cannot edit {section}; expected TOML table")))?;
    }
    if let Some(item)=table.get(key){
        if item.as_value().is_none(){ return Err(error(format!("Cannot reset {key}; expected TOML value"))); }
    }
    table.remove(key);
    Ok(())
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
    fn set(action:&str,chord:&str)->HotkeyEdit{
        HotkeyEdit::Set{action:action.into(),chord:chord.into()}
    }
    fn reset(action:&str)->HotkeyEdit{HotkeyEdit::Reset{action:action.into()}}
    fn disable(action:&str)->HotkeyEdit{HotkeyEdit::Disable{action:action.into()}}
    fn lookup(config:&Config,action:&str)->Option<Binding>{
        config.bindings().unwrap().into_iter().find(|b|b.action==action)
    }

    #[test]
    fn preview_is_read_only_and_apply_preserves_comments_other_settings(){
        let source="\u{feff}# saved user config\n[theme]\npreset='paper'\n[appearance]\naccent='#123456' # override\n[panel]\nscope='all'\n[[panel.monitors]]\nselector='primary'\nheight_px=41 # advanced\n[launcher]\ntext_scale_percent=150\n[hotkeys.bindings]\ngrow='Mod+F10' # resize\n";
        let (_d,p)=fixture(source);
        let mut editor=HotkeyEditor::open(Some(&p)).unwrap();
        let old=editor.inner.config.clone();
        let rows=editor.rows().unwrap();
        assert_eq!(rows.len(),35);
        assert_eq!(rows.iter().find(|r|r.action=="grow").unwrap().stored_override.as_deref(),Some("Mod+F10"));
        let preview=editor.preview(set("launcher","Ctrl+Shift+Space")).unwrap();
        assert_eq!(preview.action(),"launcher");
        assert!(preview.changed());
        assert_eq!(preview.after().unwrap().modifiers,6);
        assert!(preview.materialized_actions().is_empty());
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
        editor.apply(preview).unwrap();
        let saved=fs::read_to_string(&p).unwrap();
        for keep in ["# saved user config","preset='paper'","accent='#123456' # override",
            "scope='all'","height_px=41 # advanced","text_scale_percent=150","grow='Mod+F10' # resize"]
        {assert!(saved.contains(keep),"missing {keep}");}
        assert!(saved.starts_with('\u{feff}'));
        let mut new=Config::from_toml(&saved).unwrap();
        assert_eq!(lookup(&new,"launcher").unwrap().modifiers,6);
        new.hotkeys=old.hotkeys.clone();
        assert_eq!(new,old);
    }

    #[test]
    fn invalid_actions_chords_and_quit_are_rejected_without_write(){
        let (_d,p)=fixture("# stock\n");
        let editor=HotkeyEditor::open(Some(&p)).unwrap();
        for (action,chord) in [
            ("unknown","Win+Q"),("launcher",""),("launcher","abc"),("launcher","Win+L"),
            ("launcher","Win+Enter"), // duplicate terminal
            ("launcher","Ctrl+Alt+Delete"),("launcher","Hoek+D"), // stock no logical
            ("quit","Win+L"),("quit","Win+Enter"),
        ]{
            assert!(editor.preview(set(action,chord)).is_err(),"{action} {chord}");
        }
        assert!(editor.preview(set("launcher",&"x".repeat(MAX_CHORD_BYTES+1))).is_err());
        assert!(editor.preview(disable("quit")).is_err());
        // Prior triple-Mod focus alternative remains expressible; the host
        // still checks registration, not this parser.
        assert!(editor.preview(set("focus-right","Mod+L")).is_ok());
        assert_eq!(fs::read_to_string(&p).unwrap(),"# stock\n");
        let source="[hotkeys]\nprofile='hoek_mod'\n";
        fs::write(&p,source).unwrap();
        let editor=HotkeyEditor::open(Some(&p)).unwrap();
        assert!(editor.preview(set("quit","Hoek+Q")).is_err());
        assert!(editor.preview(set("quit","Win+Q")).is_err());
        assert!(editor.preview(set("launcher","Ctrl+Alt+Shift+Q")).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
    }

    #[test]
    fn logical_exact_stock_sample_materializes_only_to_preserve_effective_chords(){
        let source=include_str!("../config.example.toml")
            .replace(r#"profile = "stock""#,r#"profile = "hoek_mod""#);
        let (_d,p)=fixture(&source);
        let mut editor=HotkeyEditor::open(Some(&p)).unwrap();
        let before=editor.inner.config.clone();
        let no_op=editor.preview(reset("workspace-9")).unwrap(); // absent from shipped sample
        assert!(!no_op.changed());
        assert!(no_op.materialized_actions().is_empty());
        editor.apply(no_op).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
        let preview=editor.preview(set("launcher","Hoek+Home")).unwrap();
        assert!(!preview.materialized_actions().is_empty());
        assert!(preview.materialized_actions().contains(&"quit".to_owned()));
        assert!(!preview.materialized_actions().contains(&"launcher".to_owned()));
        assert_eq!(fs::read_to_string(&p).unwrap(),source);
        editor.apply(preview).unwrap();
        let after=Config::from_toml(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(after.hotkeys.profile,KeyboardProfile::HoekMod);
        assert_eq!(lookup(&after,"launcher").unwrap().vk,0x24);
        for name in default_bindings().keys().filter(|n|n.as_str()!="launcher"){
            assert_eq!(lookup(&before,name),lookup(&after,name),"{name}");
        }
        assert_eq!(lookup(&after,"quit").unwrap().modifiers,7);
    }

    #[test]
    fn exact_old_native_stock_migration_does_not_regress_other_effective_actions(){
        let source=include_str!("../config.example.toml").lines()
            .filter(|l|!l.starts_with("taskbar_mode =") && !l.starts_with("replace_taskbar ="))
            .collect::<Vec<_>>().join("\n")
            .replace(r#"launcher = "Win+D""#,r#"launcher = "Mod+Space""#)
            .replace(r#"focus-left = "Win+Left""#,r#"focus-left = "Mod+H""#)
            .replace(r#"focus-right = "Win+Right""#,r#"focus-right = "Mod+L""#)
            .replace(r#"focus-up = "Win+Up""#,r#"focus-up = "Mod+K""#)
            .replace(r#"focus-down = "Win+Down""#,r#"focus-down = "Mod+J""#)
            .replace(r#"workspace-1 = "Win+1""#,r#"workspace-1 = "Mod+1""#);
        let (_d,p)=fixture(&source);
        let mut editor=HotkeyEditor::open(Some(&p)).unwrap();
        let before=editor.inner.config.clone();
        let preview=editor.preview(set("grow","Ctrl+Shift+F10")).unwrap();
        assert!(preview.materialized_actions().contains(&"focus-left".to_owned()));
        assert!(preview.materialized_actions().contains(&"launcher".to_owned()));
        editor.apply(preview).unwrap();
        let after=editor.inner.config.clone();
        for name in default_bindings().keys().filter(|n|n.as_str()!="grow"){
            assert_eq!(lookup(&before,name),lookup(&after,name),"{name}");
        }
    }

    #[test]
    fn implicit_win_d_collision_cannot_silently_change_launcher(){
        let (_d,p)=fixture("");
        let editor=HotkeyEditor::open(Some(&p)).unwrap();
        // Existing config parser preserves a legacy custom action claiming
        // Win+D by moving implicit launcher to Mod+Space. A one-action GUI
        // edit must NOT silently change that unrelated effective binding.
        assert!(editor.preview(set("grow","Win+D")).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(),"");
    }

    #[test]
    fn reset_and_disable_are_explicit_and_partial_custom_profile_is_preserved(){
        let source="[hotkeys]\nprofile='hoek_mod'\n[hotkeys.bindings]\nlauncher='Hoek+Home'\ngrow='Ctrl+Shift+F10' # custom resize\n";
        let (_d,p)=fixture(source);
        let mut editor=HotkeyEditor::open(Some(&p)).unwrap();
        let before=editor.inner.config.clone();
        let reset_preview=editor.preview(reset("launcher")).unwrap();
        assert!(reset_preview.materialized_actions().is_empty());
        assert_eq!(reset_preview.after().unwrap().vk,u32::from(b'D'));
        editor.apply(reset_preview).unwrap();
        let disabled=editor.preview(disable("stack-left")).unwrap();
        assert!(disabled.after().is_none());
        editor.apply(disabled).unwrap();
        let saved=fs::read_to_string(&p).unwrap();
        assert!(saved.contains("profile='hoek_mod'"));
        assert!(saved.contains("grow='Ctrl+Shift+F10' # custom resize"));
        assert_eq!(lookup(&editor.inner.config,"grow"),lookup(&before,"grow"));
        assert!(lookup(&editor.inner.config,"stack-left").is_none());
    }

    #[test]
    fn competing_edit_or_wrong_snapshot_never_clobbers(){
        let (_d,p)=fixture("# original\n");
        let mut editor=HotkeyEditor::open(Some(&p)).unwrap();
        let preview=editor.preview(set("grow","Ctrl+Shift+F10")).unwrap();
        fs::write(&p,"# changed by another editor\n").unwrap();
        assert!(editor.apply(preview).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(),"# changed by another editor\n");
        let (_other,q)=fixture("# changed by another editor\n");
        let other=HotkeyEditor::open(Some(&q)).unwrap();
        let wrong=other.preview(set("grow","Ctrl+Shift+F10")).unwrap();
        assert!(editor.apply(wrong).is_err());
        assert_eq!(fs::read_to_string(&q).unwrap(),"# changed by another editor\n");
    }

    #[test]
    fn absent_default_noop_does_not_create_and_concurrent_creator_wins(){
        let d=tempfile::tempdir().unwrap();
        let p=d.path().join("nested").join("config.toml");
        let mut editor=HotkeyEditor{inner:SettingsEditor{path:p.clone(),original:None,config:Config::default()}};
        let no_op=editor.preview(reset("grow")).unwrap();
        assert!(!no_op.changed());
        editor.apply(no_op).unwrap();
        assert!(!p.parent().unwrap().exists());
        let preview=editor.preview(set("grow","Ctrl+Shift+F10")).unwrap();
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p,"# concurrent create").unwrap();
        assert!(editor.apply(preview).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(),"# concurrent create");
    }

    #[test]
    fn existing_protected_quit_is_diagnosed_and_can_be_reset(){
        let (_d,p)=fixture("[hotkeys.bindings]\nquit='Win+L'\n");
        let mut editor=HotkeyEditor::open(Some(&p)).unwrap();
        assert!(editor.rows().unwrap().iter().find(|r|r.action=="quit").unwrap().protected_native);
        assert!(editor.preview(set("grow","Ctrl+Shift+F10")).is_err());
        let preview=editor.preview(reset("quit")).unwrap();
        assert!(!protected_native(preview.after().unwrap()));
        editor.apply(preview).unwrap();
        assert_eq!(lookup(&editor.inner.config,"quit").unwrap().modifiers,11);
    }
}
