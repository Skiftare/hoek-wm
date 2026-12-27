//! Future 2.x hub overview entry. This checkpoint has no authenticated live
//! geometry provider, so it deliberately does not render a schematic, infer
//! windows from counts, enumerate other processes, capture, or switch desktops.
//! A later implementation may open the modeless owned OverviewHost only after
//! receiving a complete, validated geometry-only snapshot.
use super::{session_status,wide,Status};
use std::path::Path;
use hoek_core::overview_model::Snapshot;
use hoek_panel::overview_window::{OverviewHost,StaleReason};
use winapi::{shared::windef::POINT as NativePoint,um::winuser::MSG as NativeMsg};
use windows_sys::Win32::{Foundation::HWND,UI::WindowsAndMessaging::{MessageBoxW,MSG,MB_ICONINFORMATION,MB_OK}};

fn explanation(status:Status)->String{
    let detail=match status{
        Status::Inactive=>"No active verified Hoek session.".to_string(),
        Status::Starting=>"The Hoek session is starting or stopping.".to_string(),
        Status::Other=>"Another or unverified controller is present; its data was not used.".to_string(),
        Status::Active{workspace,desktop_count,desktop_backend,..}=>{
            if desktop_backend==2 && (1..=256).contains(&desktop_count) && (1..=desktop_count).contains(&workspace){
                // Scalar status is useful context only; it is NOT geometry.
                format!("The verified controller reports native desktop {workspace}/{desktop_count} (scalar status only).")
            }else if desktop_backend==3{
                "The verified controller reports that the native desktop backend is unavailable.".to_string()
            }else{
                "The verified controller does not report a complete native desktop status.".to_string()
            }
        }
    };
    format!("Overview is unavailable: the authenticated geometry-only source is not connected in this build.\r\n\r\n{detail}\r\n\r\nNo preview was fabricated. Use Windows Win+Tab to inspect the actual desktop overview.")
}

/// Private authority seam. Only the future authenticated geometry adapter
/// living behind this module may construct it, after validating identity,
/// revision and complete same-snapshot page assembly. There is deliberately
/// no public arbitrary-Snapshot constructor, file parser or test-mock path.
struct VerifiedGeometry(Snapshot);

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum SourceUnavailable{ManagerAdapterNotIntegrated}

fn request_verified_geometry(_exe:&Path)->Result<VerifiedGeometry,SourceUnavailable>{
    // Actual state of this milestone. Do not query legacy scalar HWND props
    // for geometry and do not synthesize a Snapshot. Future adapter must
    // perform bounded authenticated read-only IPC off the hub UI thread and
    // bind its completion to the still-current explicit open request.
    Err(SourceUnavailable::ManagerAdapterNotIntegrated)
}

/// Convert the two crate bindings explicitly, field by field. No transmute,
/// layout assumption, external HWND lookup or dereference.
fn native_message(msg:&MSG)->NativeMsg{
    NativeMsg{hwnd:msg.hwnd.cast(),message:msg.message,wParam:msg.wParam,
        lParam:msg.lParam,time:msg.time,pt:NativePoint{x:msg.pt.x,y:msg.pt.y}}
}

/// The hub owns this on its UI thread for the lifetime of the normal owner
/// window. None is the only reachable runtime host state until a verified
/// geometry adapter is connected. Linking the renderer starts nothing.
pub(super) struct OverviewController{
    host:Option<OverviewHost>,
}
impl OverviewController{
    pub(super) fn new()->Self{Self{host:None}}

    fn prune_closed(&mut self){
        if self.host.as_ref().is_some_and(|host|!host.is_open()){self.close();}
    }

    /// The actual explicit user action; no source request on startup/refresh
    /// elsewhere in the hub. Current source returns real unavailable status.
    pub(super) unsafe fn open_explicit(&mut self,parent:HWND,exe:&Path)->Result<(),String>{
        self.prune_closed();
        match request_verified_geometry(exe){
            Ok(verified)=>self.accept_explicit_open(parent,verified),
            Err(SourceUnavailable::ManagerAdapterNotIntegrated)=>{
                self.mark_source_unavailable()?;
                let text=explanation(session_status(exe));
                MessageBoxW(parent,wide(text).as_ptr(),wide("Hoek · Overview unavailable").as_ptr(),MB_OK|MB_ICONINFORMATION);
                Ok(())
            }
        }
    }

    /// Future completion of explicit, still-authorized geometry retrieval.
    /// The renderer itself rechecks owner HWND/PID/thread/foreground; it never
    /// opens a new manager instance from an unsolicited update.
    unsafe fn accept_explicit_open(&mut self,parent:HWND,verified:VerifiedGeometry)->Result<(),String>{
        if let Err(e)=verified.0.validate(){
            // Rejecting a fresh snapshot must never leave the old schematic
            // displayed as if current, even if an adapter violated its contract.
            self.close();
            return Err(format!("Invalid authenticated overview geometry: {e:?}"));
        }
        self.prune_closed();
        if self.host.is_some(){
            // The host rejects a different instance/old revision; close on
            // error rather than resurrect stale geometry or silently reopen.
            if let Err(e)=self.accept_verified_update(verified){self.close();return Err(e);}
        }else{
            self.host=Some(OverviewHost::open_from_hub(parent.cast(),verified.0)?);
        }
        Ok(())
    }

    /// Future verified updates only while the host is open. Never open a UI
    /// from a transport notification or an old server authority. The model
    /// independently rejects an instance mismatch and stale revisions.
    fn accept_verified_update(&mut self,verified:VerifiedGeometry)->Result<(),String>{
        self.prune_closed();
        let Some(host)=self.host.as_mut() else{return Ok(());};
        if let Err(e)=verified.0.validate(){
            host.mark_stale(StaleReason::SnapshotRejected)?;
            return Err(format!("Overview snapshot rejected: {e:?}"));
        }
        host.update_snapshot(verified.0)
    }

    fn mark_source_unavailable(&mut self)->Result<(),String>{
        self.prune_closed();
        if let Some(host)=self.host.as_mut(){host.mark_stale(StaleReason::ManagerUnavailable)?;}
        Ok(())
    }

    /// Scalar status may revoke an existing presentation, never establish
    /// geometry authority. No geometry read or poll occurs on hub timers.
    pub(super) fn observe_session(&mut self,status:Status){
        self.prune_closed();
        let available=matches!(status,Status::Active{desktop_backend:2,workspace,desktop_count,..}
            if (1..=256).contains(&desktop_count)&&(1..=desktop_count).contains(&workspace));
        if !available{self.close();}
    }

    /// Dispatch overview-local messages before the hub's keyboard handling.
    /// A closed/failed host is dropped immediately, including its COM/token.
    pub(super) unsafe fn handle_message(&mut self,msg:&MSG)->Result<bool,String>{
        self.prune_closed();
        let result=match self.host.as_mut(){
            Some(host)=>host.handle_message(&native_message(msg)),
            None=>return Ok(false),
        };
        if result.is_err(){self.close();}else{self.prune_closed();}
        result
    }

    pub(super) fn close(&mut self){
        if let Some(mut host)=self.host.take(){host.close();}
    }
}
impl Drop for OverviewController{fn drop(&mut self){self.close();}}

#[cfg(test)]
mod tests{
    use super::*;
    fn active(workspace:usize,count:usize,backend:usize)->Status{
        Status::Active{workspace,desktop_count:count,desktop_backend:backend,
            managed:Some(3),fallback:0,unavailable:0,taskbar:1,keyboard_requested:1,
            keyboard_effective:1,logical_hook:0}
    }
    #[test]fn unavailable_source_is_actual_and_does_not_create_host(){
        assert_eq!(request_verified_geometry(Path::new("hoek-launcher.exe")).err(),Some(SourceUnavailable::ManagerAdapterNotIntegrated));
        let mut controller=OverviewController::new();
        // Empty source means no native renderer/window or OS call, even for
        // a queued message. No test creates fabricated desktop geometry.
        let msg:MSG=unsafe{std::mem::zeroed()};
        assert_eq!(unsafe{controller.handle_message(&msg)},Ok(false));
        controller.observe_session(active(1,1,2));
        assert!(controller.host.is_none());
        controller.close();
    }

    #[test]fn win32_message_adapter_preserves_fields(){
        let mut msg:MSG=unsafe{std::mem::zeroed()};
        // Values are opaque data for conversion only, never OS HWND access.
        msg.hwnd=0x1234usize as HWND;
        msg.message=0x0201;msg.wParam=0x123;msg.lParam=-73;msg.time=7;
        msg.pt.x=-19;msg.pt.y=250;
        let native=native_message(&msg);
        assert_eq!(native.hwnd as usize,0x1234);
        assert_eq!((native.message,native.wParam,native.lParam,native.time),(0x0201,0x123,-73,7));
        assert_eq!((native.pt.x,native.pt.y),(-19,250));
    }

    #[test]fn no_geometry_is_synthesized_from_scalar_state(){
        let text=explanation(active(2,12,2));
        assert!(text.contains("Overview is unavailable"));
        assert!(text.contains("2/12 (scalar status only)"));
        assert!(text.contains("No preview was fabricated"));
        assert!(!explanation(active(9,2,2)).contains("9/2"));
        assert!(!explanation(active(1,257,2)).contains("1/257"));
        assert!(explanation(active(1,2,3)).contains("backend is unavailable"));
        assert!(explanation(Status::Inactive).contains("No active verified"));
        assert!(explanation(Status::Other).contains("data was not used"));
        assert!(explanation(Status::Starting).contains("starting or stopping"));
    }
}
