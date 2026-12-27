//! Future native hotkey editor: literal chord input and explicit preview/apply.
//! No global key capture, RegisterHotKey, hook installation or session changes.
use super::{control,dip,high_contrast,shortcut,verified_controller,wide,Font,Theme,Window};
use hoek_config::{Binding,HotkeyEdit,HotkeyEditor,HotkeyPreview,HotkeyRow};
use std::path::Path;
use std::ptr::{null,null_mut};
use windows_sys::Win32::{
    Foundation::*,Graphics::{Dwm::DwmSetWindowAttribute,Gdi::*},System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*,Input::KeyboardAndMouse::*,WindowsAndMessaging::*},
};

const CLASS:&str="HoekHotkeyEditorWindow";
const HEADER:i32=401;
const ACTIONS:i32=402;
const INFO:i32=403;
const LABEL:i32=404;
const CHORD:i32=405;
const SET:i32=406;
const DISABLE:i32=407;
const RESET:i32=408;
const REFRESH:i32=409;
const APPLY:i32=410;
const CANCEL:i32=411;
const CLICK:u32=WM_APP+71;
const SELECT:u32=WM_APP+72;
const EDIT_CHANGED:u32=WM_APP+73;
const RESIZE:u32=WM_APP+74;
const DPI:u32=WM_APP+75;
const BUTTONS:[i32;6]=[SET,DISABLE,RESET,REFRESH,APPLY,CANCEL];

fn binding_text(binding:Option<&Binding>)->String{
    binding.map(|b|shortcut(b.modifiers,b.vk)).unwrap_or_else(||"Disabled".into())
}
fn unpack(packed:usize)->Option<String>{
    if packed==0{return None;}
    let mods=packed>>16;
    let key=packed&0xffff;
    if mods&!31!=0 || key==0 || key>0xff{return None;}
    Some(shortcut(mods as u32,key as u32))
}

fn active_status(exe:&Path,action:&str)->String{
    let h=match verified_controller(exe){
        Ok(None)=>return "Active session: inactive.".into(),
        Err(())=>return "Active session: another or unverified controller; not read.".into(),
        Ok(Some(h))=>h,
    };
    unsafe{
        let mut pid=0u32;
        GetWindowThreadProcessId(h,&mut pid);
        if pid==0{return "Active session: status unavailable.".into();}
        let requested=GetPropW(h,wide(format!("Hoek.HotkeyRequested.{action}")).as_ptr()) as usize;
        let accepted=GetPropW(h,wide(format!("Hoek.Hotkey.{action}")).as_ptr()) as usize;
        // The controller can exit while the editor is open. Do not attribute
        // a recycled HWND's properties to the verified Hoek session.
        let mut after=0u32;
        GetWindowThreadProcessId(h,&mut after);
        if pid!=after || verified_controller(exe).ok().flatten()!=Some(h){
            return "Active session: changed; Refresh status.".into();
        }
        let requested_label=unpack(requested).unwrap_or_else(||"not reported".into());
        let accepted_label=unpack(accepted).unwrap_or_else(||{
            if requested!=0 && accepted==0{"unavailable".into()}else{"not reported".into()}
        });
        let fallback=if requested!=0 && accepted!=0 && requested!=accepted{" (fallback)"}else{""};
        format!("Active requested: {requested_label}\r\nActive accepted: {accepted_label}{fallback}\r\nAccepted does not prove interactive delivery.")
    }
}

unsafe fn get_text(h:HWND)->String{
    let mut buf=vec![0u16;GetWindowTextLengthW(h).max(0) as usize+1];
    let len=GetWindowTextW(h,buf.as_mut_ptr(),buf.len() as i32);
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}
unsafe fn put(h:HWND,text:&str){SetWindowTextW(h,wide(text).as_ptr());}
unsafe fn selected(list:HWND,len:usize)->Option<usize>{
    let row=SendMessageW(list,LB_GETCURSEL,0,0);
    (row>=0 && (row as usize)<len).then_some(row as usize)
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
            let event=(w>>16) as u16;
            if l as HWND!=GetDlgItem(hwnd,id){return 0;}
            if id==ACTIONS && event==LBN_SELCHANGE as u16{PostMessageW(hwnd,SELECT,0,0);}
            else if id==CHORD && event==EN_CHANGE as u16{PostMessageW(hwnd,EDIT_CHANGED,0,0);}
            else if BUTTONS.contains(&id)&&event==BN_CLICKED as u16{PostMessageW(hwnd,CLICK,id as WPARAM,0);}
            return 0;
        }
        WM_ERASEBKGND if !theme.is_null()=>{
            let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);
            FillRect(w as HDC,&r,if high_contrast(){GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush});
            return 1;
        }
        WM_CTLCOLORSTATIC|WM_CTLCOLOREDIT|WM_CTLCOLORLISTBOX if !theme.is_null()=>{
            let dc=w as HDC;
            let hc=high_contrast();
            SetTextColor(dc,if hc{GetSysColor(COLOR_WINDOWTEXT)}else{(*theme).fg});
            SetBkColor(dc,if hc{GetSysColor(COLOR_WINDOW)}else{(*theme).bg});
            return (if hc{GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush}) as LRESULT;
        }
        WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{
            InvalidateRect(hwnd,null(),1);
            for id in HEADER..=CANCEL{let h=GetDlgItem(hwnd,id);if !h.is_null(){InvalidateRect(h,null(),1);}}
        }
        WM_SIZE=>{PostMessageW(hwnd,RESIZE,0,0);return 0;}
        WM_DPICHANGED=>{
            let r=&*(l as *const RECT);
            SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
            PostMessageW(hwnd,DPI,0,0);return 0;
        }
        WM_CLOSE=>{DestroyWindow(hwnd);return 0;}
        // This is an owned modal, not the application window; no WM_QUIT.
        _=>{}
    }
    DefWindowProcW(hwnd,msg,w,l)
}

unsafe fn font(hwnd:HWND)->Font{
    let mut metrics:NONCLIENTMETRICSW=std::mem::zeroed();
    metrics.cbSize=std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
    let f=if SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS,metrics.cbSize,
        (&mut metrics as *mut NONCLIENTMETRICSW).cast(),0,GetDpiForWindow(hwnd).max(96))!=0{
        CreateFontIndirectW(&metrics.lfMessageFont)
    }else{null_mut()};
    let use_font=if f.is_null(){GetStockObject(DEFAULT_GUI_FONT)}else{f};
    for id in HEADER..=CANCEL{
        let h=GetDlgItem(hwnd,id);if !h.is_null(){SendMessageW(h,WM_SETFONT,use_font as WPARAM,1);}
    }
    Font(f)
}

unsafe fn layout(hwnd:HWND)->Result<(),String>{
    let dpi=GetDpiForWindow(hwnd).max(96);
    let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);
    let edge=dip(14,dpi);let gap=dip(8,dpi);
    let width=(r.right-edge*2).max(1);
    let head_h=dip(42,dpi);
    let button_h=dip(32,dpi);
    let main_y=edge+head_h+gap;
    let bottom_y=r.bottom-edge-button_h;
    let main_h=bottom_y-gap-main_y;
    // A scrollable action list and information pane remain useful on a
    // high-DPI laptop. Never shrink controls to unreadable zero-height slots.
    let left_w=(width*36/100).max(dip(145,dpi)).min(width-gap-dip(240,dpi));
    let right_x=edge+left_w+gap;
    let right_w=width-left_w-gap;
    let literal_h=dip(20,dpi);
    let edit_h=dip(30,dpi);
    let preview_y=main_y+main_h-button_h;
    let chord_y=preview_y-gap-edit_h;
    let label_y=chord_y-literal_h;
    let info_h=label_y-main_y-gap;
    if left_w<dip(140,dpi)||right_w<dip(226,dpi)||info_h<dip(48,dpi)||main_h<=0{
        return Err("Work area is too small for the Hotkeys editor; use Open config to edit the file manually.".into());
    }
    let move_control=|id,x,y,w,h|->Result<(),String>{
        if MoveWindow(GetDlgItem(hwnd,id),x,y,w,h,1)==0{Err("Hotkeys editor layout failed.".into())}else{Ok(())}
    };
    move_control(HEADER,edge,edge,width,head_h)?;
    move_control(ACTIONS,edge,main_y,left_w,main_h)?;
    move_control(INFO,right_x,main_y,right_w,info_h)?;
    move_control(LABEL,right_x,label_y,right_w,literal_h)?;
    move_control(CHORD,right_x,chord_y,right_w,edit_h)?;
    let available=(right_w-gap*3).max(4);
    for (i,id) in [SET,DISABLE,RESET,REFRESH].into_iter().enumerate(){
        let i=i as i32;
        move_control(id,right_x+available*i/4+gap*i,preview_y,
            (available*(i+1)/4-available*i/4).max(1),button_h)?;
    }
    let half=(width-gap).max(2)/2;
    move_control(APPLY,edge,bottom_y,half,button_h)?;
    move_control(CANCEL,edge+half+gap,bottom_y,(width-gap-half).max(1),button_h)?;
    Ok(())
}

struct Owner{parent:HWND,focus:HWND,was_enabled:bool}
impl Owner{
    unsafe fn disable(parent:HWND)->Self{
        let focus=GetFocus();let was_enabled=IsWindowEnabled(parent)!=0;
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

fn details(row:&HotkeyRow,exe:&Path)->String{
    let stored=match row.stored_override.as_deref(){
        None=>"Inherited (no explicit override)".into(),
        Some("")=>"Explicitly disabled".into(),
        Some(value)=>value.to_string(),
    };
    let next=row.effective_text.clone().unwrap_or_else(||binding_text(row.effective.as_ref()));
    let protected=if row.protected_native{"\r\nThis native Windows chord is protected; choose a different chord."}else{""};
    format!("Action: {}\r\nStored literal: {stored}\r\nNext activation: {next}{protected}\r\n\r\n{}",
        row.action,active_status(exe,&row.action))
}
fn preview_text(preview:&HotkeyPreview,operation:&str,literal:&str)->String{
    let before=binding_text(preview.before());
    let after=binding_text(preview.after());
    let intent=match operation{
        "Set"=>format!("Set literal: {literal}"),
        "Disable"=>"Disable this optional action".into(),
        "Reset"=>"Reset: remove this action's explicit override/comment and inherit profile defaults".into(),
        _=>"Edit".into(),
    };
    let mut text=format!("\r\n\r\nPREVIEW · {}\r\n{intent}\r\nBefore: {before}\r\nAfter: {after}",preview.action());
    if !preview.materialized_actions().is_empty(){
        text.push_str("\r\nTo preserve existing effective bindings, Apply also records these inherited legacy defaults: ");
        text.push_str(&preview.materialized_actions().join(", "));
        text.push_str(". No unrelated effective action changes.");
    }
    text.push_str(if preview.changed(){"\r\nApply saves this preview for the next activation; active session unchanged."}
        else{"\r\nNo change; nothing to save."});
    text
}

struct Pending{
    row:usize,
    literal:String,
    operation:&'static str,
    preview:HotkeyPreview,
}
unsafe fn show_info(info:HWND,row:&HotkeyRow,exe:&Path,extra:&str,scroll_end:bool){
    let text=format!("{}{extra}",details(row,exe));
    put(info,&text);
    if scroll_end{
        // EM_SETSEL/EM_SCROLLCARET only move the read-only information pane,
        // not keyboard focus or system input.
        let end=GetWindowTextLengthW(info).max(0);
        SendMessageW(info,0x00b1,end as usize,end as isize);
        SendMessageW(info,0x00b7,0,0);
    }
}
unsafe fn choose(hwnd:HWND,rows:&[HotkeyRow],exe:&Path,index:usize){
    let row=&rows[index];
    let chord=GetDlgItem(hwnd,CHORD);
    put(chord,row.stored_override.as_deref().unwrap_or(""));
    let disabled=GetDlgItem(hwnd,DISABLE);
    EnableWindow(disabled,(row.action!="quit") as BOOL);
    EnableWindow(GetDlgItem(hwnd,APPLY),0);
    show_info(GetDlgItem(hwnd,INFO),row,exe,
        "\r\n\r\nEnter a literal chord, then Set to preview it. Disable/Reset also preview only. Apply writes the validated change.",false);
}

pub(super) unsafe fn run(parent:HWND,theme:&Theme,explicit:Option<&Path>,exe:&Path)->Result<bool,String>{
    // Open/rows/preview are strictly read-only; only explicit Apply can save.
    let mut editor=HotkeyEditor::open(explicit).map_err(|e|e.to_string())?;
    let rows=editor.rows().map_err(|e|e.to_string())?;
    if rows.is_empty(){return Err("No configurable hotkey actions.".into());}
    let class=wide(CLASS);
    let hinst=GetModuleHandleW(null());
    let wc=WNDCLASSW{lpfnWndProc:Some(wnd),hInstance:hinst,lpszClassName:class.as_ptr(),
        hCursor:LoadCursorW(null_mut(),IDC_ARROW),..std::mem::zeroed()};
    if RegisterClassW(&wc)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return Err("Cannot register Hotkeys editor.".into());}
    let monitor=MonitorFromWindow(parent,MONITOR_DEFAULTTONEAREST);
    let mut mi:MONITORINFO=std::mem::zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor,&mut mi)==0{return Err("No monitor work area.".into());}
    let work=mi.rcWork;
    let h=CreateWindowExW(WS_EX_DLGMODALFRAME,class.as_ptr(),wide("Hoek · Hotkeys").as_ptr(),
        WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN,work.left,work.top,32,32,parent,
        null_mut(),hinst,(theme as *const Theme).cast());
    if h.is_null(){return Err("Cannot create Hotkeys editor.".into());}
    let mut _owner:Option<Owner>=None;
    let mut _font;
    let _window=Window(h);
    let dpi=GetDpiForWindow(h).max(96);
    let width=dip(760,dpi).min(work.right-work.left);
    let height=dip(540,dpi).min(work.bottom-work.top);
    if SetWindowPos(h,null_mut(),work.left+(work.right-work.left-width)/2,
        work.top+(work.bottom-work.top-height)/2,width,height,SWP_NOZORDER|SWP_NOACTIVATE)==0{
        return Err("Cannot size Hotkeys editor.".into());
    }
    let square:i32=1;
    DwmSetWindowAttribute(h,33,(&square as *const i32).cast(),4);
    let profile=match editor.profile(){
        hoek_config::KeyboardProfile::Stock=>"Stock",
        hoek_config::KeyboardProfile::HoekMod=>"Hoek Mod (left Win)",
        hoek_config::KeyboardProfile::F24Mod=>"F24 Mod",
    };
    control(h,HEADER,"STATIC",&format!("Hotkeys · next activation\r\nProfile: {profile}   ·   Mod: {}   ·   literal text only; no key capture",editor.modifier()),0)?;
    let list=control(h,ACTIONS,"LISTBOX","Hotkey actions",WS_TABSTOP|WS_BORDER|WS_VSCROLL|LBS_NOTIFY as u32|LBS_NOINTEGRALHEIGHT as u32)?;
    let info=control(h,INFO,"EDIT","",WS_TABSTOP|WS_BORDER|WS_VSCROLL|ES_MULTILINE as u32|ES_READONLY as u32|ES_AUTOVSCROLL as u32)?;
    control(h,LABEL,"STATIC","Literal chord (e.g. Mod+Left); buttons preview.",0)?;
    let chord=control(h,CHORD,"EDIT","",WS_TABSTOP|WS_BORDER|ES_AUTOHSCROLL as u32)?;
    SendMessageW(chord,0x00c5,128,0); // EM_SETLIMITTEXT; config also bounds bytes.
    SendMessageW(chord,0x1501,0,wide("Mod+Left").as_ptr() as isize);
    for (id,label) in [(SET,"Set"),(DISABLE,"Disable"),(RESET,"Reset"),(REFRESH,"Refresh"),(APPLY,"Apply"),(CANCEL,"Cancel")]{
        control(h,id,"BUTTON",label,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
    }
    for (i,row) in rows.iter().enumerate(){
        let configured=row.effective_text.as_deref().unwrap_or("Disabled");
        let label=wide(format!("{}  ·  {configured}",row.action.replace('-'," ")));
        if SendMessageW(list,LB_ADDSTRING,0,label.as_ptr() as isize)!=i as isize{
            return Err("Cannot display hotkey action list.".into());
        }
    }
    SendMessageW(list,LB_SETCURSEL,0,0);
    let mut row_index=0usize;
    let mut pending:Option<Pending>=None;
    choose(h,&rows,exe,row_index);
    _font=font(h);layout(h)?;
    _owner=Some(Owner::disable(parent));
    ShowWindow(h,SW_SHOW);SetActiveWindow(h);SetFocus(list);
    let order=[ACTIONS,INFO,CHORD,SET,DISABLE,RESET,REFRESH,APPLY,CANCEL];
    let mut msg:MSG=std::mem::zeroed();
    while IsWindow(h)!=0{
        // Keep the parent hub's posted updates/timers queued while modal.
        let result=GetMessageW(&mut msg,h,0,0);
        if result<0{return Err("Hotkeys editor message loop failed.".into());}
        if result==0{PostQuitMessage(msg.wParam as i32);return Ok(false);}
        let key=if msg.message==WM_KEYDOWN{msg.wParam as u16}else{0};
        if key==VK_ESCAPE{return Ok(false);}
        if key==VK_TAB{
            let i=order.iter().position(|&id|GetDlgItem(h,id)==GetFocus()).unwrap_or(0);
            let back=GetKeyState(VK_SHIFT as i32)<0;
            for step in 1..=order.len(){
                let j=if back{(i+order.len()-step)%order.len()}else{(i+step)%order.len()};
                let target=GetDlgItem(h,order[j]);
                if IsWindowEnabled(target)!=0{SetFocus(target);break;}
            }
            continue;
        }
        if key==VK_RETURN && msg.hwnd!=info{
            if (msg.lParam as usize&(1usize<<30))==0{
                let id=GetDlgCtrlID(GetFocus());
                // Enter in the literal edit previews, never commits.
                if id==CHORD{PostMessageW(h,CLICK,SET as WPARAM,0);}
                else if BUTTONS.contains(&id)&&IsWindowEnabled(GetFocus())!=0{
                    PostMessageW(h,CLICK,id as WPARAM,0);
                }
            }
            continue;
        }
        if msg.hwnd==h && msg.message==DPI{_font=font(h);layout(h)?;continue;}
        if msg.hwnd==h && msg.message==RESIZE{layout(h)?;continue;}
        if msg.hwnd==h && msg.message==SELECT{
            if let Some(i)=selected(list,rows.len()){
                if i!=row_index{row_index=i;pending=None;choose(h,&rows,exe,row_index);}
            }
            continue;
        }
        if msg.hwnd==h && msg.message==EDIT_CHANGED{
            if pending.as_ref().is_some_and(|p|p.literal!=get_text(chord)){
                pending=None;EnableWindow(GetDlgItem(h,APPLY),0);
                show_info(info,&rows[row_index],exe,"\r\n\r\nLiteral changed. Preview the edit again.",true);
            }
            continue;
        }
        if msg.hwnd==h && msg.message==CLICK{
            let id=msg.wParam as i32;
            if id==CANCEL{return Ok(false);}
            let Some(current)=selected(list,rows.len()) else{continue;};
            if current!=row_index{
                // A selection notification may be queued behind the action.
                // Never preview/apply the old row against a new selection.
                row_index=current;pending=None;choose(h,&rows,exe,row_index);continue;
            }
            let row=&rows[row_index];
            let literal=get_text(chord);
            if id==APPLY{
                let Some(candidate)=pending.take() else{continue;};
                EnableWindow(GetDlgItem(h,APPLY),0);
                if candidate.row!=current || candidate.literal!=literal || !candidate.preview.changed(){
                    show_info(info,row,exe,"\r\n\r\nSelection or literal changed. Preview again before Apply.",true);
                    continue;
                }
                match editor.apply(candidate.preview){
                    Ok(())=>return Ok(true),
                    Err(e)=>{
                        show_info(info,row,exe,&format!("\r\n\r\nAPPLY FAILED: {e}\r\nNo automatic retry. Cancel and reopen Hotkeys if the config changed."),true);
                    }
                }
                continue;
            }
            if id==REFRESH{
                let extra=pending.as_ref().map(|p|preview_text(&p.preview,p.operation,&p.literal)).unwrap_or_else(||"\r\n\r\nActive status refreshed; no changes made.".into());
                show_info(info,row,exe,&extra,true);continue;
            }
            let (operation,edit)=match id{
                SET=>("Set",HotkeyEdit::Set{action:row.action.clone(),chord:literal.clone()}),
                DISABLE=>("Disable",HotkeyEdit::Disable{action:row.action.clone()}),
                RESET=>("Reset",HotkeyEdit::Reset{action:row.action.clone()}),
                _=>continue,
            };
            pending=None;EnableWindow(GetDlgItem(h,APPLY),0);
            match editor.preview(edit){
                Ok(preview)=>{
                    let changed=preview.changed();
                    show_info(info,row,exe,&preview_text(&preview,operation,&literal),true);
                    if changed{
                        pending=Some(Pending{row:current,literal,operation,preview});
                        EnableWindow(GetDlgItem(h,APPLY),1);
                    }
                }
                Err(e)=>show_info(info,row,exe,&format!("\r\n\r\nINVALID EDIT: {e}\r\nNo changes made."),true),
            }
            continue;
        }
        TranslateMessage(&msg);DispatchMessageW(&msg);
    }
    Ok(false)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn packed_chords_are_bounded_and_not_inferred(){
        assert_eq!(unpack(0),None);
        assert_eq!(unpack((16usize<<16)|0x44),Some("Hoek+D".into()));
        assert_eq!(unpack((8usize<<16)|0x25),Some("Win+Left".into()));
        assert_eq!(unpack((32usize<<16)|0x44),None);
        assert_eq!(unpack((8usize<<16)|0x100),None);
        assert_eq!(unpack(8usize<<16),None);
    }
}
