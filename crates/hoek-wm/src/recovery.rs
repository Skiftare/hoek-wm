//! Crash-recovery journal for Hoek-owned window mutations.
//!
//! The manager must durably record each intended mutation BEFORE invoking Win32.
//! A record is forgotten only after observed restore, or when ownership is
//! definitely gone. An emergency command must not run while the daemon holds
//! its singleton/journal lock. No automatic startup recovery or background
//! process is installed. No titles, keystrokes or application content stored.
use hoek_core::Rect;
use std::collections::BTreeMap;

const MAGIC: &[u8;8] = b"HOEKREC1";
const MAX_RECORDS: usize = 4096;
const MAX_BYTES: usize = 512 * 1024;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Identity {
    hwnd:u64,
    pid:u32,
    created:u64,
    // PID+creation time alone cannot detect HWND reuse by the same process.
    // Random opaque per-window property vanishes when the window is destroyed.
    cookie:u64,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Placement {
    flags:u32,show:u32,min_x:i32,min_y:i32,max_x:i32,max_y:i32,
    left:i32,top:i32,right:i32,bottom:i32,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Record {
    owner:Identity, original:Placement,
    // Last two issued targets, to account for a command still queued in an
    // external application's message loop when the daemon crashes.
    tile:Option<Rect>, previous_tile:Option<Rect>,
    // Snapshot vs exact setting Hoek attempted to apply.
    corner:Option<(u32,u32)>,
    parked:bool,
}
impl Record {
    fn owns_geometry(&self,live:Option<Rect>,iconic:bool,zoomed:bool,visible:bool,cloaked:bool)->bool {
        if !visible||cloaked||zoomed{return false;}
        // A crash cannot distinguish an old Hoek minimize from a user
        // restoring and minimizing the same HWND again. Never auto-unminimize
        // an iconic window in emergency recovery.
        if iconic{return false;}
        live.is_some() && (live==self.tile || live==self.previous_tile)
    }
    /// A geometry-changing record whose window is currently minimized or
    /// unavailable cannot prove present ownership of its old placement.
    /// Even a park-time normal-rect fingerprint would not distinguish a
    /// user restoring and re-minimizing at the same rectangle.
    fn defer_geometry(&self,iconic:bool,visible:bool,cloaked:bool)->bool {
        (self.parked || self.tile.is_some() || self.previous_tile.is_some())
            && (iconic || !visible || cloaked)
    }
    fn owns_corner(&self,current:Option<u32>)->bool {
        self.corner.is_some_and(|(original,target)| original!=target&&current==Some(target))
    }
}
#[derive(Clone,Debug,Default,Eq,PartialEq)]
struct State(BTreeMap<u64,Record>);

fn push32(out:&mut Vec<u8>,n:u32){out.extend(n.to_le_bytes());}
fn push64(out:&mut Vec<u8>,n:u64){out.extend(n.to_le_bytes());}
fn push_rect(out:&mut Vec<u8>,r:Option<Rect>){
    out.push(u8::from(r.is_some()));
    let r=r.unwrap_or_default();
    for v in [r.x,r.y,r.width,r.height]{push32(out,v as u32);}
}
fn encode(s:&State)->Result<Vec<u8>>{
    if s.0.len()>MAX_RECORDS{return Err("Recovery journal capacity exhausted".into());}
    let mut out=MAGIC.to_vec();push32(&mut out,s.0.len() as u32);
    for r in s.0.values(){
        push64(&mut out,r.owner.hwnd);push32(&mut out,r.owner.pid);push64(&mut out,r.owner.created);push64(&mut out,r.owner.cookie);
        let p=r.original;
        for v in [p.flags,p.show,p.min_x as u32,p.min_y as u32,p.max_x as u32,p.max_y as u32,p.left as u32,p.top as u32,p.right as u32,p.bottom as u32]{push32(&mut out,v);}
        push_rect(&mut out,r.tile);push_rect(&mut out,r.previous_tile);
        out.push(u8::from(r.corner.is_some()));
        let (original,target)=r.corner.unwrap_or_default();push32(&mut out,original);push32(&mut out,target);
        out.push(u8::from(r.parked));
    }
    if out.len()>MAX_BYTES{return Err("Recovery journal capacity exhausted".into());}Ok(out)
}
struct Reader<'a>(&'a [u8]);
impl Reader<'_>{
    fn take<const N:usize>(&mut self)->Result<[u8;N]>{
        let prefix=self.0.get(..N).ok_or("Truncated recovery journal")?;
        let mut out=[0;N];out.copy_from_slice(prefix);self.0=&self.0[N..];Ok(out)
    }
    fn u32(&mut self)->Result<u32>{Ok(u32::from_le_bytes(self.take()?))}
    fn i32(&mut self)->Result<i32>{Ok(self.u32()? as i32)}
    fn u64(&mut self)->Result<u64>{Ok(u64::from_le_bytes(self.take()?))}
    fn flag(&mut self)->Result<bool>{match self.take::<1>()?[0]{0=>Ok(false),1=>Ok(true),_=>Err("Invalid recovery flag".into())}}
    fn rect(&mut self)->Result<Option<Rect>>{
        let present=self.flag()?;let r=Rect::new(self.i32()?,self.i32()?,self.i32()?,self.i32()?);
        if present && (r.width<=0||r.height<=0){return Err("Invalid recovery geometry".into());}
        Ok(present.then_some(r))
    }
}
fn decode(bytes:&[u8])->Result<State>{
    if bytes.len()>MAX_BYTES{return Err("Recovery journal too large".into());}
    let mut rd=Reader(bytes);
    if &rd.take::<8>()?!=MAGIC{return Err("Unknown recovery journal version".into());}
    let n=rd.u32()? as usize;
    if n>MAX_RECORDS{return Err("Recovery record count too large".into());}
    let mut s=State::default();
    for _ in 0..n{
        let owner=Identity{hwnd:rd.u64()?,pid:rd.u32()?,created:rd.u64()?,cookie:rd.u64()?};
        if owner.hwnd==0||owner.pid==0||owner.created==0||owner.cookie==0{return Err("Invalid window identity".into());}
        let original=Placement{flags:rd.u32()?,show:rd.u32()?,min_x:rd.i32()?,min_y:rd.i32()?,max_x:rd.i32()?,max_y:rd.i32()?,left:rd.i32()?,top:rd.i32()?,right:rd.i32()?,bottom:rd.i32()?};
        if original.right<=original.left||original.bottom<=original.top{return Err("Invalid original placement".into());}
        let tile=rd.rect()?;let previous_tile=rd.rect()?;
        let has_corner=rd.flag()?;let from=rd.u32()?;let to=rd.u32()?;
        if has_corner && (from>3||to>3){return Err("Invalid corner preference".into());}
        let corner=has_corner.then_some((from,to));let parked=rd.flag()?;
        let rec=Record{owner,original,tile,previous_tile,corner,parked};
        if s.0.insert(owner.hwnd,rec).is_some(){return Err("Duplicate recovery window".into());}
    }
    if !rd.0.is_empty(){return Err("Unexpected recovery journal data".into());}
    Ok(s)
}
#[cfg(windows)]
mod native {
    use super::*;
    use crate::platform as os;
    use std::{collections::BTreeSet,env,fs::{self,File,OpenOptions},io::{Read,Write},mem::{size_of,zeroed},os::windows::{ffi::OsStrExt,fs::{MetadataExt,OpenOptionsExt}},path::{Path,PathBuf},ptr::null_mut,time::Duration};
    use windows_sys::Win32::{
        Foundation::{CloseHandle,FILETIME},
        System::Threading::{GetProcessTimes,OpenProcess,PROCESS_QUERY_LIMITED_INFORMATION},
        UI::WindowsAndMessaging::{GetPropW,RemovePropW,SetPropW,WINDOWPLACEMENT},
    };
    const MARKER:&str="Hoek.Recovery.Owner.v1";
    const REPARSE:u32=0x400;
    const OPEN_REPARSE_POINT:u32=0x00200000;
    const BACKUP_SEMANTICS:u32=0x02000000;
    const SHARE_READ:u32=1;
    const SHARE_WRITE:u32=2;
    const REPLACE_EXISTING:u32=1;
    const WRITE_THROUGH:u32=8;
    #[link(name="kernel32")]
    extern "system" { fn MoveFileExW(from:*const u16,to:*const u16,flags:u32)->i32; }
    #[link(name="bcrypt")]
    extern "system" {fn BCryptGenRandom(alg:*mut std::ffi::c_void,buf:*mut u8,len:u32,flags:u32)->i32;}
    fn random()->Result<u64>{
        let mut bytes=[0u8;8];
        if unsafe{BCryptGenRandom(null_mut(),bytes.as_mut_ptr(),8,2)}<0{return Err("Cannot obtain a recovery ownership cookie".into());}
        // Hoek builds x64; keep property value representable as a native handle.
        let n=(u64::from_le_bytes(bytes) as usize) as u64;
        if n==0{return Err("Invalid recovery ownership cookie".into());}Ok(n)
    }
    fn wide_path(path:&Path)->Vec<u16>{path.as_os_str().encode_wide().chain(Some(0)).collect()}
    fn process_created(pid:u32)->Option<u64>{
        unsafe{
            let h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
            if h.is_null(){return None;}
            let mut c:FILETIME=zeroed();let mut e=zeroed();let mut k=zeroed();let mut u=zeroed();
            let ok=GetProcessTimes(h,&mut c,&mut e,&mut k,&mut u)!=0;CloseHandle(h);
            let v=(u64::from(c.dwHighDateTime)<<32)|u64::from(c.dwLowDateTime);
            (ok&&v!=0).then_some(v)
        }
    }
    fn marker(id:usize)->u64 {
        unsafe{GetPropW(os::hwnd(id),os::wide(MARKER).as_ptr()) as usize as u64}
    }
    fn set_marker(id:usize,cookie:u64)->bool {
        unsafe{SetPropW(os::hwnd(id),os::wide(MARKER).as_ptr(),cookie as usize as *mut std::ffi::c_void)!=0}
    }
    #[derive(Copy,Clone,Eq,PartialEq)]
    enum Owner { Match,Stale,Unknown }
    fn owner(i:Identity)->Owner{
        let Ok(id)=usize::try_from(i.hwnd) else{return Owner::Stale};
        if !os::exists(id,i.pid){return Owner::Stale;}
        let Some(created)=process_created(i.pid) else{return Owner::Unknown;};
        if created!=i.created || marker(id)!=i.cookie {return Owner::Stale;}
        Owner::Match
    }
    fn clear_marker(i:Identity){
        if owner(i)==Owner::Match{
            unsafe{RemovePropW(os::hwnd(i.hwnd as usize),os::wide(MARKER).as_ptr());}
        }
    }
    fn portable(p:WINDOWPLACEMENT)->Placement{
        Placement{flags:p.flags,show:p.showCmd,min_x:p.ptMinPosition.x,min_y:p.ptMinPosition.y,max_x:p.ptMaxPosition.x,max_y:p.ptMaxPosition.y,
            left:p.rcNormalPosition.left,top:p.rcNormalPosition.top,right:p.rcNormalPosition.right,bottom:p.rcNormalPosition.bottom}
    }
    fn placement(p:Placement)->WINDOWPLACEMENT{
        let mut w:WINDOWPLACEMENT=unsafe{zeroed()};
        w.length=size_of::<WINDOWPLACEMENT>() as u32;w.flags=p.flags;w.showCmd=p.show;
        w.ptMinPosition.x=p.min_x;w.ptMinPosition.y=p.min_y;w.ptMaxPosition.x=p.max_x;w.ptMaxPosition.y=p.max_y;
        w.rcNormalPosition.left=p.left;w.rcNormalPosition.top=p.top;w.rcNormalPosition.right=p.right;w.rcNormalPosition.bottom=p.bottom;w
    }
    /// Holds directory and lock file for lifetime; process crash closes both.
    pub struct NativeJournal{path:PathBuf,state:State,claimed:BTreeSet<u64>,_lock:File,_dir:File}
    impl NativeJournal{
        pub fn open()->Result<Self>{
            let root=PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("Missing LOCALAPPDATA")?).join("Hoek");
            fs::create_dir_all(&root).map_err(|_|"Cannot create local recovery directory")?;
            let dir=OpenOptions::new().read(true).share_mode(SHARE_READ|SHARE_WRITE)
                .custom_flags(OPEN_REPARSE_POINT|BACKUP_SEMANTICS).open(&root).map_err(|_|"Cannot lock recovery directory")?;
            let dm=dir.metadata().map_err(|_|"Cannot inspect recovery directory")?;
            if !dm.is_dir()||dm.file_attributes()&REPARSE!=0{return Err("Unsafe recovery directory".into());}
            let lock=OpenOptions::new().read(true).write(true).create(true).share_mode(0)
                .custom_flags(OPEN_REPARSE_POINT).open(root.join("window-recovery.lock")).map_err(|_|"Recovery journal busy or inaccessible")?;
            let lm=lock.metadata().map_err(|_|"Cannot inspect recovery lock")?;
            if !lm.is_file()||lm.file_attributes()&REPARSE!=0{return Err("Unsafe recovery lock".into());}
            let path=root.join("window-recovery.bin");
            let state=match OpenOptions::new().read(true).share_mode(SHARE_READ).custom_flags(OPEN_REPARSE_POINT).open(&path){
                Ok(f)=>{
                    let m=f.metadata().map_err(|_|"Cannot inspect recovery journal")?;
                    if !m.is_file()||m.file_attributes()&REPARSE!=0{return Err("Unsafe recovery file".into());}
                    let mut b=Vec::new();f.take(MAX_BYTES as u64+1).read_to_end(&mut b).map_err(|_|"Cannot read recovery journal")?;
                    decode(&b)?
                }
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>State::default(),
                Err(_)=>return Err("Cannot open recovery journal".into())
            };
            Ok(Self{path,state,claimed:BTreeSet::new(),_lock:lock,_dir:dir})
        }
        /// True means prior process left records; the daemon should refuse new
        /// window mutations and inform the user to run explicit recovery.
        pub fn has_pending(&self)->bool{!self.state.0.is_empty()}
        /// Verify the recorded process start and per-HWND cookie before native
        /// restoration. Unknown means the caller must not mutate this window.
        pub fn owns(&self,id:usize)->Option<bool>{
            match self.state.0.get(&(id as u64)).map(|r| owner(r.owner)){
                Some(Owner::Match)=>Some(true),
                Some(Owner::Unknown)=>None,
                _=>Some(false),
            }
        }
        /// Internal session identity for a redacted geometry snapshot map.
        /// Return the claim cookie only for a currently verified claim made
        /// by this live journal instance. Never serialize/expose this token;
        /// use it only to detect recycled HWNDs and allocate a fresh opaque ID.
        /// The caller must revalidate before publishing asynchronously.
        pub(crate) fn ownership_token(&self,id:usize)->Option<u64>{
            let key=id as u64;
            if !self.claimed.contains(&key){return None}
            let record=self.state.0.get(&key)?;
            (owner(record.owner)==Owner::Match).then_some(record.owner.cookie)
        }
        fn save(&mut self,next:State)->Result<()>{
            let data=encode(&next)?;
            let temp=self.path.with_file_name(format!("window-recovery-{:016x}.tmp",random()?));
            let mut f=OpenOptions::new().write(true).create_new(true).share_mode(0).open(&temp).map_err(|_|"Cannot stage recovery journal")?;
            let written=f.write_all(&data).and_then(|_|f.sync_all());drop(f);
            if written.is_err(){let _=fs::remove_file(&temp);return Err("Cannot sync recovery journal".into());}
            if unsafe{MoveFileExW(wide_path(&temp).as_ptr(),wide_path(&self.path).as_ptr(),REPLACE_EXISTING|WRITE_THROUGH)}==0 {
                let _=fs::remove_file(&temp);return Err("Cannot atomically commit recovery journal".into());
            }
            self.state=next;Ok(())
        }
        /// Claim immediately before the first owned mutation. Caller must ensure
        /// it obtained original for this specific live HWND, and refuse mutation
        /// if any journal operation fails.
        pub fn claim(&mut self,id:usize,pid:u32,original:WINDOWPLACEMENT)->Result<()>{
            let hwnd=id as u64;
            if let Some(record)=self.state.0.get(&hwnd){
                if self.claimed.contains(&hwnd)&&owner(record.owner)==Owner::Match{return Ok(());}
                return Err("Window has unresolved recovery record".into());
            }
            if self.state.0.len()>=MAX_RECORDS||!os::exists(id,pid)||marker(id)!=0{return Err("Cannot safely claim recovery window".into());}
            let created=process_created(pid).ok_or("Cannot identify recovery process")?;
            let cookie=random()?;let ident=Identity{hwnd,pid,created,cookie};
            let original=portable(original);
            if original.right<=original.left||original.bottom<=original.top{return Err("Invalid original window geometry".into());}
            // Reject stale adoption snapshots rather than recover a recycled
            // HWND to unrelated geometry. Claim before the first mutation.
            if os::snapshot(id).map(portable)!=Some(original){return Err("Window changed before ownership claim".into());}
            // Marker creation itself never moves or hides the window. If crash
            // precedes persisted record, an orphan marker can merely block re-adoption.
            if !set_marker(id,cookie)||owner(ident)!=Owner::Match{return Err("Cannot set recovery ownership marker".into());}
            if os::snapshot(id).map(portable)!=Some(original){clear_marker(ident);return Err("Window changed during ownership claim".into());}
            let mut next=self.state.clone();next.0.insert(hwnd,Record{owner:ident,original,tile:None,previous_tile:None,corner:None,parked:false});
            if let Err(e)=self.save(next){clear_marker(ident);return Err(e);}
            self.claimed.insert(hwnd);Ok(())
        }
        fn change(&mut self,id:usize,f:impl FnOnce(&mut Record))->Result<()>{
            let key=id as u64;
            if !self.claimed.contains(&key){return Err("Window not claimed by this session".into());}
            let mut next=self.state.clone();
            let r=next.0.get_mut(&key).ok_or("Missing recovery window")?;
            if owner(r.owner)!=Owner::Match{return Err("Recovery window identity changed".into());}
            f(r);
            if next==self.state{Ok(())}else{self.save(next)}
        }
        pub fn record_tile(&mut self,id:usize,next:Rect)->Result<()>{
            if next.width<=0||next.height<=0{return Err("Invalid tile geometry".into());}
            self.change(id,|r|if r.tile!=Some(next){r.previous_tile=r.tile;r.tile=Some(next);})
        }
        pub fn record_corner(&mut self,id:usize,original:u32,target:u32)->Result<()>{
            if original>3||target>3{return Err("Invalid corner attributes".into());}
            self.change(id,|r|{r.corner=Some((r.corner.map_or(original,|(base,_)|base),target));})
        }
        /// Set true before issuing park. Set false only after the manager
        /// observes an unpark or genuinely user-owned minimize.
        pub fn record_park(&mut self,id:usize,parked:bool)->Result<()>{self.change(id,|r|r.parked=parked)}
        /// Called only when manager has observed its owned mutations restored
        /// or established that ownership is gone. Never forget on a timeout.
        pub fn forget(&mut self,id:usize)->Result<()>{
            let key=id as u64;
            let Some(r)=self.state.0.get(&key).copied() else{return Ok(());};
            let mut next=self.state.clone();next.0.remove(&key);self.save(next)?;
            clear_marker(r.owner);self.claimed.remove(&key);Ok(())
        }
    }
    #[derive(Default,Debug)]
    pub struct RecoveryReport{
        pub restored:usize,pub released:usize,pub stale:usize,pub pending:usize,
        /// Tagged windows with ambiguous minimized/hidden state. Pending is
        /// inclusive of this count. Each identifier is local-only HWND/PID.
        pub ambiguous:usize,pub ambiguous_examples:Vec<(u64,u32)>,
    }
    struct Job{key:u64,placement:Option<WINDOWPLACEMENT>,corner:Option<u32>}
    /// CLI only; acquire the daemon session singleton BEFORE invoking this,
    /// even though the journal itself is exclusively locked. No forced process
    /// termination. Any incomplete recovery remains on disk for an explicit retry.
    pub fn emergency_restore()->Result<RecoveryReport>{
        let mut j=NativeJournal::open()?;
        let mut report=RecoveryReport::default();
        let mut forget=Vec::new();let mut jobs=Vec::new();
        for (&key,&r) in &j.state.0{
            match owner(r.owner){
                Owner::Stale=>{report.stale+=1;forget.push(key);continue;}
                Owner::Unknown=>{report.pending+=1;continue;}
                Owner::Match=>{}
            }
            let id=key as usize;
            // Targets are DWM visible frame coordinates, not raw GetWindowRect
            // (which includes invisible resize margins on modern Windows).
            let iconic=os::iconic(id);let visible=os::visible(id);let cloaked=os::cloaked(id);
            if r.defer_geometry(iconic,visible,cloaked){
                // Do not write a placement, unminimize, uncloak or forget.
                // User can restore the window normally, then rerun recovery;
                // closing it normally also allows stale identity retirement.
                report.ambiguous+=1;
                report.pending+=1;
                if report.ambiguous_examples.len()<8{report.ambiguous_examples.push((key,r.owner.pid));}
                continue;
            }
            let live=[r.tile,r.previous_tile].into_iter().flatten().find(|&rect|os::matches_frame(id,rect));
            let geometry=r.owns_geometry(live,iconic,os::zoomed(id),visible,cloaked);
            let target=geometry.then(||os::restoration(id,&placement(r.original),false));
            let corner=r.owns_corner(os::get_attr(id,os::CORNER)).then(||r.corner.unwrap().0);
            if target.is_none()&&corner.is_none(){report.released+=1;forget.push(key);continue;}
            if owner(r.owner)!=Owner::Match{report.pending+=1;continue;}
            // Asynchronous Win32 sends may complete after this process exits.
            // Keep records until observed; no retries that fight later user moves.
            if let Some(value)=corner{os::set_attr(id,os::CORNER,value);}
            if let Some(p)=&target{os::restore(id,p);}
            jobs.push(Job{key,placement:target,corner});
        }
        for _ in 0..3{
            if jobs.is_empty(){break;}
            std::thread::sleep(Duration::from_millis(150));
            jobs.retain(|job|{
                let r=j.state.0[&job.key];
                match owner(r.owner){
                    Owner::Stale=>{report.stale+=1;forget.push(job.key);false}
                    Owner::Unknown=>true,
                    Owner::Match=>{
                        let id=job.key as usize;
                        let ok=job.placement.as_ref().is_none_or(|p|os::restored(id,p))
                            &&job.corner.is_none_or(|c|os::get_attr(id,os::CORNER)==Some(c));
                        if ok{report.restored+=1;forget.push(job.key);}!ok
                    }
                }
            });
        }
        report.pending+=jobs.len();
        // One atomic transaction for all confirmed/stale/released records.
        if !forget.is_empty(){
            let mut next=j.state.clone();let mut owners=Vec::new();
            for key in forget{if let Some(r)=next.0.remove(&key){owners.push(r.owner);}}
            j.save(next)?;
            for i in owners{clear_marker(i);}
        }
        Ok(report)
    }
}
#[cfg(windows)]
pub use native::{emergency_restore,NativeJournal,RecoveryReport};

#[cfg(test)]
mod tests{
    use super::*;
    fn record()->Record{
        Record{owner:Identity{hwnd:1,pid:2,created:3,cookie:4},
            original:Placement{flags:0,show:1,min_x:0,min_y:0,max_x:0,max_y:0,left:-100,top:10,right:100,bottom:400},
            tile:Some(Rect::new(-1000,10,500,700)),previous_tile:Some(Rect::new(-900,10,500,700)),corner:Some((0,1)),parked:false}
    }
    #[test]fn roundtrip_and_reject_corruption(){
        let mut s=State::default();s.0.insert(1,record());let b=encode(&s).unwrap();
        assert_eq!(decode(&b).unwrap(),s);
        for n in 0..b.len(){assert!(decode(&b[..n]).is_err());}
        let mut extra=b.clone();extra.push(0);assert!(decode(&extra).is_err());
        let mut bad=b;bad[0]=0;assert!(decode(&bad).is_err());
    }
    #[test]fn rejects_duplicate_and_excess(){
        let mut s=State::default();s.0.insert(1,record());
        let mut b=encode(&s).unwrap();let rec=b[12..].to_vec();b[8..12].copy_from_slice(&2u32.to_le_bytes());b.extend(rec);
        assert!(decode(&b).is_err());
        b[8..12].copy_from_slice(&((MAX_RECORDS+1) as u32).to_le_bytes());assert!(decode(&b).is_err());
    }
    #[test]fn retain_ambiguous_minimize_or_hidden_geometry(){
        let mut r=record();
        // User minimize after a normal tile also needs conservative handling.
        assert!(!r.parked && r.defer_geometry(true,true,false));
        // A parked/hidden window might later be shown by the user.
        r.parked=true;
        assert!(r.defer_geometry(false,false,false));
        assert!(r.defer_geometry(false,true,true));
        assert!(r.defer_geometry(true,true,false));
        assert!(!r.defer_geometry(false,true,false));
        // Mere admission with no geometry mutation must not lock startup.
        r.parked=false;r.tile=None;r.previous_tile=None;
        assert!(!r.defer_geometry(true,false,true));
    }
    #[test]fn do_not_reposition_unowned_state(){
        let mut r=record();let rect=r.tile;
        assert!(r.owns_geometry(rect,false,false,true,false));
        assert!(r.owns_geometry(r.previous_tile,false,false,true,false));
        assert!(!r.owns_geometry(Some(Rect::new(0,0,50,50)),false,false,true,false));
        assert!(!r.owns_geometry(rect,true,false,true,false));
        assert!(!r.owns_geometry(rect,false,true,true,false));
        assert!(!r.owns_geometry(rect,false,false,false,false));
        assert!(!r.owns_geometry(rect,false,false,true,true));
        r.parked=true;assert!(!r.owns_geometry(None,true,false,true,false));assert!(!r.owns_geometry(None,true,false,false,false));
        assert!(r.defer_geometry(true,true,false));assert!(r.defer_geometry(false,false,false));assert!(r.defer_geometry(false,true,true));
        assert!(r.owns_corner(Some(1)));assert!(!r.owns_corner(Some(2)));
    }
}
