//! Windows virtual desktops, not a Hoek visibility simulation.
//!
//! The documented IVirtualDesktopManager is the authority for window desktop
//! membership. Enumeration/current/create/switch require Windows private COM,
//! supplied exclusively by a reviewed, exact-revision MIT winvd bridge.
//! The bridge is invoked only on allowlisted client builds and OS revisions.
//! No private vtables are defined here, no Explorer injection, no elevation,
//! no registry desktop enumeration, and no removal/reorder/pin/unpin operations.
//! Unknown Windows versions leave OS Win+Tab navigation intact.
use std::collections::BTreeSet;

pub const MAX_NATIVE_DESKTOPS:usize=256;
const MAX_REQUESTED_SLOT:u8=9;

#[derive(Clone,Copy,Debug,Eq,PartialEq,Hash,Ord,PartialOrd)]
pub struct DesktopId(pub u128);

#[derive(Clone,Debug,Eq,PartialEq)]
pub struct DesktopSnapshot {
    /// Actual current OS display order. Never synthesize empty desktop slots.
    pub ordered:Vec<DesktopId>,
    pub active:DesktopId,
}
impl DesktopSnapshot {
    fn validated(ordered:Vec<DesktopId>,active:DesktopId)->Result<Self,String>{
        if ordered.is_empty() || ordered.len()>MAX_NATIVE_DESKTOPS || active.0==0 {
            return Err("Invalid Windows desktop catalog".into());
        }
        let unique=ordered.iter().copied().collect::<BTreeSet<_>>();
        if unique.len()!=ordered.len()||unique.contains(&DesktopId(0))||!unique.contains(&active){
            return Err("Windows desktop catalog changed, contains duplicates, or has unknown active ID".into());
        }
        Ok(Self{ordered,active})
    }
    /// One-based OS index. Stable identity is the GUID, not this index.
    pub fn index(&self,id:DesktopId)->Option<usize>{self.ordered.iter().position(|&x|x==id).map(|i|i+1)}
    pub fn active_index(&self)->usize{self.index(self.active).unwrap_or(0)}
    pub fn slot(&self,slot:u8)->Option<DesktopId>{
        valid_slot(slot).ok().and_then(|i|self.ordered.get(i-1).copied())
    }
    fn verify_slot(&self,slot:u8,target:DesktopId)->Result<(),String>{
        if self.slot(slot)==Some(target){Ok(())}
        else{Err("Requested desktop slot changed; stop and inspect Win+Tab.".into())}
    }
    /// Verify that a single explicit creation appended one GUID without
    /// reordering/deleting any user desktops or switching underneath us.
    fn verify_append(&self,after:&Self,new_id:DesktopId)->Result<(),String>{
        if after.active!=self.active || after.ordered.len()!=self.ordered.len()+1 ||
            !after.ordered.starts_with(&self.ordered) || after.ordered.last()!=Some(&new_id){
            return Err("Windows desktop order or active desktop changed during creation; stop and inspect Win+Tab. Nothing will be deleted.".into());
        }
        Ok(())
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct WindowDesktop {
    pub id:DesktopId,
    pub on_current:bool,
}
impl WindowDesktop {
    /// Unknown GUIDs, pinned windows visible on a different GUID and windows
    /// on inactive desktops are not valid tile/keyboard-move targets.
    pub fn current_in(&self,catalog:&DesktopSnapshot)->bool{
        self.on_current && self.id==catalog.active && catalog.index(self.id).is_some()
    }
}
fn valid_slot(slot:u8)->Result<usize,String>{
    if (1..=MAX_REQUESTED_SLOT).contains(&slot){Ok(slot as usize)}
    else{Err("Hoek desktop hotkeys address slots 1 through 9".into())}
}

/// Interface audit: Lej77/VirtualDesktopAccessor v0.0.48-extra.2, rev
/// 858c878060bce939c0fb012404407ddfa1593eb7 (MIT). Its dynamic dispatch table
/// includes 19045, 22621.3155, 22631.3155 and 26100. The upstream 24H2 bridge
/// requires >=26100.2605; fork release README explicitly tested 26200.7171.
/// Reject missing OS revision, unknown/Insider builds, unverified 25H2
/// revisions and earlier interface revisions rather than guessing a vtable.
/// This is an allowlist of upstream-defined ABI families, not a claim that
/// every cumulative update was runtime-tested by Hoek.
fn supported_client_build(build:u32,revision:u32)->bool{
    revision!=0&&match build{
        19045=>true, // Windows 10 22H2 module (build_19045.rs)
        22621|22631=>revision>=3155, // exact later 22H2/23H2 module
        26100=>revision>=2605, // documented bridge minimum for 24H2
        26200=>revision==7171, // explicitly tested revision in pinned fork README
        _=>false,
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{cell::RefCell,ptr::null_mut,time::Duration};
    use windows::{
        core::{GUID,w},
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Foundation::HWND,
            System::{
                Com::{CoCreateInstance,CoInitializeEx,CoUninitialize,CLSCTX_ALL,COINIT_APARTMENTTHREADED},
                Registry::{RegGetValueW,HKEY_LOCAL_MACHINE,RRF_RT_REG_DWORD},
                SystemInformation::{OSVERSIONINFOEXW,OSVERSIONINFOW},
            },
            UI::Shell::{IVirtualDesktopManager,VirtualDesktopManager},
        },
    };
    const NATIVE_HELP:&str="Native Windows virtual desktop commands remain available via Win+Tab and Win+Ctrl+Left/Right; Hoek will not simulate workspaces.";
    fn guid_id(g:GUID)->DesktopId{
        DesktopId(((g.data1 as u128)<<96)|((g.data2 as u128)<<80)|((g.data3 as u128)<<64)|u64::from_be_bytes(g.data4) as u128)
    }
    fn guid(id:DesktopId)->GUID{GUID::from_u128(id.0)}
    fn bridge_err(op:&str,e:winvd::Error)->String{format!("{op} failed: {e:?}. {NATIVE_HELP}")}
    fn os_err(op:&str,e:windows::core::Error)->String{format!("{op} failed (HRESULT {:#010x}). {NATIVE_HELP}",e.code().0 as u32)}
    fn gate()->Result<(),String>{
        let mut v=OSVERSIONINFOEXW::default();
        v.dwOSVersionInfoSize=std::mem::size_of::<OSVERSIONINFOEXW>() as u32;
        // Exact size of the official extended version structure is supplied;
        // RtlGetVersion does not lie based on an application manifest.
        if unsafe{RtlGetVersion((&mut v as *mut OSVERSIONINFOEXW).cast::<OSVERSIONINFOW>())}.is_err() ||
            v.dwMajorVersion!=10 || v.dwMinorVersion!=0 || v.wProductType!=1 {
            return Err(format!("Unsupported or unknown Windows client version. {NATIVE_HELP}"));
        }
        // The private bridge also reads this single OS build-revision DWORD
        // to select the interface. No other registry keys are inspected.
        let mut patch=0u32;let mut size=std::mem::size_of::<u32>() as u32;
        let result=unsafe{RegGetValueW(HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),w!("UBR"),RRF_RT_REG_DWORD,
            None,Some((&mut patch as *mut u32).cast()),Some(&mut size))};
        if result.is_err()||size!=4||!supported_client_build(v.dwBuildNumber,patch){
            return Err(format!("No verified Hoek virtual desktop bridge for Windows build {}.{}. {NATIVE_HELP}",v.dwBuildNumber,patch));
        }
        Ok(())
    }
    struct Apartment;
    impl Apartment{
        fn new()->Result<Self,String>{
            unsafe{CoInitializeEx(None,COINIT_APARTMENTTHREADED)}.ok()
                .map_err(|e|os_err("Initialize desktop COM",e))?;
            Ok(Self)
        }
    }
    impl Drop for Apartment{fn drop(&mut self){unsafe{CoUninitialize();}}}
    fn documented_manager()->Result<IVirtualDesktopManager,String>{
        unsafe{CoCreateInstance(&VirtualDesktopManager,None,CLSCTX_ALL)}
            .map_err(|e|os_err("Open documented VirtualDesktopManager",e))
    }

    /// The apartment and cached documented COM object belong on the manager's
    /// UI thread. The private bridge is separately thread-local. Never move
    /// this adapter to another thread. No notification callback private ABI.
    pub struct DesktopBackend {
        manager:RefCell<Option<IVirtualDesktopManager>>,
        _apartment:Apartment,
    }
    impl DesktopBackend {
        pub fn open()->Result<Self,String>{
            gate()?;
            let apartment=Apartment::new()?;
            let manager=documented_manager()?;
            let backend=Self{manager:RefCell::new(Some(manager)),_apartment:apartment};
            // A successful version check is not sufficient. Confirm all
            // read-only catalog/current services work before any window or
            // taskbar mutation in the native session.
            backend.snapshot()?;
            Ok(backend)
        }
        fn doc(&self)->Result<IVirtualDesktopManager,String>{
            let mut slot=self.manager.borrow_mut();
            if slot.is_none(){*slot=Some(documented_manager()?);}
            Ok(slot.as_ref().unwrap().clone())
        }
        fn read_window(&self,hwnd:usize)->Result<WindowDesktop,String>{
            if hwnd==0{return Err("Missing window".into());}
            let h=HWND(hwnd as *mut core::ffi::c_void);
            let m=self.doc()?;
            let result=(||->windows::core::Result<WindowDesktop>{
                let id=unsafe{m.GetWindowDesktopId(h)}?;
                // windows-generated public interface uses BOOL. Never invoke
                // winvd::is_window_on_current_desktop's private binding,
                // whose output is declared *mut bool in the pinned fork.
                let on_current=unsafe{m.IsWindowOnCurrentVirtualDesktop(h)}?.as_bool();
                Ok(WindowDesktop{id:guid_id(id),on_current})
            })();
            match result{
                Ok(v) if v.id.0!=0=>Ok(v),
                Ok(_)=>Err("Window has no known native desktop GUID".into()),
                Err(e)=>{
                    // A recreated Explorer can disconnect the COM object.
                    // Invalidate for the next event; never blindly repeat a
                    // mutation, or treat a failed query as current membership.
                    self.manager.borrow_mut().take();
                    Err(os_err("Query window desktop membership",e))
                }
            }
        }
        pub fn window(&self,hwnd:usize)->Result<WindowDesktop,String>{
            self.read_window(hwnd)
        }
        /// Fresh read-only active GUID, using this already gated adapter.
        /// This avoids enumerating the catalog for every geometry mutation.
        /// Callers must also verify documented window membership and their
        /// durable HWND ownership marker: this is not a transition lock.
        pub fn current_id(&self)->Result<DesktopId,String>{
            let id=guid_id(winvd::get_current_desktop().and_then(|d|d.get_id())
                .map_err(|e|bridge_err("Read active desktop",e))?);
            if id.0==0{return Err("Windows returned an unknown active desktop GUID".into());}
            Ok(id)
        }
        pub fn snapshot(&self)->Result<DesktopSnapshot,String>{
            // Check count before allocation inside get_desktops, then verify
            // exact ordered list and active GUID; do not infer missing IDs.
            let count=winvd::get_desktop_count().map_err(|e|bridge_err("Read desktop count",e))? as usize;
            if count==0||count>MAX_NATIVE_DESKTOPS{return Err("Windows desktop count outside supported bounds".into());}
            let before=self.current_id()?;
            let desks=winvd::get_desktops().map_err(|e|bridge_err("Enumerate native desktops",e))?;
            if desks.len()!=count{return Err("Windows desktop count changed during enumeration".into());}
            let mut ordered=Vec::with_capacity(desks.len());
            for d in desks{ordered.push(guid_id(d.get_id().map_err(|e|bridge_err("Read desktop ID",e))?));}
            let after=self.current_id()?;
            if before!=after{return Err("Active native desktop changed during enumeration; retry on next event".into());}
            DesktopSnapshot::validated(ordered,after)
        }
        /// Explicit user jump/move request only. Append one desktop at a time
        /// until the actual requested slot exists. Do not retry on uncertain
        /// results and never remove desktops, including a partial creation.
        pub fn ensure_slot(&self,slot:u8)->Result<DesktopId,String>{
            let target=valid_slot(slot)?;
            let mut previous=self.snapshot()?;
            while previous.ordered.len()<target {
                let created=winvd::create_desktop().and_then(|d|d.get_id())
                    .map(guid_id).map_err(|e|bridge_err("Create requested native desktop",e))?;
                let after=self.snapshot()?;
                previous.verify_append(&after,created)?;
                previous=after;
            }
            previous.slot(slot).ok_or("Requested native desktop no longer exists".into())
        }
        pub fn switch_slot(&self,slot:u8)->Result<DesktopSnapshot,String>{
            let target=self.ensure_slot(slot)?;
            let current=self.snapshot()?;
            current.verify_slot(slot,target)?;
            if current.active==target{return Ok(current);}
            winvd::switch_desktop(guid(target)).map_err(|e|bridge_err("Switch native desktop",e))?;
            // At most a few read-only confirmations while Windows transitions.
            // No repeated switch command that could fight a later user action.
            for _ in 0..6{
                let observed=self.snapshot()?;
                if !observed.ordered.contains(&target){return Err("Selected desktop disappeared during switch".into());}
                if observed.active==target{return Ok(observed);}
                std::thread::sleep(Duration::from_millis(35));
            }
            Err("Windows did not confirm the requested desktop switch; use Win+Tab. Hoek did not simulate it.".into())
        }
        /// The manager must pass an ownership guard which checks its durable
        /// HWND marker/creation identity and the actual foreground selection.
        /// Recheck immediately before the documented move and before the
        /// vetted cross-process desktop bridge fallback. A stale HWND is
        /// never intentionally passed to a move call.
        pub fn move_to_checked(&self,hwnd:usize,slot:u8,target:DesktopId,still_owned:impl Fn()->bool)->Result<(),String>{
            let source=self.window(hwnd)?;
            let h=HWND(hwnd as *mut core::ffi::c_void);
            let target_guid=guid(target);
            let manager=self.doc()?;
            // Task View can reorder existing GUIDs between selection and either
            // move call. Presence in the catalog alone does not prove slot N.
            let check=||->Result<(),String>{
                let latest=self.snapshot()?;
                latest.verify_slot(slot,target)?;
                if !source.current_in(&latest)||self.window(hwnd)?!=source||!still_owned(){
                    return Err("Window selection or active desktop changed before move".into());
                }
                Ok(())
            };
            check()?;
            if source.id==target{return Ok(());}
            let moved=unsafe{manager.MoveWindowToDesktop(h,&target_guid)};
            if let Err(e)=moved{
                // The public API can reject moving a foreign-process window.
                // Only this documented access-denied outcome can use the
                // already version-gated same-user Windows view bridge.
                // No elevation, no alternate operation for stale/failing RPC.
                if e.code().0 as u32!=0x80070005{return Err(os_err("Move native desktop window",e));}
                check()?;
                winvd::move_window_to_desktop(target_guid,&h).map_err(|e|bridge_err("Move selected native desktop window",e))?;
            }
            // Verify destination via the documented API. No automatic revert
            // or retry: that could send a user-moved window elsewhere.
            for _ in 0..6{
                if self.window(hwnd).is_ok_and(|w|w.id==target){return Ok(());}
                std::thread::sleep(Duration::from_millis(35));
            }
            Err("Windows did not confirm the window's new desktop; inspect Win+Tab.".into())
        }
    }
    #[cfg(test)]
    mod native_tests {
        use super::*;
        #[test]fn guid_roundtrip(){
            for value in [1,0xF31574D6_B682_4CDC_BD56_1827860ABEC6, u128::MAX]{
                assert_eq!(guid_id(guid(DesktopId(value))),DesktopId(value));
            }
        }
    }
}
#[cfg(windows)]
pub use native::DesktopBackend;

#[cfg(test)]
mod tests{
    use super::*;
    fn ids(a:&[u128])->Vec<DesktopId>{a.iter().copied().map(DesktopId).collect()}
    #[test]fn catalog_preserves_guid_identity_and_actual_order(){
        let a=DesktopSnapshot::validated(ids(&[10,20,30]),DesktopId(20)).unwrap();
        assert_eq!(a.active_index(),2);
        let b=DesktopSnapshot::validated(ids(&[30,10,20]),DesktopId(20)).unwrap();
        assert_eq!(b.active_index(),3);assert_eq!(b.active,a.active);
        assert_eq!(b.slot(1),Some(DesktopId(30)));assert_eq!(b.slot(0),None);assert_eq!(b.slot(10),None);
    }
    #[test]fn moving_to_slot_rechecks_ordinal_not_just_guid_presence(){
        let before=DesktopSnapshot::validated(ids(&[10,20,30]),DesktopId(10)).unwrap();
        let target=before.slot(2).unwrap();
        assert!(before.verify_slot(2,target).is_ok());
        // Same active desktop and same three GUIDs; only slots 2 and 3 swapped.
        let reordered=DesktopSnapshot::validated(ids(&[10,30,20]),DesktopId(10)).unwrap();
        assert!(reordered.ordered.contains(&target));
        assert!(reordered.verify_slot(2,target).is_err());
    }
    #[test]fn native_count_can_exceed_hotkey_slots(){
        let ordered=(1..=12).map(DesktopId).collect();
        let s=DesktopSnapshot::validated(ordered,DesktopId(12)).unwrap();
        assert_eq!(s.active_index(),12);assert_eq!(s.ordered.len(),12);assert_eq!(s.slot(9),Some(DesktopId(9)));
        assert_eq!(s.slot(12),None);
    }
    #[test]fn rejects_empty_duplicate_unknown_and_oversized_catalog(){
        assert!(DesktopSnapshot::validated(vec![],DesktopId(1)).is_err());
        assert!(DesktopSnapshot::validated(ids(&[1,1]),DesktopId(1)).is_err());
        assert!(DesktopSnapshot::validated(ids(&[0,1]),DesktopId(1)).is_err());
        assert!(DesktopSnapshot::validated(ids(&[1,2]),DesktopId(3)).is_err());
        assert!(DesktopSnapshot::validated((1..=257).map(DesktopId).collect(),DesktopId(1)).is_err());
    }
    #[test]fn create_must_append_without_reorder_removal_or_switch(){
        let a=DesktopSnapshot::validated(ids(&[1,2]),DesktopId(2)).unwrap();
        let verify=|v:&[u128],active:u128,new:u128|
            a.verify_append(&DesktopSnapshot::validated(ids(v),DesktopId(active)).unwrap(),DesktopId(new));
        assert!(verify(&[1,2,3],2,3).is_ok());
        assert!(verify(&[1,3,2],2,3).is_err());
        assert!(verify(&[1,2,3],3,3).is_err());
        assert!(verify(&[1,2,3,4],2,4).is_err());
        assert!(verify(&[2,3],2,3).is_err());
    }
    #[test]fn membership_requires_os_current_and_known_active_guid(){
        let s=DesktopSnapshot::validated(ids(&[1,2]),DesktopId(2)).unwrap();
        assert!(WindowDesktop{id:DesktopId(2),on_current:true}.current_in(&s));
        for w in [WindowDesktop{id:DesktopId(1),on_current:true},
            WindowDesktop{id:DesktopId(2),on_current:false},
            WindowDesktop{id:DesktopId(99),on_current:true}]{
            assert!(!w.current_in(&s));
        }
    }
    #[test]fn bridge_build_gate_refuses_unknown_and_unverified_abi(){
        for (build,patch) in [(19045,4046),(22621,3155),(22631,3155),(26100,2605),(26200,7171)]{
            assert!(supported_client_build(build,patch));
        }
        for (build,patch) in [(19045,0),(19044,4355),(22000,1),(22631,2215),(26100,2604),(26200,7172),(26301,1000),(99999,1)]{
            assert!(!supported_client_build(build,patch));
        }
    }
}
