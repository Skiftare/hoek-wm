//! Native modal desktop settings. All mutations go through the shared
//! SettingsEditor transaction only after an explicit Apply button press.
use super::*;
use hoek_config::{DesktopSettings, Edge, KeyboardProfile, PanelScope, SettingsEditor, TaskbarMode, ThemePresetChoice, Wallpaper};

const SETTINGS_CLASS:&str="HoekDesktopSettingsWindow";
const S_ACTION:u32=WM_APP+62;
const S_TITLE:i32=301;
const S_PANEL:i32=302;
const S_EDGE_LABEL:i32=303;
const S_EDGE:i32=304;
const S_REPLACE:i32=305;
const S_WALL_LABEL:i32=306;
const S_WALL:i32=307;
const S_INFO:i32=308;
const S_APPLY:i32=309;
const S_CANCEL:i32=310;
const S_MODE:i32=311;
const S_WORK_LABEL:i32=312;
const S_KEY_LABEL:i32=314;
const S_KEY:i32=315;
const S_SCOPE_LABEL:i32=316;
const S_SCOPE:i32=317;
const S_THEME_LABEL:i32=318;
const S_THEME:i32=319;
const S_SCALE_LABEL:i32=320;
const S_SCALE:i32=321;
const SCALE_INVALID:&str="Launcher text scale must be a whole percentage from 100 to 200.";
const DEFAULT_INFO:&str="Apply then reactivate. Theme base keeps explicit appearance overrides. Per-monitor rules: config.toml. Native desktops required. Hoek Mod uses left Win; F24 needs external mapping. Custom bindings preserved.";
const ALL_INFO:&str="All monitors keeps Windows taskbars in Phase A. Replacement is unavailable. Per-monitor rules: config.toml. Apply then reactivate.";
const ALL_REPLACE_CONFLICT:&str="All monitors keeps native Windows taskbars in Phase A. Uncheck Replace Windows taskbar or select Primary monitor before Apply.";
const BASIC_REPLACE_CONFLICT:&str="Taskbar replacement requires an enabled bottom panel. Uncheck replacement or select Bottom and enable panel.";

fn replacement_conflict(panel_enabled:bool,edge:Edge,scope:PanelScope,replace:bool)->Option<&'static str>{
    if !replace {return None;}
    if scope==PanelScope::All {return Some(ALL_REPLACE_CONFLICT);}
    if !panel_enabled || edge!=Edge::Bottom {return Some(BASIC_REPLACE_CONFLICT);}
    None
}

unsafe fn read_scope(h:HWND)->Result<PanelScope,String>{
    match SendMessageW(GetDlgItem(h,S_SCOPE),CB_GETCURSEL,0,0) {
        0=>Ok(PanelScope::Primary),1=>Ok(PanelScope::All),
        _=>Err("Select panel scope.".into()),
    }
}

unsafe fn read_edge(h:HWND)->Result<Edge,String>{
    match SendMessageW(GetDlgItem(h,S_EDGE),CB_GETCURSEL,0,0) {
        0=>Ok(Edge::Bottom),1=>Ok(Edge::Top),
        _=>Err("Select panel position.".into()),
    }
}

/// Show incompatibility immediately without mutating a checkbox, combo,
/// config snapshot or active shell state. Apply independently revalidates.
unsafe fn refresh_info(h:HWND){
    let (Ok(scope),Ok(edge))=(read_scope(h),read_edge(h)) else{return;};
    let enabled=SendMessageW(GetDlgItem(h,S_PANEL),BM_GETCHECK,0,0)==1;
    let replace=SendMessageW(GetDlgItem(h,S_REPLACE),BM_GETCHECK,0,0)==1;
    let notice=replacement_conflict(enabled,edge,scope,replace).unwrap_or(
        if scope==PanelScope::All {ALL_INFO}else{DEFAULT_INFO}
    );
    set_text(h,S_INFO,notice);
}

fn theme_choice(index:isize)->Result<ThemePresetChoice,String>{
    match index {
        0=>Ok(ThemePresetChoice::Graphite),1=>Ok(ThemePresetChoice::AmberNight),
        2=>Ok(ThemePresetChoice::Paper),3=>Ok(ThemePresetChoice::Contrast),
        4=>Ok(ThemePresetChoice::KeepCustom),_=>Err("Select appearance theme.".into()),
    }
}

fn parse_launcher_scale(input:&str)->Result<u16,String>{
    if input.len()!=3 || !input.bytes().all(|b|b.is_ascii_digit()){
        return Err(SCALE_INVALID.into());
    }
    let percent=input.parse::<u16>().map_err(|_|SCALE_INVALID.to_string())?;
    if !(100..=200).contains(&percent){return Err(SCALE_INVALID.into());}
    Ok(percent)
}

unsafe fn read_launcher_scale(h:HWND)->Result<u16,String>{
    let control=GetDlgItem(h,S_SCALE);
    if control.is_null() || !(1..=3).contains(&GetWindowTextLengthW(control)){
        return Err(SCALE_INVALID.into());
    }
    let mut buffer=[0u16;4];
    let len=GetWindowTextW(control,buffer.as_mut_ptr(),buffer.len() as i32);
    if !(1..=3).contains(&len){return Err(SCALE_INVALID.into());}
    let input=String::from_utf16(&buffer[..len as usize]).map_err(|_|SCALE_INVALID.to_string())?;
    parse_launcher_scale(&input)
}

unsafe fn fields(h:HWND)->Result<DesktopSettings,String>{
    let edge=read_edge(h)?;
    let panel_scope=read_scope(h)?;
    let theme_preset=theme_choice(SendMessageW(GetDlgItem(h,S_THEME),CB_GETCURSEL,0,0))?;
    let launcher_text_scale_percent=read_launcher_scale(h)?;
    let wallpaper=match SendMessageW(GetDlgItem(h,S_WALL),CB_GETCURSEL,0,0){
        0=>Wallpaper::Keep,1=>Wallpaper::Graphite,2=>Wallpaper::Amber,3=>Wallpaper::Monolith,
        _=>return Err("Select a wallpaper.".into()),
    };
    let panel_enabled=SendMessageW(GetDlgItem(h,S_PANEL),BM_GETCHECK,0,0)==1;
    let replace_taskbar=SendMessageW(GetDlgItem(h,S_REPLACE),BM_GETCHECK,0,0)==1;
    let taskbar_mode=match SendMessageW(GetDlgItem(h,S_MODE),CB_GETCURSEL,0,0){
        0=>TaskbarMode::AutoHide,1=>TaskbarMode::Hide,_=>return Err("Select native taskbar behavior.".into()),
    };
    let keyboard_profile=match SendMessageW(GetDlgItem(h,S_KEY),CB_GETCURSEL,0,0){
        0=>KeyboardProfile::Stock,1=>KeyboardProfile::HoekMod,2=>KeyboardProfile::F24Mod,
        _=>return Err("Select keyboard profile.".into()),
    };
    if let Some(reason)=replacement_conflict(panel_enabled,edge,panel_scope,replace_taskbar){
        return Err(reason.into());
    }
    Ok(DesktopSettings{panel_enabled,panel_edge:edge,panel_scope,replace_taskbar,taskbar_mode,wallpaper,keyboard_profile,theme_preset,launcher_text_scale_percent})
}
unsafe fn add_combo(h:HWND,id:i32,items:&[&str],selected:usize)->Result<(),String>{
    let combo=GetDlgItem(h,id);
    for(i,item)in items.iter().enumerate(){
        if SendMessageW(combo,CB_ADDSTRING,0,wide(*item).as_ptr() as isize)!=i as isize{
            return Err("Could not display settings choices".into());
        }
    }
    SendMessageW(combo,CB_SETCURSEL,selected,0);
    Ok(())
}
unsafe fn layout(h:HWND){
    let dpi=GetDpiForWindow(h).max(96);
    let mut r:RECT=std::mem::zeroed();GetClientRect(h,&mut r);
    let compact=r.bottom<dip(480,dpi);
    let g=dip(if compact{10}else{16},dpi);let w=(r.right-2*g).max(1);
    let line=dip(if compact{24}else{28},dpi);
    let pos=|id:i32,x:i32,y:i32,width:i32,height:i32|{let c=GetDlgItem(h,id);if !c.is_null(){MoveWindow(c,x,y,width.max(1),height.max(1),1);}};
    let mut y=g;
    let title_h=dip(if compact{34}else{48},dpi);
    pos(S_TITLE,g,y,w,title_h);y+=title_h+dip(2,dpi);
    pos(S_PANEL,g,y,w,line);y+=line+g/2;
    // Place scope and edge side by side to avoid another vertical row on
    // small laptop work areas. The scope field does not replace advanced
    // device-specific TOML rules.
    let scope_split=(w-g).max(2)/2;
    pos(S_EDGE_LABEL,g,y,scope_split,line);
    pos(S_SCOPE_LABEL,g+scope_split+g,y,w-scope_split-g,line);y+=line;
    pos(S_EDGE,g,y,scope_split,dip(132,dpi));
    pos(S_SCOPE,g+scope_split+g,y,w-scope_split-g,dip(132,dpi));y+=line+g/2;
    // Replacement is an explicit opt-in, separate from the selected behavior.
    let mode_left=(w*43/100).max(dip(120,dpi)).min((w-g).max(1));
    pos(S_REPLACE,g,y,mode_left-g/2,line);
    pos(S_MODE,g+mode_left,y,w-mode_left,dip(132,dpi));
    y+=line+g/2;
    // Keep the text scale on the workspaces row to preserve vertical room
    // on small laptops. It is only a launcher setting, not OS text scale.
    pos(S_WORK_LABEL,g,y,scope_split,line);
    let scale_x=g+scope_split+g;
    let scale_area=(w-scope_split-g).max(1);
    let edit_w=dip(56,dpi).min((scale_area/3).max(1));
    pos(S_SCALE_LABEL,scale_x,y,(scale_area-edit_w-g/2).max(1),line);
    pos(S_SCALE,scale_x+scale_area-edit_w,y,edit_w,line);
    y+=line+g/2;
    pos(S_KEY_LABEL,g,y,mode_left-g/2,line);
    pos(S_KEY,g+mode_left,y,w-mode_left,dip(132,dpi));
    y+=line+g/2;
    // Theme base and wallpaper are independent. Changing a base never edits
    // stored custom preset definitions or legacy explicit appearance leaves.
    pos(S_THEME_LABEL,g,y,scope_split,line);
    pos(S_WALL_LABEL,g+scope_split+g,y,w-scope_split-g,line);y+=line;
    pos(S_THEME,g,y,scope_split,dip(168,dpi));
    pos(S_WALL,g+scope_split+g,y,w-scope_split-g,dip(168,dpi));y+=line+g;
    let btn=dip(34,dpi);
    let by=(r.bottom-g-btn).max(y+1);
    pos(S_INFO,g,y,w,(by-y-g).max(1));
    let half=(w-g)/2;
    pos(S_APPLY,g,by,half,btn);pos(S_CANCEL,g+half+g,by,half,btn);
}
unsafe fn scale_font(h:HWND)->Font{
    let mut metrics:NONCLIENTMETRICSW=std::mem::zeroed();
    metrics.cbSize=std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
    let f=if SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS,metrics.cbSize,
        (&mut metrics as *mut NONCLIENTMETRICSW).cast(),0,GetDpiForWindow(h).max(96))!=0{
        CreateFontIndirectW(&metrics.lfMessageFont)
    }else{null_mut()};
    let use_font=if f.is_null(){GetStockObject(DEFAULT_GUI_FONT)}else{f};
    for id in S_TITLE..=S_SCALE{let c=GetDlgItem(h,id);if !c.is_null(){SendMessageW(c,WM_SETFONT,use_font as WPARAM,1);}}
    Font(f)
}
unsafe extern "system" fn wnd(h:HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT{
    let theme=GetWindowLongPtrW(h,GWLP_USERDATA) as *const Theme;
    match msg{
        WM_NCCREATE=>{SetWindowLongPtrW(h,GWLP_USERDATA,(*(l as *const CREATESTRUCTW)).lpCreateParams as isize);}
        WM_NCDESTROY=>{SetWindowLongPtrW(h,GWLP_USERDATA,0);}
        WM_COMMAND=>{
            let id=(w&0xffff) as i32;
            let code=(w>>16) as u16;
            if l as HWND!=GetDlgItem(h,id){return 0;}
            if code==BN_CLICKED as u16 && matches!(id,S_APPLY|S_CANCEL){
                PostMessageW(h,S_ACTION,id as usize,0);
            }else if (code==BN_CLICKED as u16 && matches!(id,S_PANEL|S_REPLACE))
                || (code==CBN_SELCHANGE as u16 && matches!(id,S_EDGE|S_SCOPE))
            {
                refresh_info(h);
            }
            return 0;
        }
        WM_CTLCOLORSTATIC|WM_CTLCOLORBTN|WM_CTLCOLOREDIT|WM_CTLCOLORLISTBOX if !theme.is_null()=>{
            let c=&*theme;let id=GetDlgCtrlID(l as HWND);let dc=w as HDC;
            if high_contrast(){
                SetTextColor(dc,GetSysColor(COLOR_WINDOWTEXT));SetBkColor(dc,GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
            }
            SetTextColor(dc,if id==S_TITLE{c.accent}else if id==S_INFO{c.muted}else{c.fg});
            SetBkColor(dc,c.bg);return c.brush as LRESULT;
        }
        WM_ERASEBKGND if !theme.is_null()=>{
            let mut r:RECT=std::mem::zeroed();GetClientRect(h,&mut r);
            FillRect(w as HDC,&r,if high_contrast(){GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush});
            return 1;
        }
        WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{
            InvalidateRect(h,null(),1);
            for id in S_TITLE..=S_SCALE{
                let child=GetDlgItem(h,id);if !child.is_null(){InvalidateRect(child,null(),1);}
            }
        }
        WM_SIZE=>{layout(h);return 0;}
        WM_DPICHANGED=>{
            let r=&*(l as *const RECT);
            SetWindowPos(h,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
            PostMessageW(h,S_ACTION,0,0);return 0;
        }
        WM_CLOSE=>{DestroyWindow(h);return 0;}
        _=>{}
    }
    DefWindowProcW(h,msg,w,l)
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
    fn drop(&mut self){unsafe{
        if self.was_enabled&&IsWindow(self.parent)!=0{
            EnableWindow(self.parent,1);
            // Do not steal foreground if the user moved to another app.
            if GetForegroundWindow()==self.parent&&IsWindow(self.focus)!=0
                &&(self.focus==self.parent||IsChild(self.parent,self.focus)!=0){
                SetFocus(self.focus);
            }
            // Settings uses a global pump for native combo popups. A parent
            // DPI layout notification can have been dispatched while modal.
            // Recompute only parent layout/font, never replay commands.
            PostMessageW(self.parent,ACTION,0,0);
        }
    }}
}

pub(super) fn run(owner:HWND,theme:&Theme,explicit:Option<&Path>)->Result<bool,String>{
    let mut editor=SettingsEditor::open(explicit).map_err(|e|e.to_string())?;
    let settings=editor.settings();
    unsafe{
        let class=wide(SETTINGS_CLASS);let hinst=GetModuleHandleW(null());
        let wc=WNDCLASSW{lpfnWndProc:Some(wnd),hInstance:hinst,lpszClassName:class.as_ptr(),hCursor:LoadCursorW(null_mut(),IDC_ARROW),..std::mem::zeroed()};
        if RegisterClassW(&wc)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return Err("Cannot register settings window".into());}
        let monitor=MonitorFromWindow(owner,MONITOR_DEFAULTTOPRIMARY);
        let mut mi:MONITORINFO=std::mem::zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor,&mut mi)==0{return Err("No monitor work area".into());}
        let r=mi.rcWork;
        let h=CreateWindowExW(WS_EX_CONTROLPARENT,class.as_ptr(),wide("Hoek desktop settings").as_ptr(),
            WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_THICKFRAME|WS_CLIPCHILDREN,r.left+16,r.top+16,32,32,owner,null_mut(),hinst,(theme as *const Theme).cast());
        if h.is_null(){return Err("Cannot create desktop settings".into());}
        let mut _reenable:Option<Owner>=None;
        let mut current_font;
        let _owned=Window(h);
        let dpi=GetDpiForWindow(h).max(96);
        let width=dip(550,dpi).min(r.right-r.left);let height=dip(590,dpi).min(r.bottom-r.top);
        if SetWindowPos(h,null_mut(),r.left+(r.right-r.left-width)/2,r.top+(r.bottom-r.top-height)/2,width,height,SWP_NOZORDER|SWP_NOACTIVATE)==0{
            return Err("Cannot size desktop settings".into());
        }
        let square=1i32;DwmSetWindowAttribute(h,33,(&square as *const i32).cast(),4);
        if !high_contrast(){DwmSetWindowAttribute(h,20,(&square as *const i32).cast(),4);}
        control(h,S_TITLE,"STATIC",&format!("Desktop settings\r\n{}",editor.path().display()),0)?;
        let panel=control(h,S_PANEL,"BUTTON","Enable Hoek panel",WS_TABSTOP|BS_AUTOCHECKBOX as u32)?;
        control(h,S_EDGE_LABEL,"STATIC","Panel position",0)?;
        control(h,S_EDGE,"COMBOBOX","",WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32)?;
        control(h,S_SCOPE_LABEL,"STATIC","Panel scope",0)?;
        control(h,S_SCOPE,"COMBOBOX","",WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32)?;
        let replace=control(h,S_REPLACE,"BUTTON","Replace Windows taskbar",WS_TABSTOP|BS_AUTOCHECKBOX as u32)?;
        control(h,S_MODE,"COMBOBOX","",WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32)?;
        control(h,S_WORK_LABEL,"STATIC","Workspaces: native Windows",0)?;
        control(h,S_SCALE_LABEL,"STATIC","Launcher text (%)",0)?;
        let scale=control(h,S_SCALE,"EDIT",&settings.launcher_text_scale_percent.to_string(),
            WS_TABSTOP|WS_BORDER|ES_NUMBER as u32)?;
        SendMessageW(scale,0x00c5,3,0); // EM_SETLIMITTEXT (EDIT control limit)
        control(h,S_KEY_LABEL,"STATIC","Keyboard profile",0)?;
        control(h,S_KEY,"COMBOBOX","",WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32)?;
        let theme_label=if editor.has_appearance_overrides(){"Theme base (overrides kept)"}else{"Appearance theme"};
        control(h,S_THEME_LABEL,"STATIC",theme_label,0)?;
        control(h,S_THEME,"COMBOBOX","",WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32)?;
        control(h,S_WALL_LABEL,"STATIC","Wallpaper (restored on exit)",0)?;
        control(h,S_WALL,"COMBOBOX","",WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32)?;
        control(h,S_INFO,"STATIC",DEFAULT_INFO,0)?;
        control(h,S_APPLY,"BUTTON","Apply",WS_TABSTOP|BS_PUSHBUTTON as u32)?;
        control(h,S_CANCEL,"BUTTON","Cancel",WS_TABSTOP|BS_PUSHBUTTON as u32)?;
        SendMessageW(panel,BM_SETCHECK,settings.panel_enabled as usize,0);
        SendMessageW(replace,BM_SETCHECK,settings.replace_taskbar as usize,0);
        let mode=match settings.taskbar_mode {TaskbarMode::AutoHide=>0,TaskbarMode::Hide=>1};
        add_combo(h,S_MODE,&["Auto-hide (reveal on hover)","Hide while Hoek runs"],mode)?;
        let keyboard=match settings.keyboard_profile {KeyboardProfile::Stock=>0,KeyboardProfile::HoekMod=>1,KeyboardProfile::F24Mod=>2};
        add_combo(h,S_KEY,&["Stock (registered hotkeys)","Hoek Mod (left Win)","F24 Mod (external mapping)"],keyboard)?;
        add_combo(h,S_EDGE,&["Bottom","Top"],if settings.panel_edge==Edge::Bottom{0}else{1})?;
        add_combo(h,S_SCOPE,&["Primary monitor","All monitors"],if settings.panel_scope==PanelScope::Primary{0}else{1})?;
        let custom_theme_label=format!("Custom: {}",editor.theme_name());
        let mut themes=vec!["Graphite","Amber Night","Paper","Contrast"];
        if settings.theme_preset==ThemePresetChoice::KeepCustom{themes.push(custom_theme_label.as_str());}
        let theme_index=match settings.theme_preset{
            ThemePresetChoice::Graphite=>0,ThemePresetChoice::AmberNight=>1,
            ThemePresetChoice::Paper=>2,ThemePresetChoice::Contrast=>3,ThemePresetChoice::KeepCustom=>4,
        };
        add_combo(h,S_THEME,&themes,theme_index)?;
        let wallpaper=match settings.wallpaper{Wallpaper::Keep=>0,Wallpaper::Graphite=>1,Wallpaper::Amber=>2,Wallpaper::Monolith=>3};
        add_combo(h,S_WALL,&["Keep current wallpaper","Graphite","Amber","Monolith"],wallpaper)?;
        refresh_info(h);
        current_font=scale_font(h);layout(h);
        _reenable=Some(Owner::disable(owner));
        ShowWindow(h,SW_SHOW);SetForegroundWindow(h);SetFocus(panel);
        let order=[S_PANEL,S_EDGE,S_SCOPE,S_REPLACE,S_MODE,S_SCALE,S_KEY,S_THEME,S_WALL,S_APPLY,S_CANCEL];
        let mut msg:MSG=std::mem::zeroed();
        while IsWindow(h)!=0{
            let next=GetMessageW(&mut msg,null_mut(),0,0);
            if next<0{return Err("Settings message loop failed".into());}
            if next==0{PostQuitMessage(msg.wParam as i32);return Ok(false);}
            // Keep the normal global pump for Win32 combo dropdown popups,
            // but only handle our actual settings HWND/child keyboard input.
            let modal_input=msg.hwnd==h||IsChild(h,msg.hwnd)!=0;
            let key=if modal_input&&msg.message==WM_KEYDOWN{msg.wParam as u16}else{0};
            let focus=GetFocus();let id=GetDlgCtrlID(focus);
            let dropped=matches!(id,S_EDGE|S_SCOPE|S_MODE|S_KEY|S_THEME|S_WALL)&&SendMessageW(focus,CB_GETDROPPEDSTATE,0,0)!=0;
            if key==VK_ESCAPE&&!dropped{return Ok(false);}
            if key==VK_TAB&&!dropped{
                let idx=order.iter().position(|&i|i==id).unwrap_or(0);
                let backwards=GetKeyState(VK_SHIFT as i32)<0;
                SetFocus(GetDlgItem(h,order[if backwards{(idx+order.len()-1)%order.len()}else{(idx+1)%order.len()}]));
                continue;
            }
            if key==VK_RETURN&&matches!(id,S_APPLY|S_CANCEL){
                if (msg.lParam as usize&(1usize<<30))==0{PostMessageW(h,S_ACTION,id as usize,0);}
                continue;
            }
            if msg.hwnd==h&&msg.message==S_ACTION{
                match msg.wParam as i32{
                    0=>{current_font=scale_font(h);layout(h);}
                    S_CANCEL=>return Ok(false),
                    S_APPLY=>{
                        match fields(h).and_then(|value|editor.apply(value).map_err(|e|e.to_string())){
                            Ok(())=>return Ok(true),
                            Err(e)=>set_text(h,S_INFO,&format!("{e}\r\nNo changes saved. Reopen settings if the file changed elsewhere.")),
                        }
                    }
                    _=>{}
                }
                continue;
            }
            TranslateMessage(&msg);DispatchMessageW(&msg);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn launcher_text_scale_input_accepts_only_bounded_integer_percentages(){
        for value in ["100","125","175","200"]{
            assert_eq!(parse_launcher_scale(value).unwrap(),value.parse::<u16>().unwrap());
        }
        for invalid in ["","99","201","-1","1000"," 100","100 ","1.5","abc","１００"]{
            assert!(parse_launcher_scale(invalid).is_err(),"{invalid}");
        }
    }
    #[test]
    fn theme_dropdown_maps_only_visible_supported_choices(){
        assert_eq!(theme_choice(0).unwrap(),ThemePresetChoice::Graphite);
        assert_eq!(theme_choice(1).unwrap(),ThemePresetChoice::AmberNight);
        assert_eq!(theme_choice(2).unwrap(),ThemePresetChoice::Paper);
        assert_eq!(theme_choice(3).unwrap(),ThemePresetChoice::Contrast);
        assert_eq!(theme_choice(4).unwrap(),ThemePresetChoice::KeepCustom);
        assert!(theme_choice(-1).is_err());
        assert!(theme_choice(5).is_err());
    }
    #[test]
    fn all_scope_conflict_is_explicit_and_never_implicitly_unchecked(){
        assert_eq!(replacement_conflict(true,Edge::Bottom,PanelScope::All,true),Some(ALL_REPLACE_CONFLICT));
        assert_eq!(replacement_conflict(true,Edge::Bottom,PanelScope::All,false),None);
        assert_eq!(replacement_conflict(true,Edge::Bottom,PanelScope::Primary,true),None);
        assert_eq!(replacement_conflict(false,Edge::Bottom,PanelScope::Primary,true),Some(BASIC_REPLACE_CONFLICT));
        assert_eq!(replacement_conflict(true,Edge::Top,PanelScope::Primary,true),Some(BASIC_REPLACE_CONFLICT));
        assert_eq!(replacement_conflict(false,Edge::Top,PanelScope::All,false),None);
    }
}
