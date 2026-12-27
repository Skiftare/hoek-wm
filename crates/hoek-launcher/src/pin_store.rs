//! Future 0.2.2 launcher pin preferences. Only explicit user edits can write.
//! The serialized IDs are opaque preferences, not launch paths: resolution
//! always returns a reference to a fresh, vetted local Start Menu catalog ID.
//! No path read, shortcut parsing or execution is performed by the pure model.
use crate::grid_model::{MenuRoot, ShortcutId};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Component;

const HEADER: &str = "HOEK-PINS\t1";
pub const MAX_PINS: usize = 128;
pub const MAX_BYTES: usize = 512 * 1024;
const MAX_COMPONENTS: usize = 17;
const MAX_COMPONENT_UNITS: usize = 255;
const MAX_ID_UNITS: usize = 1024;
const MAX_CATALOG: usize = 32_768;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PinError {
    Invalid(&'static str),
    TooLarge,
    Duplicate,
    Full,
    NotInCatalog,
    Conflict,
    Storage(String),
}
impl fmt::Display for PinError {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        match self {
            Self::Invalid(s)=>write!(f,"Invalid launcher pins: {s}"),
            Self::TooLarge=>f.write_str("Launcher pin file or shortcut identity exceeds its size limit"),
            Self::Duplicate=>f.write_str("Duplicate launcher pin identity; no preferences changed"),
            Self::Full=>f.write_str("Launcher pin capacity reached"),
            Self::NotInCatalog=>f.write_str("This shortcut is no longer in the local Start Menu catalog"),
            Self::Conflict=>f.write_str("Launcher pins changed since they were opened; reopen before applying"),
            Self::Storage(s)=>f.write_str(s),
        }
    }
}
impl std::error::Error for PinError {}

/// Exact Windows UTF-16 components, not a joined filesystem path. The file
/// format uses canonical lowercase hex code units so even unpaired surrogate
/// names round-trip on Windows without lossy Unicode conversion. Root scope
/// prevents identical relative names under user/common Programs colliding.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PinId {
    root: MenuRoot,
    components: Vec<Vec<u16>>,
}
impl PinId {
    pub fn from_shortcut(shortcut:&ShortcutId)->Result<Self,PinError> {
        let mut components=Vec::new();
        for part in shortcut.relative().components() {
            let Component::Normal(name)=part else{return Err(PinError::Invalid("not a relative shortcut ID"));};
            #[cfg(windows)]
            let units:Vec<u16>={
                use std::os::windows::ffi::OsStrExt;
                name.encode_wide().collect()
            };
            #[cfg(not(windows))]
            let units:Vec<u16>=name.to_str().ok_or(PinError::Invalid("unsupported native filename"))?.encode_utf16().collect();
            components.push(units);
        }
        Self::new(shortcut.root(),components)
    }

    fn new(root:MenuRoot,components:Vec<Vec<u16>>)->Result<Self,PinError> {
        if components.is_empty(){return Err(PinError::Invalid("empty shortcut ID"));}
        if components.len()>MAX_COMPONENTS || components.iter().map(Vec::len).sum::<usize>()>MAX_ID_UNITS {
            return Err(PinError::TooLarge);
        }
        if components.iter().any(|c|c.len()>MAX_COMPONENT_UNITS){return Err(PinError::TooLarge);}
        if components.iter().any(|c|!valid_component(c)){return Err(PinError::Invalid("unsafe shortcut component"));}
        let last=components.last().unwrap();
        if last.len()<=4 || !last[last.len()-4..].iter().copied().zip(b".lnk".iter().copied())
            .all(|(a,b)| ascii_lower(a)==b as u16)
        {return Err(PinError::Invalid("not a .lnk shortcut ID"));}
        Ok(Self{root,components})
    }

    pub fn root(&self)->MenuRoot {self.root}
    /// Display only, including folder scope so stale duplicate names can be
    /// distinguished. Never turn this label into a filesystem path.
    pub fn display_label(&self)->String {
        let scope=match self.root {MenuRoot::User=>"Your apps",MenuRoot::Common=>"All users"};
        let parts:Vec<String>=self.components.iter().map(|c| {
            String::from_utf16_lossy(c).chars().map(|ch| {
                // Prevent a saved filename from spoofing adjacent UI labels.
                if ch.is_control() || matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {'�'} else {ch}
            }).collect()
        }).collect();
        format!("{} · {scope}",parts.join(" / "))
    }

    fn parse_line(line:&str)->Result<Self,PinError> {
        let (scope,payload)=line.split_once('\t').ok_or(PinError::Invalid("missing scope"))?;
        let root=match scope {"u"=>MenuRoot::User,"c"=>MenuRoot::Common,_=>return Err(PinError::Invalid("unknown scope"))};
        let mut components=Vec::new();
        let mut total=0usize;
        for hex in payload.split('.') {
            if components.len()>=MAX_COMPONENTS || hex.len()>MAX_COMPONENT_UNITS*4 {
                return Err(PinError::TooLarge);
            }
            if hex.is_empty() || hex.len()%4!=0 {return Err(PinError::Invalid("invalid code-unit sequence"));}
            total+=hex.len()/4;
            if total>MAX_ID_UNITS{return Err(PinError::TooLarge);}
            let mut field=Vec::with_capacity(hex.len()/4);
            for unit in hex.as_bytes().chunks_exact(4) {
                let mut n=0u16;
                for &c in unit {
                    let nibble=match c {b'0'..=b'9'=>c-b'0',b'a'..=b'f'=>c-b'a'+10,_=>return Err(PinError::Invalid("noncanonical hex"))};
                    n=n*16+nibble as u16;
                }
                field.push(n);
            }
            components.push(field);
        }
        Self::new(root,components)
    }

    fn append_line(&self,out:&mut String) {
        use std::fmt::Write as _;
        out.push_str(match self.root {MenuRoot::User=>"u\t",MenuRoot::Common=>"c\t"});
        for (i,c) in self.components.iter().enumerate() {
            if i>0 {out.push('.');}
            for unit in c {let _=write!(out,"{unit:04x}");}
        }
        out.push('\n');
    }
}

fn ascii_lower(n:u16)->u16 {if (b'A' as u16..=b'Z' as u16).contains(&n){n+32}else{n}}
fn valid_component(units:&[u16])->bool {
    if units.is_empty() || units.last().is_some_and(|&n|n==b'.' as u16 || n==b' ' as u16) {return false;}
    if units.iter().any(|&u|u<32 || matches!(u,34|42|47|58|60|62|63|92|124)) {return false;}
    // Conservative DOS device aliases before an extension are not ordinary
    // Win32 shortcut names. Identities outside this subset remain launchable
    // through the existing scanner but cannot become persistent pins.
    let stem=units.iter().copied().take_while(|&n|n!=b'.' as u16)
        .map(ascii_lower).collect::<Vec<_>>();
    let same=|s:&str|stem.iter().copied().eq(s.encode_utf16());
    if ["con","prn","aux","nul","conin$","conout$"].iter().any(|s|same(s)){return false;}
    if stem.len()==4 && (stem[..3].iter().copied().eq("com".encode_utf16()) || stem[..3].iter().copied().eq("lpt".encode_utf16()))
        && ((b'1' as u16..=b'9' as u16).contains(&stem[3]) || matches!(stem[3],0x00b9|0x00b2|0x00b3))
    {return false;}
    true
}

/// Index only IDs admitted by the current Start Menu scanner/grid. The
/// caller provides a fresh vetted catalog, not strings from the pin file.
/// A duplicated identity is conservatively unavailable, not guessed.
pub struct LiveCatalog<'a> {
    ids: BTreeMap<PinId,&'a ShortcutId>,
}
impl<'a> LiveCatalog<'a> {
    pub fn new(ids:impl IntoIterator<Item=&'a ShortcutId>)->Self {
        let mut indexed=BTreeMap::new();
        let mut ambiguous=BTreeSet::new();
        for (i,id) in ids.into_iter().enumerate() {
            if i>=MAX_CATALOG {return Self{ids:BTreeMap::new()};}
            let Ok(key)=PinId::from_shortcut(id) else {continue;};
            if ambiguous.contains(&key){continue;}
            if indexed.insert(key.clone(),id).is_some(){
                indexed.remove(&key);
                ambiguous.insert(key);
            }
        }
        Self{ids:indexed}
    }
    /// Some only for a currently enumerated exact identity. Stale pins may be
    /// displayed in a settings view but cannot be returned as launch targets.
    pub fn resolve(&self,pin:&PinId)->Option<&'a ShortcutId>{self.ids.get(pin).copied()}
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PinBook {
    ordered: Vec<PinId>,
}
impl PinBook {
    pub fn pins(&self)->&[PinId]{&self.ordered}

    pub fn decode(bytes:&[u8])->Result<Self,PinError> {
        if bytes.len()>MAX_BYTES{return Err(PinError::TooLarge);}
        let text=std::str::from_utf8(bytes).map_err(|_|PinError::Invalid("not ASCII"))?;
        if !text.is_ascii() || !text.ends_with('\n'){return Err(PinError::Invalid("noncanonical file"));}
        let mut lines=text.split_terminator('\n');
        if lines.next()!=Some(HEADER){return Err(PinError::Invalid("unknown format version"));}
        let mut ordered=Vec::new();
        let mut unique=BTreeSet::new();
        for line in lines {
            if ordered.len()==MAX_PINS{return Err(PinError::Full);}
            let id=PinId::parse_line(line)?;
            if !unique.insert(id.clone()){return Err(PinError::Duplicate);}
            ordered.push(id);
        }
        Ok(Self{ordered})
    }

    pub fn encode(&self)->Result<Vec<u8>,PinError> {
        if self.ordered.len()>MAX_PINS{return Err(PinError::Full);}
        let mut out=String::from(HEADER);
        out.push('\n');
        for pin in &self.ordered {
            pin.append_line(&mut out);
            if out.len()>MAX_BYTES{return Err(PinError::TooLarge);}
        }
        Ok(out.into_bytes())
    }

    /// Explicit pin action, never on mere launch, search, enumeration, or
    /// observation. Caller still checks the current visible selection.
    pub fn pin_live(&mut self,shortcut:&ShortcutId,catalog:&LiveCatalog<'_>)->Result<bool,PinError> {
        let id=PinId::from_shortcut(shortcut)?;
        if catalog.resolve(&id)!=Some(shortcut){return Err(PinError::NotInCatalog);}
        if self.ordered.contains(&id){return Ok(false);}
        if self.ordered.len()>=MAX_PINS{return Err(PinError::Full);}
        self.ordered.push(id);
        if let Err(e)=self.encode() {self.ordered.pop();return Err(e);}
        Ok(true)
    }
    /// Explicit removal, including stale/deleted shortcuts.
    pub fn remove(&mut self,id:&PinId)->bool {
        let Some(i)=self.ordered.iter().position(|p|p==id) else{return false;};
        self.ordered.remove(i);true
    }
    /// Explicit drag/reorder operation. Existing order otherwise never changes.
    pub fn move_pin(&mut self,id:&PinId,to:usize)->bool {
        let Some(from)=self.ordered.iter().position(|p|p==id) else{return false;};
        if to>=self.ordered.len() || from==to{return false;}
        let id=self.ordered.remove(from);
        self.ordered.insert(to,id);
        true
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ApplyPlan {NoChange, Stage{bytes:Vec<u8>, existed:bool}}

#[derive(Clone, Debug)]
pub struct PinSnapshot {
    bytes: Option<Vec<u8>>,
    book: PinBook,
}
impl PinSnapshot {
    pub fn from_bytes(bytes:Option<Vec<u8>>)->Result<Self,PinError> {
        let book=match bytes.as_deref(){Some(b)=>PinBook::decode(b)?,None=>PinBook::default()};
        Ok(Self{bytes,book})
    }
    pub fn book(&self)->&PinBook {&self.book}
    /// Byte-exact optimistic revision, including absent versus present-empty.
    /// Always called inside the native cooperating-writer lock for a write.
    fn plan(&self,desired:&PinBook,current:Option<&[u8]>)->Result<ApplyPlan,PinError> {
        if self.bytes.as_deref()!=current{return Err(PinError::Conflict);}
        if &self.book==desired{return Ok(ApplyPlan::NoChange);}
        Ok(ApplyPlan::Stage{bytes:desired.encode()?,existed:self.bytes.is_some()})
    }
    fn accept(&mut self,desired:PinBook,bytes:Vec<u8>){self.book=desired;self.bytes=Some(bytes);}
}

#[cfg(windows)]
#[path = "pin_store_windows.rs"]
mod windows;
#[cfg(windows)]
pub use windows::PinStore;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    fn id(root:MenuRoot,name:&str)->ShortcutId{ShortcutId::from_relative(root,PathBuf::from(name)).unwrap()}
    fn add(book:&mut PinBook,id:&ShortcutId,live:&LiveCatalog<'_>){assert_eq!(book.pin_live(id,live),Ok(true));}

    #[test]
    fn exact_order_unicode_roundtrip_and_root_scope(){
        let a=id(MenuRoot::User,"Браузер.lnk");
        let b=id(MenuRoot::Common,"Браузер.lnk");
        let c=id(MenuRoot::User,"Tools/Editor.lnk");
        let live=LiveCatalog::new([&a,&b,&c]);
        let mut book=PinBook::default();
        for shortcut in [&b,&c,&a]{add(&mut book,shortcut,&live);}
        let loaded=PinBook::decode(&book.encode().unwrap()).unwrap();
        assert_eq!(loaded,book);
        assert_eq!(loaded.pins().iter().map(|p|live.resolve(p)).collect::<Vec<_>>(),[Some(&b),Some(&c),Some(&a)]);
        assert!(loaded.pins()[0].display_label().contains("All users"));
        assert_ne!(loaded.pins()[0],loaded.pins()[2]);
    }

    #[test]
    fn malformed_unknown_or_duplicate_revision_is_not_rewritten(){
        let invalid=[b"".as_slice(),b"HOEK-PINS\t2\n",b"HOEK-PINS\t1\n\n",
            b"HOEK-PINS\t1\nu\tzzzz\n", b"HOEK-PINS\t1\nu\t0061002E006c006e006b\n",
            b"HOEK-PINS\t1\nx\t0061002e006c006e006b\n", b"HOEK-PINS\t1\nu\t0000\n",
            b"HOEK-PINS\t1\nu\t0061002e006c006e006b"];
        for bytes in invalid{assert!(PinSnapshot::from_bytes(Some(bytes.to_vec())).is_err());}
        let duplicate=b"HOEK-PINS\t1\nu\t0061002e006c006e006b\nu\t0061002e006c006e006b\n";
        assert_eq!(PinBook::decode(duplicate),Err(PinError::Duplicate));
    }

    #[test]
    fn unsafe_components_never_become_a_persistent_identity(){
        for name in ["..","foo:bar","x/y","x\\y","abc.","abc ","NUL","COM1","LPT²","a?b","\u{0}"] {
            let c:Vec<_>=name.encode_utf16().collect();
            assert!(PinId::new(MenuRoot::User,vec![c,"app.lnk".encode_utf16().collect()]).is_err(),"{name:?}");
        }
        assert!(PinId::new(MenuRoot::User,vec![".lnk".encode_utf16().collect()]).is_err());
    }

    #[test]
    fn limits_and_file_size(){
        assert_eq!(PinBook::decode(&vec![b'a';MAX_BYTES+1]),Err(PinError::TooLarge));
        assert_eq!(PinId::new(MenuRoot::User,vec![vec![65;MAX_COMPONENT_UNITS+1]]),Err(PinError::TooLarge));
        let ids:Vec<_>=(0..=MAX_PINS).map(|i|id(MenuRoot::User,&format!("App{i}.lnk"))).collect();
        let live=LiveCatalog::new(&ids);
        let mut b=PinBook::default();
        for shortcut in &ids[..MAX_PINS]{add(&mut b,shortcut,&live);}
        assert_eq!(b.pin_live(&ids[0],&live),Ok(false));
        assert_eq!(b.pin_live(&ids[MAX_PINS],&live),Err(PinError::Full));
        assert_eq!(PinBook::decode(&b.encode().unwrap()).unwrap(),b);
    }

    #[test]
    fn stale_pin_remains_in_order_and_is_never_a_target(){
        let a=id(MenuRoot::User,"A.lnk");
        let b=id(MenuRoot::User,"B.lnk");
        let old=LiveCatalog::new([&a,&b]);
        let mut book=PinBook::default();add(&mut book,&a,&old);add(&mut book,&b,&old);
        let fresh=LiveCatalog::new([&b]);
        let stale=book.pins()[0].clone();
        assert!(fresh.resolve(&stale).is_none());
        assert_eq!(book.pins().len(),2);
        assert_eq!(book.pin_live(&a,&fresh),Err(PinError::NotInCatalog));
        assert!(book.remove(&stale));
        assert_eq!(book.pins().iter().map(|p|fresh.resolve(p)).collect::<Vec<_>>(),[Some(&b)]);
    }

    #[test]
    fn explicit_order_and_ambiguous_live_catalog(){
        let a=id(MenuRoot::User,"A.lnk");
        let b=id(MenuRoot::User,"B.lnk");
        let live=LiveCatalog::new([&a,&b]);
        let mut book=PinBook::default();add(&mut book,&a,&live);add(&mut book,&b,&live);
        let p=book.pins()[0].clone();
        assert!(!book.move_pin(&p,2));
        assert!(book.move_pin(&p,1));
        assert_eq!(book.pins()[1],p);
        let ambiguous=LiveCatalog::new([&a,&a,&b]);
        assert!(ambiguous.resolve(&p).is_none());
        assert_eq!(book.pin_live(&a,&ambiguous),Err(PinError::NotInCatalog));
    }

    #[test]
    fn optimistic_apply_conflicts_and_noop_missing_file(){
        let mut a=PinSnapshot::from_bytes(None).unwrap();
        let b=PinSnapshot::from_bytes(None).unwrap();
        assert_eq!(a.plan(a.book(),None),Ok(ApplyPlan::NoChange));
        let x=id(MenuRoot::User,"X.lnk");
        let y=id(MenuRoot::User,"Y.lnk");
        let live=LiveCatalog::new([&x,&y]);
        let mut desired=a.book().clone();add(&mut desired,&x,&live);
        let ApplyPlan::Stage{bytes,existed}=a.plan(&desired,None).unwrap() else{panic!("expected write")};
        assert!(!existed);
        a.accept(desired.clone(),bytes.clone());
        let mut second=b.book().clone();add(&mut second,&y,&live);
        assert_eq!(b.plan(&second,Some(&bytes)),Err(PinError::Conflict));
        assert_eq!(a.plan(a.book(),Some(&bytes)),Ok(ApplyPlan::NoChange));
        assert_eq!(a.plan(&second,None),Err(PinError::Conflict));
        let ApplyPlan::Stage{existed,..}=a.plan(&second,Some(&bytes)).unwrap() else{panic!("expected replacement")};
        assert!(existed);
        assert_eq!(a.book(),&desired);
    }

    #[test]
    fn exact_non_unicode_windows_units_are_preserved_without_path_conversion(){
        let pin=PinId::new(MenuRoot::User,vec![vec![0xd800,46,108,110,107]]).unwrap();
        let book=PinBook{ordered:vec![pin]};
        assert_eq!(PinBook::decode(&book.encode().unwrap()).unwrap(),book);
        assert!(book.pins()[0].display_label().contains('�'));
    }
}
