//! Opt-in logical Hoek modifier. The matcher retains only configured-key
//! ownership/held bits and current modifiers; no text, scan-code history,
//! logging, persistence, network, or injected input.
pub const HOEK:u32=16;
pub const LWIN:u32=0x5b;
pub const RWIN:u32=0x5c;
pub const F24:u32=0x87;
const SHIFT:u32=4;
const CTRL:u32=2;
const ALT:u32=1;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct LogicalBinding{pub key:u32,pub mods:u32,pub action:i32}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Decision{Pass,Consume,Trigger(i32)}
// Only modifier keys needed for exact chord comparison.
const MOD_KEYS:[u32;11]=[0xa0,0xa1,0xa2,0xa3,0xa4,0xa5,LWIN,RWIN,0x10,0x11,0x12];
fn mod_index(key:u32)->Option<usize>{MOD_KEYS.iter().position(|&v|v==key)}
pub struct Matcher {
    selected:u32,
    bindings:Vec<LogicalBinding>,
    candidates:[bool;256],
    held:[bool;256],
    owned:[bool;256],
    modifiers:[bool;MOD_KEYS.len()],
    selected_claimed:bool,
    passthrough_until_up:bool,
}
impl Matcher {
    /// Snapshot is queried only for the selected modifier, modifier keys and
    /// configured candidate VKs. Held-before-arm keys stay native until release.
    pub fn new(selected:u32,bindings:Vec<LogicalBinding>,mut down:impl FnMut(u32)->bool)->Result<Self,String>{
        if selected!=LWIN && selected!=F24{return Err("Unsupported logical modifier".into())}
        let mut candidates=[false;256];
        for (i,b) in bindings.iter().enumerate(){
            if b.key==0 || b.key>=256 || b.key==selected || mod_index(b.key).is_some() ||
                b.mods&HOEK==0 || b.mods & !(HOEK|SHIFT|CTRL|ALT)!=0 ||
                (b.key==0x2e && b.mods&(CTRL|ALT)==(CTRL|ALT)) ||
                bindings[..i].iter().any(|a|a.key==b.key && a.mods==b.mods) {
                return Err("Invalid or conflicting logical Hoek chord".into());
            }
            candidates[b.key as usize]=true;
        }
        let mut held=[false;256];
        for (key,enabled) in candidates.iter().enumerate(){if *enabled{held[key]=down(key as u32)}}
        let mut modifiers=[false;MOD_KEYS.len()];
        for (i,&key) in MOD_KEYS.iter().enumerate(){if key!=selected{modifiers[i]=down(key)}}
        let passthrough_until_up=down(selected);
        Ok(Self{selected,bindings,candidates,held,owned:[false;256],modifiers,selected_claimed:false,passthrough_until_up})
    }
    fn mods(&self)->u32{
        let m=&self.modifiers;
        (if m[0]||m[1]||m[8]{SHIFT}else{0}) |
        (if m[2]||m[3]||m[9]{CTRL}else{0}) |
        (if m[4]||m[5]||m[10]{ALT}else{0})
    }
    pub fn event(&mut self,key:u32,down:bool,injected:bool)->Decision{
        if injected || key>=256{return Decision::Pass}
        if key==self.selected{
            if self.passthrough_until_up {
                if !down{self.passthrough_until_up=false;}
                return Decision::Pass
            }
            if down{self.selected_claimed=true;return Decision::Consume}
            let claimed=self.selected_claimed;self.selected_claimed=false;
            return if claimed{Decision::Consume}else{Decision::Pass}
        }
        if let Some(i)=mod_index(key){
            self.modifiers[i]=down;
            return Decision::Pass
        }
        let i=key as usize;
        if self.owned[i]{
            if !down{self.owned[i]=false;self.held[i]=false;}
            return Decision::Consume
        }
        if !self.candidates[i]{return Decision::Pass}
        if !down{self.held[i]=false;return Decision::Pass}
        if self.held[i]{return Decision::Pass}
        self.held[i]=true;
        // Non-selected Win remains native, and security chords are never claimed.
        let mods=self.mods();
        if !self.selected_claimed || self.modifiers[6] || self.modifiers[7] ||
           (key==0x2e && mods&(CTRL|ALT)==(CTRL|ALT)){return Decision::Pass}
        if let Some(b)=self.bindings.iter().find(|b|b.key==key && b.mods==(HOEK|mods)){
            self.owned[i]=true;Decision::Trigger(b.action)
        }else{Decision::Pass}
    }
    /// Nonblocking action enqueue failure: let this keydown/up remain native.
    pub fn reject_trigger(&mut self,key:u32){if key<256{self.owned[key as usize]=false}}
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{cell::RefCell,mem::zeroed,ptr::{null,null_mut},sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,SyncSender}},thread::{self,JoinHandle},time::Duration};
    use windows_sys::Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW,Threading::{CreateEventW,SetEvent,GetCurrentThreadId,WaitForSingleObject}},
        System::StationsAndDesktops::{OpenInputDesktop,GetThreadDesktop,GetUserObjectInformationW,CloseDesktop,DESKTOP_READOBJECTS,UOI_NAME},
        UI::{Input::KeyboardAndMouse::GetAsyncKeyState,WindowsAndMessaging::*},
    };
    pub const LOGICAL_WAKE:u32=WM_APP+31;
    pub const HOOK_LOST:u32=WM_APP+32;
    struct StopEvent(usize);
    impl StopEvent{fn handle(&self)->HANDLE{self.0 as HANDLE}}
    impl Drop for StopEvent{fn drop(&mut self){unsafe{CloseHandle(self.handle());}}}
    struct Shared{
        stop:StopEvent,enabled:AtomicBool,running:AtomicBool,faulted:AtomicBool,
    }
    impl Shared{
        fn stop(&self){self.enabled.store(false,Ordering::Release);unsafe{SetEvent(self.stop.handle());}}
        fn fault(&self){self.faulted.store(true,Ordering::Release);self.stop();}
    }
    struct HookState{
        selected:u32,bindings:Option<Vec<LogicalBinding>>,matcher:Option<Matcher>,
        shared:Arc<Shared>,actions:SyncSender<i32>,controller:usize,
    }
    thread_local!{static STATE:RefCell<Option<HookState>>=const{RefCell::new(None)};}
    fn pressed(key:u32)->bool{unsafe{GetAsyncKeyState(key as i32)<0}}
    unsafe extern "system" fn low_level(code:i32,w:WPARAM,l:LPARAM)->LRESULT{
        if code!=HC_ACTION as i32 || l==0 {return CallNextHookEx(null_mut(),code,w,l)}
        let down=match w as u32 {WM_KEYDOWN|WM_SYSKEYDOWN=>true,WM_KEYUP|WM_SYSKEYUP=>false,_=>return CallNextHookEx(null_mut(),code,w,l)};
        // Read only the fields needed to compare a current configured chord.
        let raw=&*(l as *const KBDLLHOOKSTRUCT);
        if raw.flags&(LLKHF_INJECTED|LLKHF_LOWER_IL_INJECTED)!=0{return CallNextHookEx(null_mut(),code,w,l)}
        let key=raw.vkCode;
        let consumed=STATE.with(|cell|{
            let Ok(mut slot)=cell.try_borrow_mut()else{return false};
            let Some(state)=slot.as_mut()else{return false};
            if !state.shared.enabled.load(Ordering::Acquire){return false}
            if state.matcher.is_none(){
                let Some(bindings)=state.bindings.take()else{state.shared.fault();return false};
                match Matcher::new(state.selected,bindings,pressed){
                    Ok(m)=>state.matcher=Some(m),Err(_)=>{state.shared.fault();return false}
                }
            }
            let matcher=state.matcher.as_mut().unwrap();
            match matcher.event(key,down,false){
                Decision::Pass=>false,
                Decision::Consume=>true,
                Decision::Trigger(action)=>{
                    // A bounded queue stores only Hoek action identifiers, never
                    // keys or timestamps. A wake message carries no action data.
                    if state.actions.try_send(action).is_ok() &&
                       PostMessageW(state.controller as HWND,LOGICAL_WAKE,0,0)!=0 {true}
                    else {matcher.reject_trigger(key);state.shared.fault();false}
                }
            }
        });
        if consumed{1}else{CallNextHookEx(null_mut(),code,w,l)}
    }

    pub struct HookGuard{
        shared:Arc<Shared>,actions:Receiver<i32>,done:Receiver<()>,thread:Option<JoinHandle<()>>,
    }
    impl HookGuard{
        pub fn install(controller:HWND,selected:u32,bindings:Vec<LogicalBinding>)->Result<Self,String>{
            // Validate before allocating any native hook. No key state sampled.
            Matcher::new(selected,bindings.clone(),|_|false)?;
            let stop=unsafe{CreateEventW(null(),1,0,null())};
            if stop.is_null(){return Err(format!("Cannot create logical modifier stop event: {}",std::io::Error::last_os_error()))}
            let shared=Arc::new(Shared{stop:StopEvent(stop as usize),enabled:AtomicBool::new(false),running:AtomicBool::new(false),faulted:AtomicBool::new(false)});
            let (action_tx,actions)=mpsc::sync_channel(64);
            let (ready_tx,ready)=mpsc::sync_channel::<Result<(),String>>(1);
            let (done_tx,done)=mpsc::sync_channel(1);
            let worker=shared.clone();
            let controller=controller as usize;
            let thread=thread::Builder::new().name("hoek-logical-mod".into()).spawn(move||{
                unsafe{
                    let mut msg:MSG=zeroed();
                    PeekMessageW(&mut msg,null_mut(),0,0,PM_NOREMOVE);
                    STATE.with(|slot|*slot.borrow_mut()=Some(HookState{
                        selected,bindings:Some(bindings),matcher:None,shared:worker.clone(),actions:action_tx,controller,
                    }));
                    let hook=SetWindowsHookExW(WH_KEYBOARD_LL,Some(low_level),GetModuleHandleW(null()),0);
                    if hook.is_null(){
                        let _=ready_tx.send(Err(format!("Logical modifier hook could not be installed: {}",std::io::Error::last_os_error())));
                    }else{
                        worker.running.store(true,Ordering::Release);
                        let _=ready_tx.send(Ok(()));
                        loop{
                            let handle=worker.stop.handle();
                            let wait=MsgWaitForMultipleObjectsEx(1,&handle,u32::MAX,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
                            if wait==WAIT_OBJECT_0{break}
                            if wait!=WAIT_OBJECT_0+1{worker.fault();break}
                            // PeekMessage dispatches the sent low-level callbacks on
                            // this dedicated idle thread; no disk work happens here.
                            while PeekMessageW(&mut msg,null_mut(),0,0,PM_REMOVE)!=0{
                                if msg.message==WM_QUIT{worker.fault();break}
                                TranslateMessage(&msg);DispatchMessageW(&msg);
                            }
                        }
                        UnhookWindowsHookEx(hook);
                    }
                    worker.running.store(false,Ordering::Release);
                    let was_enabled=worker.enabled.swap(false,Ordering::AcqRel);
                    STATE.with(|slot|slot.borrow_mut().take());
                    if was_enabled || worker.faulted.load(Ordering::Acquire){
                        PostMessageW(controller as HWND,HOOK_LOST,0,0);
                    }
                }
                let _=done_tx.send(());
            }).map_err(|e|format!("Cannot start logical modifier thread: {e}"))?;
            match ready.recv_timeout(Duration::from_secs(2)){
                Ok(Ok(()))=>Ok(Self{shared,actions,done,thread:Some(thread)}),
                Ok(Err(e))=>{shared.stop();let _=thread.join();Err(e)},
                Err(_)=>{shared.stop();drop(thread);Err("Timed out installing logical modifier; no keys armed".into())},
            }
        }
        /// Install unarmed; arm only when the controller session is ready.
        pub fn arm(&self)->Result<(),String>{
            if !self.shared.running.load(Ordering::Acquire){return Err("Logical modifier stopped before activation".into())}
            self.shared.enabled.store(true,Ordering::Release);
            if !self.shared.running.load(Ordering::Acquire){self.shared.stop();return Err("Logical modifier stopped before activation".into())}
            Ok(())
        }
        pub fn active(&self)->bool{self.shared.enabled.load(Ordering::Acquire)&&self.shared.running.load(Ordering::Acquire)}
        pub fn drain(&self)->Vec<i32>{
            if !self.active(){return Vec::new()}
            self.actions.try_iter().take(64).collect()
        }
    }
    impl Drop for HookGuard{
        fn drop(&mut self){
            self.shared.stop();
            if self.done.recv_timeout(Duration::from_secs(1)).is_ok(){
                if let Some(thread)=self.thread.take(){let _=thread.join();}
            }
            // If termination was delayed, the shared enabled flag is already
            // false: callback passes all keys and owns its remaining resources.
        }
    }
    fn desktop_name(h:*mut std::ffi::c_void)->Option<Vec<u16>>{
        if h.is_null(){return None}
        let mut name=[0u16;256];let mut bytes=0u32;
        let ok=unsafe{GetUserObjectInformationW(h,UOI_NAME,name.as_mut_ptr().cast(),(name.len()*2) as u32,&mut bytes)}!=0;
        if !ok{return None}
        let n=name.iter().position(|&x|x==0)?;
        (n>0).then(||name[..n].to_vec())
    }
    /// Windows *input desktops*, not Explorer's virtual desktop workspaces.
    /// Secure desktop names/access may differ or be denied; fail closed.
    pub fn same_input_desktop()->bool{
        unsafe{
            let ours=GetThreadDesktop(GetCurrentThreadId());
            let input=OpenInputDesktop(0,0,DESKTOP_READOBJECTS);
            if input.is_null(){return false}
            let same=desktop_name(ours).zip(desktop_name(input)).is_some_and(|(a,b)|a==b);
            CloseDesktop(input);
            same
        }
    }
}
#[cfg(windows)]
pub use native::{HookGuard,LOGICAL_WAKE,HOOK_LOST,same_input_desktop};

#[cfg(test)]
mod tests{
    use super::*;
    fn matcher(key:u32)->Matcher{
        Matcher::new(key,vec![
            LogicalBinding{key:0x25,mods:HOEK,action:1},
            LogicalBinding{key:0x27,mods:HOEK|SHIFT,action:2},
            LogicalBinding{key:0x44,mods:HOEK,action:3},
            LogicalBinding{key:0x31,mods:HOEK,action:4},
        ],|_|false).unwrap()
    }
    #[test]fn consumes_selected_and_exact_chord_including_ups_and_repeat(){
        let mut m=matcher(LWIN);
        assert_eq!(m.event(LWIN,true,false),Decision::Consume);
        assert_eq!(m.event(0x25,true,false),Decision::Trigger(1));
        assert_eq!(m.event(0x25,true,false),Decision::Consume);
        assert_eq!(m.event(LWIN,false,false),Decision::Consume);
        assert_eq!(m.event(0x25,false,false),Decision::Consume);
        assert_eq!(m.event(0x25,true,false),Decision::Pass);
    }
    #[test]fn right_win_and_security_remain_native(){
        let mut m=matcher(LWIN);
        assert_eq!(m.event(RWIN,true,false),Decision::Pass);
        assert_eq!(m.event(0x4c,true,false),Decision::Pass);
        assert_eq!(m.event(0x4c,false,false),Decision::Pass);
        assert_eq!(m.event(LWIN,true,false),Decision::Consume);
        assert_eq!(m.event(0x25,true,false),Decision::Pass);
        assert_eq!(m.event(0x25,false,false),Decision::Pass);
        assert_eq!(m.event(RWIN,false,false),Decision::Pass);
        for k in [0xa2,0xa4,0x2e]{assert_eq!(m.event(k,true,false),Decision::Pass);}
    }
    #[test]fn f24_preserves_both_windows_keys(){
        let mut m=matcher(F24);
        for win in [LWIN,RWIN]{assert_eq!(m.event(win,true,false),Decision::Pass);assert_eq!(m.event(win,false,false),Decision::Pass);}
        assert_eq!(m.event(F24,true,false),Decision::Consume);
        assert_eq!(m.event(0x44,true,false),Decision::Trigger(3));
        assert_eq!(m.event(0x44,false,false),Decision::Consume);
        assert_eq!(m.event(F24,false,false),Decision::Consume);
    }
    #[test]fn exact_additional_modifiers_and_unmatched_events(){
        let mut m=matcher(F24);
        assert_eq!(m.event(F24,true,false),Decision::Consume);
        assert_eq!(m.event(0xa0,true,false),Decision::Pass);
        assert_eq!(m.event(0x27,true,false),Decision::Trigger(2));
        assert_eq!(m.event(0x27,false,false),Decision::Consume);
        assert_eq!(m.event(0x44,true,false),Decision::Pass);
        assert_eq!(m.event(0x44,false,false),Decision::Pass);
        assert_eq!(m.event(0xa0,false,false),Decision::Pass);
        assert_eq!(m.event(0x53,true,false),Decision::Pass);
        assert_eq!(m.event(0x53,false,false),Decision::Pass);
    }
    #[test]fn preheld_modifier_and_preheld_candidate_are_never_stolen(){
        let mut m=Matcher::new(LWIN,vec![LogicalBinding{key:0x25,mods:HOEK,action:1}],|k|k==LWIN||k==0x25).unwrap();
        assert_eq!(m.event(LWIN,false,false),Decision::Pass);
        assert_eq!(m.event(LWIN,true,false),Decision::Consume);
        assert_eq!(m.event(0x25,true,false),Decision::Pass);
        assert_eq!(m.event(0x25,false,false),Decision::Pass);
        assert_eq!(m.event(0x25,true,false),Decision::Trigger(1));
    }
    #[test]fn injected_and_failed_delivery_remain_unowned(){
        let mut m=matcher(LWIN);
        assert_eq!(m.event(LWIN,true,true),Decision::Pass);
        assert_eq!(m.event(LWIN,true,false),Decision::Consume);
        assert_eq!(m.event(0x44,true,true),Decision::Pass);
        assert_eq!(m.event(0x44,true,false),Decision::Trigger(3));
        m.reject_trigger(0x44);
        assert_eq!(m.event(0x44,false,false),Decision::Pass);
    }
    #[test]fn reject_security_and_modifier_bindings(){
        assert!(Matcher::new(LWIN,vec![LogicalBinding{key:0x2e,mods:HOEK|CTRL|ALT,action:1}],|_|false).is_err());
        assert!(Matcher::new(F24,vec![LogicalBinding{key:F24,mods:HOEK,action:1}],|_|false).is_err());
        assert!(Matcher::new(LWIN,vec![LogicalBinding{key:0x44,mods:HOEK|8,action:1}],|_|false).is_err());
    }
}
