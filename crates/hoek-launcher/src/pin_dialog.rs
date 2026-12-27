//! Modal pin editor. Stale IDs are text-only list items, never shortcuts.
//! Changes remain in a working copy until the explicit Apply button.
use super::super::{control,dip,high_contrast,scale_font,text_dip,wide,Theme,Window};
use crate::pin_store::{LiveCatalog,PinBook};
use std::ptr::{null,null_mut};
use windows_sys::Win32::{
    Foundation::*,Graphics::{Dwm::DwmSetWindowAttribute,Gdi::*},System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*,Input::KeyboardAndMouse::*,WindowsAndMessaging::*},
};

const CLASS:&str="HoekLauncherPinsDialog";
const TITLE:i32=301;
const LIST:i32=302;
const STATUS:i32=303;
const REMOVE:i32=304;
const UP:i32=305;
const DOWN:i32=306;
const APPLY:i32=307;
const CANCEL:i32=308;
const ACTION:u32=WM_APP+40;
const RESIZE:u32=WM_APP+41;
const DPI:u32=WM_APP+42;
const BUTTONS:[i32;5]=[REMOVE,UP,DOWN,APPLY,CANCEL];

unsafe fn submit(hwnd:HWND,id:i32){
    let list=GetDlgItem(hwnd,LIST);
    let revision=GetWindowLongPtrW(list,GWLP_USERDATA) as usize;
    let selected=SendMessageW(list,LB_GETCURSEL,0,0);
    if revision>0 && revision<=(usize::MAX>>16){
        PostMessageW(hwnd,ACTION,(revision<<16)|(id as usize),selected);
    }
}

unsafe extern "system" fn wnd(hwnd:HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT{
    let theme=GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const Theme;
    match msg{
        WM_NCCREATE=>{
            let p=&*(l as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd,GWLP_USERDATA,p.lpCreateParams as isize);
        }
        WM_NCDESTROY=>{SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);}
        WM_COMMAND=>{
            let id=(w&0xffff) as i32;
            if BUTTONS.contains(&id) && (w>>16) as u16==BN_CLICKED as u16
                && l as HWND==GetDlgItem(hwnd,id){
                submit(hwnd,id);
            }
            return 0;
        }
        WM_ERASEBKGND if !theme.is_null()=>{
            let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);
            FillRect(w as HDC,&r,if high_contrast(){GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush});
            return 1;
        }
        WM_CTLCOLORSTATIC|WM_CTLCOLORLISTBOX if !theme.is_null()=>{
            let dc=w as HDC;
            let hc=high_contrast();
            SetTextColor(dc,if hc{GetSysColor(COLOR_WINDOWTEXT)}else{(*theme).fg});
            SetBkColor(dc,if hc{GetSysColor(COLOR_WINDOW)}else{(*theme).bg});
            return (if hc{GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush}) as LRESULT;
        }
        WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{
            InvalidateRect(hwnd,null(),1);
            for id in [TITLE,LIST,STATUS,REMOVE,UP,DOWN,APPLY,CANCEL]{
                let h=GetDlgItem(hwnd,id);if !h.is_null(){InvalidateRect(h,null(),1);}
            }
        }
        WM_SIZE=>{PostMessageW(hwnd,RESIZE,0,0);return 0;}
        WM_DPICHANGED=>{
            let r=&*(l as *const RECT);
            SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
            PostMessageW(hwnd,DPI,0,0);
            return 0;
        }
        WM_CLOSE=>{DestroyWindow(hwnd);return 0;}
        // No PostQuitMessage: only this owned modal window is closing.
        _=>{}
    }
    DefWindowProcW(hwnd,msg,w,l)
}

unsafe fn layout(hwnd:HWND,percent:u16)->Result<(),String>{
    let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);
    let dpi=GetDpiForWindow(hwnd).max(96);
    let inset=dip(16,dpi);
    let gap=dip(8,dpi);
    let width=(r.right-inset*2).max(1);
    let title=text_dip(24,dpi,percent);
    let status=text_dip(48,dpi,percent);
    let button=text_dip(30,dpi,percent);
    let row2=r.bottom-inset-button;
    let row1=row2-gap-button;
    let status_y=row1-gap-status;
    let list_y=inset+title+gap;
    if status_y<=list_y {
        return Err("Work area is too small for the selected pin-editor text scale.".into());
    }
    for (id,x,y,w,h) in [
        (TITLE,inset,inset,width,title),(LIST,inset,list_y,width,status_y-gap-list_y),
        (STATUS,inset,status_y,width,status),
    ]{
        if MoveWindow(GetDlgItem(hwnd,id),x,y,w.max(1),h.max(1),1)==0{return Err("Pin-editor layout failed.".into());}
    }
    for (i,id) in [REMOVE,UP,DOWN].into_iter().enumerate(){
        let available=(width-gap*2).max(3);
        let x=inset+available*i as i32/3+gap*i as i32;
        let w=available*(i as i32+1)/3-available*i as i32/3;
        if MoveWindow(GetDlgItem(hwnd,id),x,row1,w.max(1),button,1)==0{return Err("Pin-editor layout failed.".into());}
    }
    let half=(width-gap).max(2)/2;
    if MoveWindow(GetDlgItem(hwnd,APPLY),inset,row2,half,button,1)==0
        || MoveWindow(GetDlgItem(hwnd,CANCEL),inset+half+gap,row2,(width-gap-half).max(1),button,1)==0{
        return Err("Pin-editor controls could not be positioned.".into());
    }
    Ok(())
}

unsafe fn refresh(list:HWND,status:HWND,book:&PinBook,live:&LiveCatalog<'_>,notice:&str,
    selected:usize,revision:&mut usize)->Result<(),String>{
    *revision=revision.checked_add(1).filter(|n|*n<=(isize::MAX as usize>>16)).ok_or("Pin-editor revision exhausted")?;
    SetWindowLongPtrW(list,GWLP_USERDATA,*revision as isize);
    if GetWindowLongPtrW(list,GWLP_USERDATA)!=*revision as isize{return Err("Pin-editor revision binding failed.".into());}
    SendMessageW(list,WM_SETREDRAW,0,0);
    SendMessageW(list,LB_RESETCONTENT,0,0);
    let mut missing=0usize;
    for (i,pin) in book.pins().iter().enumerate(){
        let stale=live.resolve(pin).is_none();
        if stale{missing+=1;}
        let label=wide(format!("{}{}",if stale{"[Missing]  "}else{""},pin.display_label()));
        if SendMessageW(list,LB_ADDSTRING,0,label.as_ptr() as isize)!=i as isize {
            SendMessageW(list,LB_RESETCONTENT,0,0);
            SendMessageW(list,WM_SETREDRAW,1,0);
            return Err("Could not display pin identities.".into());
        }
    }
    if !book.pins().is_empty(){SendMessageW(list,LB_SETCURSEL,selected.min(book.pins().len()-1),0);}
    SendMessageW(list,WM_SETREDRAW,1,0);InvalidateRect(list,null(),1);
    let caption=wide(format!("{} pins, {} missing. Remove or reorder, then Apply.\n{notice}",book.pins().len(),missing));
    SetWindowTextW(status,caption.as_ptr());
    Ok(())
}

struct Owner{parent:HWND,focus:HWND,was_enabled:bool}
impl Owner{
    unsafe fn disable(parent:HWND)->Self{
        let focus=GetFocus();
        let was_enabled=IsWindowEnabled(parent)!=0;
        if was_enabled{EnableWindow(parent,0);}
        Self{parent,focus,was_enabled}
    }
}
impl Drop for Owner{
    fn drop(&mut self){
        unsafe{
            if self.was_enabled && IsWindow(self.parent)!=0{
                EnableWindow(self.parent,1);
                if GetForegroundWindow()==self.parent&&IsWindow(self.focus)!=0
                    &&(self.focus==self.parent||IsChild(self.parent,self.focus)!=0){
                    SetFocus(self.focus);
                }
            }
        }
    }
}

pub(super) unsafe fn edit(parent:HWND,theme:&Theme,cfg:&hoek_config::LauncherConfig,
    mut working:PinBook,live:&LiveCatalog<'_>,notice:&str)->Result<Option<PinBook>,String>{
    let class=wide(CLASS);
    let hinst=GetModuleHandleW(null());
    let wc=WNDCLASSW{lpfnWndProc:Some(wnd),hInstance:hinst,lpszClassName:class.as_ptr(),
        hCursor:LoadCursorW(null_mut(),IDC_ARROW),..std::mem::zeroed()};
    if RegisterClassW(&wc)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return Err("Cannot register pin editor.".into());}
    let monitor=MonitorFromWindow(parent,MONITOR_DEFAULTTONEAREST);
    let mut mi:MONITORINFO=std::mem::zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor,&mut mi)==0{return Err("No work area for pin editor.".into());}
    let work=mi.rcWork;
    let h=CreateWindowExW(WS_EX_DLGMODALFRAME,class.as_ptr(),wide("Hoek · Manage pins").as_ptr(),
        WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN,work.left,work.top,32,32,parent,
        null_mut(),hinst,(theme as *const Theme).cast());
    if h.is_null(){return Err("Cannot create pin editor.".into());}
    let mut _owner:Option<Owner>=None;
    let mut font;
    let _window=Window(h);
    let dpi=GetDpiForWindow(h).max(96);
    let p=cfg.text_scale_percent;
    let extra=(p.saturating_sub(100) as i32)*2;
    let width=dip(620+extra,dpi).min(work.right-work.left);
    let height=dip(480+extra,dpi).min(work.bottom-work.top);
    if width<text_dip(290,dpi,p)||height<text_dip(200,dpi,p){
        return Err("Work area is too small for the pin editor at this text scale.".into());
    }
    if SetWindowPos(h,null_mut(),work.left+(work.right-work.left-width)/2,
        work.top+(work.bottom-work.top-height)/2,width,height,SWP_NOZORDER|SWP_NOACTIVATE)==0{
        return Err("Cannot size pin editor.".into());
    }
    let corner:i32=1;
    DwmSetWindowAttribute(h,33,(&corner as *const i32).cast(),4);
    let title=control(h,"STATIC","Pinned shortcuts (missing entries never launch)",TITLE,0)?;
    let list=control(h,"LISTBOX","Pinned shortcut identities",LIST,WS_TABSTOP|WS_VSCROLL|WS_BORDER|LBS_NOTIFY as u32|LBS_NOINTEGRALHEIGHT as u32)?;
    let status=control(h,"STATIC","",STATUS,0)?;
    let remove=control(h,"BUTTON","Remove",REMOVE,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
    let up=control(h,"BUTTON","Move up",UP,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
    let down=control(h,"BUTTON","Move down",DOWN,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
    let apply=control(h,"BUTTON","Apply",APPLY,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
    let cancel=control(h,"BUTTON","Cancel",CANCEL,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
    let controls=[title,list,status,remove,up,down,apply,cancel];
    font=scale_font(h,&controls,cfg)?;
    layout(h,p)?;
    let mut revision=0usize;
    refresh(list,status,&working,live,notice,0,&mut revision)?;
    _owner=Some(Owner::disable(parent));
    ShowWindow(h,SW_SHOW);
    SetActiveWindow(h);SetFocus(list);
    let order=[list,remove,up,down,apply,cancel];
    let mut msg:MSG=std::mem::zeroed();
    while IsWindow(h)!=0{
        // Filter this modal's window tree so pending parent WM_APP/DPI messages
        // remain queued for the normal launcher loop, rather than disappearing.
        let result=GetMessageW(&mut msg,h,0,0);
        if result<0{return Err("Pin-editor message loop failed.".into());}
        if result==0{PostQuitMessage(msg.wParam as i32);return Ok(None);}
        let key=if msg.message==WM_KEYDOWN{msg.wParam as u16}else{0};
        if key==VK_ESCAPE{return Ok(None);}
        if key==VK_TAB{
            let i=order.iter().position(|&x|x==GetFocus()).unwrap_or(0);
            let back=GetKeyState(VK_SHIFT as i32)<0;
            SetFocus(order[if back{(i+order.len()-1)%order.len()}else{(i+1)%order.len()}]);
            continue;
        }
        if key==VK_RETURN{
            // Enter on a list item never launches it. Explicit Apply has its
            // own focusable button; auto-repeated Return is ignored.
            if (msg.lParam as usize&(1usize<<30))==0{
                let id=GetDlgCtrlID(GetFocus());
                if BUTTONS.contains(&id){submit(h,id);}
            }
            continue;
        }
        if msg.hwnd==h && msg.message==DPI{
            font=scale_font(h,&controls,cfg)?;layout(h,p)?;continue;
        }
        if msg.hwnd==h && msg.message==RESIZE{layout(h,p)?;continue;}
        if msg.hwnd==h && msg.message==ACTION{
            if msg.wParam>>16!=revision{continue;}
            let action=(msg.wParam&0xffff) as i32;
            if action==APPLY{return Ok(Some(working));}
            if action==CANCEL{return Ok(None);}
            let index=msg.lParam as usize;
            if let Some(id)=working.pins().get(index).cloned(){
                let next=match action{
                    REMOVE if working.remove(&id)=>Some(index),
                    UP if index>0 && working.move_pin(&id,index-1)=>Some(index-1),
                    DOWN if index+1<working.pins().len() && working.move_pin(&id,index+1)=>Some(index+1),
                    _=>None,
                };
                if let Some(next)=next{
                    refresh(list,status,&working,live,notice,next,&mut revision)?;
                    SetFocus(list);
                }
            }
            continue;
        }
        TranslateMessage(&msg);DispatchMessageW(&msg);
    }
    Ok(None)
}
