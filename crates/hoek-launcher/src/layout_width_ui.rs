//! Future layout-width selection editor, only for a manager build that
//! consumes the effective named/default monitor layout. No live movement,
//! monitor queries, hotkey, OSC, or arbitrary TOML editing from this modal.
use super::{control,dip,high_contrast,wide,Font,Theme,Window};
use hoek_config::{LayoutWidthEditor,LayoutWidthOption,LayoutWidthPreview,LayoutWidthSelection};
use std::path::Path;
use std::ptr::{null,null_mut};
use windows_sys::Win32::{
    Foundation::*,Graphics::{Dwm::DwmSetWindowAttribute,Gdi::*},System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*,Input::KeyboardAndMouse::*,WindowsAndMessaging::*},
};

const CLASS:&str="HoekLayoutWidthEditorWindow";
const HEADER:i32=501;
const OPTIONS:i32=502;
const INFO:i32=503;
const PREVIEW:i32=504;
const APPLY:i32=505;
const CANCEL:i32=506;
const CLICK:u32=WM_APP+81;
const SELECT:u32=WM_APP+82;
const RESIZE:u32=WM_APP+83;
const DPI:u32=WM_APP+84;
const BUTTONS:[i32;3]=[PREVIEW,APPLY,CANCEL];

#[derive(Clone,Debug,Eq,PartialEq)]
struct Choice{
    selection:LayoutWidthSelection,
    label:String,
}
fn choices(baseline:u8,options:Vec<LayoutWidthOption>)->Vec<Choice>{
    let mut rows=vec![Choice{selection:LayoutWidthSelection::NumericBaseline,
        label:format!("Numeric baseline · {baseline}% (reset)") }];
    rows.extend(options.into_iter().map(|option|Choice{
        label:format!("{} · {}% ({})",option.name,option.width_percent,if option.builtin{"built-in"}else{"custom"}),
        selection:LayoutWidthSelection::Preset(option.name),
    }));
    rows
}
fn selection_label(s:&LayoutWidthSelection)->String{
    match s{
        LayoutWidthSelection::NumericBaseline=>"Saved numeric baseline".into(),
        LayoutWidthSelection::Preset(name)=>format!("Named preset: {name}"),
    }
}

unsafe fn selected(list:HWND,count:usize)->Option<usize>{
    let index=SendMessageW(list,LB_GETCURSEL,0,0);
    (index>=0&&(index as usize)<count).then_some(index as usize)
}
unsafe fn put(info:HWND,text:&str,scroll_end:bool){
    SetWindowTextW(info,wide(text).as_ptr());
    if scroll_end{
        let end=GetWindowTextLengthW(info).max(0);
        SendMessageW(info,0x00b1,end as usize,end as isize); // EM_SETSEL
        SendMessageW(info,0x00b7,0,0); // EM_SCROLLCARET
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
            let event=(w>>16) as u16;
            if l as HWND!=GetDlgItem(hwnd,id){return 0;}
            if id==OPTIONS&&event==LBN_SELCHANGE as u16{PostMessageW(hwnd,SELECT,0,0);}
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
            for id in HEADER..=CANCEL{let child=GetDlgItem(hwnd,id);if !child.is_null(){InvalidateRect(child,null(),1);}}
        }
        WM_SIZE=>{PostMessageW(hwnd,RESIZE,0,0);return 0;}
        WM_DPICHANGED=>{
            let r=&*(l as *const RECT);
            SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
            PostMessageW(hwnd,DPI,0,0);return 0;
        }
        WM_CLOSE=>{DestroyWindow(hwnd);return 0;}
        // This is an owned modal; never quit the control hub's message loop.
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
        let child=GetDlgItem(hwnd,id);if !child.is_null(){SendMessageW(child,WM_SETFONT,use_font as WPARAM,1);}
    }
    Font(f)
}

unsafe fn layout(hwnd:HWND)->Result<(),String>{
    let dpi=GetDpiForWindow(hwnd).max(96);
    let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);
    let edge=dip(14,dpi);let gap=dip(8,dpi);
    let width=(r.right-edge*2).max(1);
    let header=dip(44,dpi);let button=dip(34,dpi);
    let y=edge+header+gap;
    let bottom=r.bottom-edge-button;
    let content_h=bottom-gap-y;
    let left=(width*42/100).max(dip(140,dpi)).min(width-gap-dip(180,dpi));
    let right=width-left-gap;
    if left<dip(140,dpi)||right<dip(180,dpi)||content_h<dip(70,dpi){
        return Err("Work area is too small for the layout-width editor; use Open config to edit the file manually.".into());
    }
    let move_control=|id:i32,x:i32,y:i32,w:i32,h:i32|->Result<(),String>{
        if MoveWindow(GetDlgItem(hwnd,id),x,y,w.max(1),h.max(1),1)==0{
            Err("Layout-width editor layout failed.".into())
        }else{Ok(())}
    };
    move_control(HEADER,edge,edge,width,header)?;
    move_control(OPTIONS,edge,y,left,content_h)?;
    move_control(INFO,edge+left+gap,y,right,content_h)?;
    let available=(width-gap*2).max(3);
    for (i,id) in BUTTONS.into_iter().enumerate(){
        let i=i as i32;
        move_control(id,edge+available*i/3+gap*i,bottom,
            available*(i+1)/3-available*i/3,button)?;
    }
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
            if self.was_enabled&&IsWindow(self.parent)!=0{
                EnableWindow(self.parent,1);
                if GetForegroundWindow()==self.parent&&IsWindow(self.focus)!=0
                    &&(self.focus==self.parent||IsChild(self.parent,self.focus)!=0){
                    SetFocus(self.focus);
                }
            }
        }
    }
}

fn current_info(editor:&LayoutWidthEditor,current:&LayoutWidthPreview)->String{
    let before=current.before();
    format!("CURRENT CONFIG · next activation\r\nSelection: {}\r\nDefault width: {}%\r\nSaved numeric baseline: {}%\r\nGap: {} logical px\r\nPrevent minimize: {}\r\n\r\nNamed presets change the default width only. Per-monitor overrides still win. Applying here does not move monitors/windows or alter current manually resized columns; a new session uses its resolved configuration.",
        selection_label(&editor.selection()),before.default_width_percent,editor.numeric_baseline(),
        before.gap_px,if before.prevent_minimize{"on"}else{"off"})
}
fn selected_info(base:&str,choice:&Choice)->String{
    format!("{base}\r\n\r\nSelected: {}\r\nPreview first; selection alone changes nothing.",choice.label)
}
fn preview_info(base:&str,preview:&LayoutWidthPreview)->String{
    let before=preview.before();
    let after=preview.after();
    let selection=selection_label(preview.selection());
    let explanation=match preview.selection(){
        LayoutWidthSelection::NumericBaseline=>"Reset removes only the named-selection leaf; the stored numeric baseline and named definitions remain.",
        LayoutWidthSelection::Preset(_)=>"Apply records only the selected preset name; the numeric baseline and existing preset definitions remain.",
    };
    format!("{base}\r\n\r\nPREVIEW · {selection}\r\nDefault width: {}% → {}%\r\nGap: {} → {} logical px\r\n{explanation}\r\n{}",
        before.default_width_percent,after.default_width_percent,before.gap_px,after.gap_px,
        if preview.changed(){"Apply saves this choice for the next activation. Current windows remain unchanged."}
        else{"No change; nothing to save."})
}

struct Pending{row:usize,preview:LayoutWidthPreview}

pub(super) unsafe fn run(parent:HWND,theme:&Theme,explicit:Option<&Path>)->Result<bool,String>{
    // Typed editor validates and snapshots the whole configuration.
    // Opening, choosing, and all preview calls are read-only.
    let mut editor=LayoutWidthEditor::open(explicit).map_err(|e|e.to_string())?;
    let rows=choices(editor.numeric_baseline(),editor.options());
    let old=editor.selection();
    let mut index=rows.iter().position(|row|row.selection==old).ok_or("Current width selection is invalid.")?;
    let current=editor.preview(old).map_err(|e|e.to_string())?;
    let base=current_info(&editor,&current);

    let class=wide(CLASS);
    let instance=GetModuleHandleW(null());
    let wc=WNDCLASSW{lpfnWndProc:Some(wnd),hInstance:instance,lpszClassName:class.as_ptr(),
        hCursor:LoadCursorW(null_mut(),IDC_ARROW),..std::mem::zeroed()};
    if RegisterClassW(&wc)==0&&GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return Err("Cannot register layout-width editor.".into());}
    let monitor=MonitorFromWindow(parent,MONITOR_DEFAULTTONEAREST);
    let mut mi:MONITORINFO=std::mem::zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor,&mut mi)==0{return Err("No monitor work area.".into());}
    let work=mi.rcWork;
    let h=CreateWindowExW(WS_EX_DLGMODALFRAME,class.as_ptr(),wide("Hoek · Column widths").as_ptr(),
        WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN,work.left,work.top,32,32,parent,
        null_mut(),instance,(theme as *const Theme).cast());
    if h.is_null(){return Err("Cannot create layout-width editor.".into());}
    let mut _owner:Option<Owner>=None;
    let mut _font;
    let _window=Window(h);
    let dpi=GetDpiForWindow(h).max(96);
    let width=dip(660,dpi).min(work.right-work.left);
    let height=dip(450,dpi).min(work.bottom-work.top);
    if SetWindowPos(h,null_mut(),work.left+(work.right-work.left-width)/2,
        work.top+(work.bottom-work.top-height)/2,width,height,SWP_NOZORDER|SWP_NOACTIVATE)==0{
        return Err("Cannot size layout-width editor.".into());
    }
    let square:i32=1;
    DwmSetWindowAttribute(h,33,(&square as *const i32).cast(),4);
    control(h,HEADER,"STATIC","Default column width · next activation\r\nChoose an existing named preset, or reset to the saved numeric baseline.",0)?;
    let list=control(h,OPTIONS,"LISTBOX","Column width selections",WS_TABSTOP|WS_BORDER|WS_VSCROLL|LBS_NOTIFY as u32|LBS_NOINTEGRALHEIGHT as u32)?;
    let info=control(h,INFO,"EDIT","",WS_TABSTOP|WS_BORDER|WS_VSCROLL|ES_MULTILINE as u32|ES_READONLY as u32|ES_AUTOVSCROLL as u32)?;
    for (id,label) in [(PREVIEW,"Preview"),(APPLY,"Apply"),(CANCEL,"Cancel")]{
        control(h,id,"BUTTON",label,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
    }
    let apply=GetDlgItem(h,APPLY);
    EnableWindow(apply,0);
    for (i,row) in rows.iter().enumerate(){
        let title=wide(&row.label);
        if SendMessageW(list,LB_ADDSTRING,0,title.as_ptr() as isize)!=i as isize{
            return Err("Could not display width choices.".into());
        }
    }
    SendMessageW(list,LB_SETCURSEL,index,0);
    put(info,&selected_info(&base,&rows[index]),false);
    _font=font(h);layout(h)?;
    _owner=Some(Owner::disable(parent));
    ShowWindow(h,SW_SHOW);SetActiveWindow(h);SetFocus(list);
    let order=[OPTIONS,INFO,PREVIEW,APPLY,CANCEL];
    let mut pending:Option<Pending>=None;
    let mut msg:MSG=std::mem::zeroed();
    while IsWindow(h)!=0{
        let result=GetMessageW(&mut msg,h,0,0);
        if result<0{return Err("Layout-width editor message loop failed.".into());}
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
        if key==VK_RETURN&&msg.hwnd!=info{
            if (msg.lParam as usize&(1usize<<30))==0{
                let id=GetDlgCtrlID(GetFocus());
                if id==OPTIONS{PostMessageW(h,CLICK,PREVIEW as WPARAM,0);}
                else if BUTTONS.contains(&id)&&IsWindowEnabled(GetFocus())!=0{
                    PostMessageW(h,CLICK,id as WPARAM,0);
                }
            }
            continue;
        }
        if msg.hwnd==h&&msg.message==DPI{_font=font(h);layout(h)?;continue;}
        if msg.hwnd==h&&msg.message==RESIZE{layout(h)?;continue;}
        if msg.hwnd==h&&msg.message==SELECT{
            if let Some(next)=selected(list,rows.len()){
                if next!=index{index=next;pending=None;EnableWindow(apply,0);put(info,&selected_info(&base,&rows[index]),false);}
            }
            continue;
        }
        if msg.hwnd==h&&msg.message==CLICK{
            let action=msg.wParam as i32;
            if action==CANCEL{return Ok(false);}
            let Some(actual)=selected(list,rows.len()) else{continue;};
            if actual!=index{
                // Selection notification may have been queued behind the
                // action. Never apply a stale preview to a different choice.
                index=actual;pending=None;EnableWindow(apply,0);
                put(info,&selected_info(&base,&rows[index]),false);continue;
            }
            if action==APPLY{
                let Some(candidate)=pending.take() else{continue;};
                EnableWindow(apply,0);
                if candidate.row!=actual||candidate.preview.selection()!=&rows[actual].selection||!candidate.preview.changed(){
                    put(info,&format!("{base}\r\n\r\nSelection changed. Preview again before Apply."),true);
                    continue;
                }
                match editor.apply(candidate.preview){
                    Ok(())=>return Ok(true),
                    Err(e)=>put(info,&format!("{base}\r\n\r\nAPPLY FAILED: {e}\r\nNo automatic retry. Cancel and reopen if configuration changed."),true),
                }
                continue;
            }
            if action==PREVIEW{
                pending=None;EnableWindow(apply,0);
                match editor.preview(rows[actual].selection.clone()){
                    Ok(preview)=>{
                        let changed=preview.changed();
                        put(info,&preview_info(&base,&preview),true);
                        if changed{
                            pending=Some(Pending{row:actual,preview});
                            EnableWindow(apply,1);
                        }
                    }
                    Err(e)=>put(info,&format!("{base}\r\n\r\nINVALID SELECTION: {e}\r\nNo changes made."),true),
                }
                continue;
            }
        }
        TranslateMessage(&msg);DispatchMessageW(&msg);
    }
    Ok(false)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn numeric_reset_and_declared_named_order_are_distinct(){
        let rows=choices(57,vec![LayoutWidthOption{name:"half".into(),width_percent:48,builtin:true},
            LayoutWidthOption{name:"coding".into(),width_percent:57,builtin:false}]);
        assert_eq!(rows.len(),3);
        assert_eq!(rows[0].selection,LayoutWidthSelection::NumericBaseline);
        assert!(rows[0].label.contains("57%"));
        assert_eq!(rows[1].selection,LayoutWidthSelection::Preset("half".into()));
        // Equal width is not the same stored selection.
        assert_ne!(rows[2].selection,rows[0].selection);
        assert!(rows[2].label.contains("custom"));
    }
}
