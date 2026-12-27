//! Future native selector for the five fixed bottom-panel widgets.
//! Only a typed explicit preview/Apply writes preferences; no live renderer,
//! window movement, external manifests, scripts, command names or hooks.
use super::{control,dip,high_contrast,wide,Font,Theme,Window};
use hoek_config::{PanelWidget,PanelWidgetEditor,PanelWidgetPreview,PanelWidgetSelection};
use std::path::Path;
use std::ptr::{null,null_mut};
use windows_sys::Win32::{
    Foundation::*,Graphics::{Dwm::DwmSetWindowAttribute,Gdi::*},System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*,Input::KeyboardAndMouse::*,WindowsAndMessaging::*},
};

const CLASS:&str="HoekPanelWidgetsEditorWindow";
const HEADER:i32=601;
const LIST:i32=602;
const INFO:i32=603;
const TOGGLE:i32=604;
const UP:i32=605;
const DOWN:i32=606;
const DEFAULT:i32=607;
const EXPLICIT:i32=608;
const PREVIEW:i32=609;
const APPLY:i32=610;
const CANCEL:i32=611;
const CLICK:u32=WM_APP+91;
const SELECT:u32=WM_APP+92;
const RESIZE:u32=WM_APP+93;
const DPI:u32=WM_APP+94;
const EDIT_BUTTONS:[i32;5]=[TOGGLE,UP,DOWN,DEFAULT,EXPLICIT];
const BOTTOM_BUTTONS:[i32;3]=[PREVIEW,APPLY,CANCEL];

fn group(widget:PanelWidget)->&'static str{
    match widget.group_rank(){0=>"Left",1=>"Center",2=>"Right",_=>"Unknown"}
}
fn label(widget:PanelWidget)->&'static str{
    match widget{
        PanelWidget::Workspaces=>"Workspaces",
        PanelWidget::ManagedCount=>"Managed window count",
        PanelWidget::Controller=>"Controller status",
        PanelWidget::Battery=>"Battery",
        PanelWidget::Clock=>"Clock",
    }
}

#[derive(Clone,Debug,Eq,PartialEq)]
struct Draft{
    selection:PanelWidgetSelection,
}
impl Draft{
    fn new(selection:PanelWidgetSelection)->Self{Self{selection}}
    fn widgets(&self)->&[PanelWidget]{
        match &self.selection{
            PanelWidgetSelection::Default=>&PanelWidget::DEFAULT_ORDER,
            PanelWidgetSelection::Explicit(items)=>items,
        }
    }
    fn enabled(&self,w:PanelWidget)->bool{self.widgets().contains(&w)}
    fn rows(&self)->Vec<PanelWidget>{
        // Enabled widgets keep their exact user order inside a group; disabled
        // choices remain selectable below that group's enabled members.
        let mut rows=Vec::with_capacity(PanelWidget::DEFAULT_ORDER.len());
        for rank in 0..=2{
            rows.extend(self.widgets().iter().copied().filter(|w|w.group_rank()==rank));
            rows.extend(PanelWidget::DEFAULT_ORDER.into_iter().filter(|w|w.group_rank()==rank&&!self.enabled(*w)));
        }
        rows
    }
    fn make_explicit(&mut self)->bool{
        if self.selection==PanelWidgetSelection::Default{
            self.selection=PanelWidgetSelection::Explicit(PanelWidget::DEFAULT_ORDER.to_vec());true
        }else{false}
    }
    fn explicit_mut(&mut self)->&mut Vec<PanelWidget>{
        self.make_explicit();
        match &mut self.selection{
            PanelWidgetSelection::Explicit(items)=>items,
            PanelWidgetSelection::Default=>unreachable!("converted explicit"),
        }
    }
    fn reset(&mut self)->bool{
        if self.selection==PanelWidgetSelection::Default{false}
        else{self.selection=PanelWidgetSelection::Default;true}
    }
    fn toggle(&mut self,w:PanelWidget)->bool{
        let items=self.explicit_mut();
        if let Some(i)=items.iter().position(|&x|x==w){items.remove(i);}
        else{
            // Append at the end of the widget's fixed group; never cross
            // another group or introduce duplicates by an arbitrary label.
            let i=items.iter().position(|x|x.group_rank()>w.group_rank()).unwrap_or(items.len());
            items.insert(i,w);
        }
        true
    }
    fn movement(&self,w:PanelWidget,delta:isize)->Option<(usize,usize)>{
        if delta!=1&&delta!=-1{return None;}
        let items=self.widgets();
        let i=items.iter().position(|&x|x==w)?;
        let j=i.checked_add_signed(delta)?;
        if items.get(j).is_some_and(|x|x.group_rank()==w.group_rank()){Some((i,j))}else{None}
    }
    fn move_within(&mut self,w:PanelWidget,delta:isize)->bool{
        let Some((i,j))=self.movement(w,delta) else{return false;};
        self.explicit_mut().swap(i,j);true
    }
}

fn mode(selection:&PanelWidgetSelection)->&'static str{
    match selection{
        PanelWidgetSelection::Default=>"Inherit default order (no widgets leaf)",
        PanelWidgetSelection::Explicit(items) if items.is_empty()=>"Explicit empty (no optional bottom widgets)",
        PanelWidgetSelection::Explicit(_)=>"Explicit widget order/subset",
    }
}
fn grouped(items:&[PanelWidget])->String{
    let mut out=String::new();
    for (rank,name) in [(0,"Left"),(1,"Center"),(2,"Right")]{
        let names=items.iter().filter(|w|w.group_rank()==rank).map(|w|label(*w)).collect::<Vec<_>>();
        out.push_str(&format!("{name}: {}\r\n",if names.is_empty(){"—".into()}else{names.join(" → ")}));
    }
    out
}
fn base_info(editor:&PanelWidgetEditor)->String{
    format!("CURRENT CONFIG · next activation\r\n{}\r\n{}\r\nBottom optional widgets only. Apps, Deactivate, date and focus stay. Top panel layout remains unchanged. No live panel/session changes.",
        mode(&editor.selection()),grouped(editor.widgets()))
}
fn draft_info(base:&str,draft:&Draft)->String{
    format!("{base}\r\n\r\nDRAFT (not saved)\r\n{}\r\n{}\r\nEnable/Disable, Up/Down within a group, Default to inherit or Explicit to keep a custom order. Preview before Apply.",
        mode(&draft.selection),grouped(draft.widgets()))
}
fn preview_info(base:&str,p:&PanelWidgetPreview)->String{
    let reset=if p.selection()==&PanelWidgetSelection::Default{
        "Default reset removes only panel.widgets and its attached leaf comment."
    }else{
        "Explicit order writes only panel.widgets. An empty list disables optional bottom widgets."
    };
    format!("{base}\r\n\r\nPREVIEW · {}\r\nBefore:\r\n{}After:\r\n{}\r\n{reset}\r\n{}",
        mode(p.selection()),grouped(p.before()),grouped(p.after()),
        if p.changed(){"Apply saves this choice for the next activation; no running panel is reflowed."}
        else{"No change; nothing to save."})
}

unsafe fn put(info:HWND,text:&str,scroll_end:bool){
    SetWindowTextW(info,wide(text).as_ptr());
    if scroll_end{
        let end=GetWindowTextLengthW(info).max(0);
        SendMessageW(info,0x00b1,end as usize,end as isize);
        SendMessageW(info,0x00b7,0,0);
    }
}
unsafe fn selected(list:HWND,rows:&[PanelWidget])->Option<(usize,PanelWidget)>{
    let i=SendMessageW(list,LB_GETCURSEL,0,0);
    if i<0{None}else{rows.get(i as usize).copied().map(|w|(i as usize,w))}
}
unsafe fn submit(hwnd:HWND,id:i32){
    let list=GetDlgItem(hwnd,LIST);
    let revision=GetWindowLongPtrW(list,GWLP_USERDATA) as usize;
    let selected=SendMessageW(list,LB_GETCURSEL,0,0);
    if revision>0&&revision<=(usize::MAX>>16){
        PostMessageW(hwnd,CLICK,(revision<<16)|(id as usize),selected);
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
            if id==LIST&&event==LBN_SELCHANGE as u16{PostMessageW(hwnd,SELECT,0,0);}
            else if (EDIT_BUTTONS.contains(&id)||BOTTOM_BUTTONS.contains(&id))&&event==BN_CLICKED as u16{submit(hwnd,id);}
            return 0;
        }
        WM_ERASEBKGND if !theme.is_null()=>{
            let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);
            FillRect(w as HDC,&r,if high_contrast(){GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush});
            return 1;
        }
        WM_CTLCOLORSTATIC|WM_CTLCOLOREDIT|WM_CTLCOLORLISTBOX if !theme.is_null()=>{
            let dc=w as HDC;let hc=high_contrast();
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
    for id in HEADER..=CANCEL{let child=GetDlgItem(hwnd,id);if !child.is_null(){SendMessageW(child,WM_SETFONT,use_font as WPARAM,1);}}
    Font(f)
}

unsafe fn layout(hwnd:HWND)->Result<(),String>{
    let dpi=GetDpiForWindow(hwnd).max(96);
    let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);
    let edge=dip(14,dpi);let gap=dip(8,dpi);
    let width=(r.right-edge*2).max(1);
    let header=dip(46,dpi);let button=dip(34,dpi);
    let y=edge+header+gap;
    let bottom=r.bottom-edge-button;
    let edit_y=bottom-gap-button;
    let content_h=edit_y-gap-y;
    let left=(width*46/100).max(dip(175,dpi)).min(width-gap-dip(180,dpi));
    let right=width-left-gap;
    if left<dip(170,dpi)||right<dip(180,dpi)||content_h<dip(80,dpi){
        return Err("Work area is too small for the Widgets editor; use Open config to edit the file manually.".into());
    }
    let move_control=|id:i32,x:i32,y:i32,w:i32,h:i32|->Result<(),String>{
        if MoveWindow(GetDlgItem(hwnd,id),x,y,w.max(1),h.max(1),1)==0{Err("Widgets editor layout failed.".into())}else{Ok(())}
    };
    move_control(HEADER,edge,edge,width,header)?;
    move_control(LIST,edge,y,left,content_h)?;
    move_control(INFO,edge+left+gap,y,right,content_h)?;
    for (ids,row_y) in [(&EDIT_BUTTONS[..],edit_y),(&BOTTOM_BUTTONS[..],bottom)]{
        let count=ids.len() as i32;
        let available=(width-gap*(count-1)).max(count);
        for (i,&id) in ids.iter().enumerate(){
            let i=i as i32;
            move_control(id,edge+available*i/count+gap*i,row_y,
                available*(i+1)/count-available*i/count,button)?;
        }
    }
    Ok(())
}

unsafe fn editing_buttons(hwnd:HWND,draft:&Draft,selected:Option<PanelWidget>){
    let toggle=GetDlgItem(hwnd,TOGGLE);
    let on=selected.is_some_and(|w|draft.enabled(w));
    SetWindowTextW(toggle,wide(if on{"Disable"}else{"Enable"}).as_ptr());
    EnableWindow(toggle,selected.is_some() as BOOL);
    EnableWindow(GetDlgItem(hwnd,UP),selected.is_some_and(|w|draft.movement(w,-1).is_some()) as BOOL);
    EnableWindow(GetDlgItem(hwnd,DOWN),selected.is_some_and(|w|draft.movement(w,1).is_some()) as BOOL);
    EnableWindow(GetDlgItem(hwnd,DEFAULT),(draft.selection!=PanelWidgetSelection::Default) as BOOL);
    EnableWindow(GetDlgItem(hwnd,EXPLICIT),(draft.selection==PanelWidgetSelection::Default) as BOOL);
}

unsafe fn refill(hwnd:HWND,list:HWND,draft:&Draft,keep:Option<PanelWidget>,revision:&mut usize)->Result<Vec<PanelWidget>,String>{
    *revision=revision.checked_add(1).filter(|n|*n<=(isize::MAX as usize>>16)).ok_or("Widget editor revision exhausted")?;
    SetWindowLongPtrW(list,GWLP_USERDATA,*revision as isize);
    if GetWindowLongPtrW(list,GWLP_USERDATA)!=*revision as isize{return Err("Widget editor revision binding failed.".into());}
    SendMessageW(list,WM_SETREDRAW,0,0);SendMessageW(list,LB_RESETCONTENT,0,0);
    let rows=draft.rows();
    for (i,&widget) in rows.iter().enumerate(){
        let text=wide(format!("{} · [{}] {}",group(widget),if draft.enabled(widget){"On"}else{"Off"},label(widget)));
        if SendMessageW(list,LB_ADDSTRING,0,text.as_ptr() as isize)!=i as isize{
            SendMessageW(list,LB_RESETCONTENT,0,0);SendMessageW(list,WM_SETREDRAW,1,0);
            return Err("Could not display widget selections.".into());
        }
    }
    if !rows.is_empty(){
        let i=keep.and_then(|w|rows.iter().position(|x|*x==w)).unwrap_or(0);
        SendMessageW(list,LB_SETCURSEL,i,0);
    }
    SendMessageW(list,WM_SETREDRAW,1,0);InvalidateRect(list,null(),1);
    editing_buttons(hwnd,draft,selected(list,&rows).map(|(_,w)|w));
    Ok(rows)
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

pub(super) unsafe fn run(parent:HWND,theme:&Theme,explicit:Option<&Path>)->Result<bool,String>{
    let mut editor=PanelWidgetEditor::open(explicit).map_err(|e|e.to_string())?;
    let base=base_info(&editor);
    let mut draft=Draft::new(editor.selection());
    let class=wide(CLASS);
    let instance=GetModuleHandleW(null());
    let wc=WNDCLASSW{lpfnWndProc:Some(wnd),hInstance:instance,lpszClassName:class.as_ptr(),
        hCursor:LoadCursorW(null_mut(),IDC_ARROW),..std::mem::zeroed()};
    if RegisterClassW(&wc)==0&&GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return Err("Cannot register Widgets editor.".into());}
    let monitor=MonitorFromWindow(parent,MONITOR_DEFAULTTONEAREST);
    let mut mi:MONITORINFO=std::mem::zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor,&mut mi)==0{return Err("No monitor work area.".into());}
    let work=mi.rcWork;
    let h=CreateWindowExW(WS_EX_DLGMODALFRAME,class.as_ptr(),wide("Hoek · Panel widgets").as_ptr(),
        WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN,work.left,work.top,32,32,parent,
        null_mut(),instance,(theme as *const Theme).cast());
    if h.is_null(){return Err("Cannot create Widgets editor.".into());}
    let mut _owner:Option<Owner>=None;
    let mut _font;
    let _window=Window(h);
    let dpi=GetDpiForWindow(h).max(96);
    let width=dip(750,dpi).min(work.right-work.left);
    let height=dip(500,dpi).min(work.bottom-work.top);
    if SetWindowPos(h,null_mut(),work.left+(work.right-work.left-width)/2,
        work.top+(work.bottom-work.top-height)/2,width,height,SWP_NOZORDER|SWP_NOACTIVATE)==0{
        return Err("Cannot size Widgets editor.".into());
    }
    let square:i32=1;
    DwmSetWindowAttribute(h,33,(&square as *const i32).cast(),4);
    control(h,HEADER,"STATIC","Optional bottom-panel widgets · next activation\r\nApps, Deactivate, date and focus remain; Space toggles selected widget.",0)?;
    let list=control(h,LIST,"LISTBOX","Widget group and enabled status",WS_TABSTOP|WS_BORDER|WS_VSCROLL|LBS_NOTIFY as u32|LBS_NOINTEGRALHEIGHT as u32)?;
    let info=control(h,INFO,"EDIT","",WS_TABSTOP|WS_BORDER|WS_VSCROLL|ES_MULTILINE as u32|ES_READONLY as u32|ES_AUTOVSCROLL as u32)?;
    for (id,text) in [(TOGGLE,"Enable"),(UP,"Up"),(DOWN,"Down"),(DEFAULT,"Default"),(EXPLICIT,"Explicit"),
        (PREVIEW,"Preview"),(APPLY,"Apply"),(CANCEL,"Cancel")]{
        control(h,id,"BUTTON",text,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
    }
    let apply=GetDlgItem(h,APPLY);EnableWindow(apply,0);
    let mut revision=0usize;
    let mut rows=refill(h,list,&draft,None,&mut revision)?;
    put(info,&draft_info(&base,&draft),false);
    _font=font(h);layout(h)?;
    _owner=Some(Owner::disable(parent));
    ShowWindow(h,SW_SHOW);SetActiveWindow(h);SetFocus(list);
    let order=[LIST,INFO,TOGGLE,UP,DOWN,DEFAULT,EXPLICIT,PREVIEW,APPLY,CANCEL];
    let mut pending:Option<PanelWidgetPreview>=None;
    let mut msg:MSG=std::mem::zeroed();
    while IsWindow(h)!=0{
        let result=GetMessageW(&mut msg,h,0,0);
        if result<0{return Err("Widgets editor message loop failed.".into());}
        if result==0{PostQuitMessage(msg.wParam as i32);return Ok(false);}
        let key=if msg.message==WM_KEYDOWN{msg.wParam as u16}else{0};
        if key==VK_ESCAPE{return Ok(false);}
        if key==VK_TAB{
            let i=order.iter().position(|&id|GetDlgItem(h,id)==GetFocus()).unwrap_or(0);
            let back=GetKeyState(VK_SHIFT as i32)<0;
            for step in 1..=order.len(){
                let j=if back{(i+order.len()-step)%order.len()}else{(i+step)%order.len()};
                let target=GetDlgItem(h,order[j]);if IsWindowEnabled(target)!=0{SetFocus(target);break;}
            }
            continue;
        }
        if key==VK_SPACE&&msg.hwnd==list{
            if (msg.lParam as usize&(1usize<<30))==0{submit(h,TOGGLE);}continue;
        }
        if key==VK_RETURN&&msg.hwnd!=info{
            if (msg.lParam as usize&(1usize<<30))==0{
                let id=GetDlgCtrlID(GetFocus());
                if id==LIST{submit(h,PREVIEW);}
                else if (EDIT_BUTTONS.contains(&id)||BOTTOM_BUTTONS.contains(&id))&&IsWindowEnabled(GetFocus())!=0{submit(h,id);}
            }
            continue;
        }
        if msg.hwnd==h&&msg.message==DPI{_font=font(h);layout(h)?;continue;}
        if msg.hwnd==h&&msg.message==RESIZE{layout(h)?;continue;}
        if msg.hwnd==h&&msg.message==SELECT{
            editing_buttons(h,&draft,selected(list,&rows).map(|(_,w)|w));continue;
        }
        if msg.hwnd==h&&msg.message==CLICK{
            if msg.wParam>>16!=revision{continue;}
            let action=(msg.wParam&0xffff) as i32;
            if action==CANCEL{return Ok(false);}
            let chosen=selected(list,&rows);
            if chosen.map(|(i,_)|i as isize).unwrap_or(-1)!=msg.lParam{continue;}
            let widget=chosen.map(|(_,w)|w);
            if action==APPLY{
                let Some(candidate)=pending.take() else{continue;};
                EnableWindow(apply,0);
                if candidate.selection()!=&draft.selection||!candidate.changed(){
                    put(info,&format!("{base}\r\n\r\nDraft changed. Preview again before Apply."),true);
                    continue;
                }
                match editor.apply(candidate){
                    Ok(())=>return Ok(true),
                    Err(e)=>put(info,&format!("{base}\r\n\r\nAPPLY FAILED: {e}\r\nNo automatic retry. Cancel and reopen if configuration changed."),true),
                }
                continue;
            }
            if action==PREVIEW{
                pending=None;EnableWindow(apply,0);
                match editor.preview(draft.selection.clone()){
                    Ok(preview)=>{
                        let changed=preview.changed();
                        put(info,&preview_info(&base,&preview),true);
                        if changed{pending=Some(preview);EnableWindow(apply,1);}
                    }
                    Err(e)=>put(info,&format!("{base}\r\n\r\nINVALID DRAFT: {e}\r\nNo changes made."),true),
                }
                continue;
            }
            let changed=match action{
                TOGGLE=>widget.is_some_and(|w|draft.toggle(w)),
                UP=>widget.is_some_and(|w|draft.move_within(w,-1)),
                DOWN=>widget.is_some_and(|w|draft.move_within(w,1)),
                DEFAULT=>draft.reset(),
                EXPLICIT=>draft.make_explicit(),
                _=>false,
            };
            if changed{
                pending=None;EnableWindow(apply,0);
                rows=refill(h,list,&draft,widget,&mut revision)?;
                put(info,&draft_info(&base,&draft),true);
                SetFocus(list);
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
    use PanelWidget::*;
    #[test]fn default_explicit_and_empty_are_distinct(){
        let mut d=Draft::new(PanelWidgetSelection::Default);
        assert!(d.make_explicit());
        assert_eq!(d.selection,PanelWidgetSelection::Explicit(PanelWidget::DEFAULT_ORDER.to_vec()));
        for w in PanelWidget::DEFAULT_ORDER{assert!(d.toggle(w));}
        assert_eq!(d.selection,PanelWidgetSelection::Explicit(vec![]));
        assert_eq!(d.rows(),PanelWidget::DEFAULT_ORDER);
        assert!(d.reset());
        assert_eq!(d.selection,PanelWidgetSelection::Default);
        assert_eq!(d.widgets(),&PanelWidget::DEFAULT_ORDER);
    }
    #[test]fn moving_is_group_bounded_and_noop_keeps_inheritance(){
        let mut d=Draft::new(PanelWidgetSelection::Default);
        assert!(!d.move_within(Workspaces,1));
        assert_eq!(d.selection,PanelWidgetSelection::Default);
        assert!(d.move_within(Controller,-1));
        assert_eq!(d.widgets(),&[Workspaces,Controller,ManagedCount,Battery,Clock]);
        assert!(!d.move_within(Controller,-1));
        assert!(!d.move_within(ManagedCount,1));
        assert!(d.move_within(Clock,-1));
        assert_eq!(d.widgets(),&[Workspaces,Controller,ManagedCount,Clock,Battery]);
    }
    #[test]fn reenabled_widget_appends_only_to_its_group(){
        let mut d=Draft::new(PanelWidgetSelection::Explicit(vec![Controller,Clock]));
        d.toggle(Workspaces);d.toggle(ManagedCount);d.toggle(Battery);
        assert_eq!(d.widgets(),&[Workspaces,Controller,ManagedCount,Clock,Battery]);
        d.toggle(Controller);
        assert_eq!(d.widgets(),&[Workspaces,ManagedCount,Clock,Battery]);
        assert_eq!(d.rows(),[Workspaces,ManagedCount,Controller,Clock,Battery]);
        assert!(!d.move_within(Controller,1));
    }
}
