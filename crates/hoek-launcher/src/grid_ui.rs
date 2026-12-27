//! Native grid presentation for future 0.2.1. Parent owns Start Menu scan,
//! launch validation, singleton, foreground policy and fallback list.
//! This module never executes or writes anything.
use super::{control,dip,high_contrast,text,text_dip,wide,Theme};
use crate::pin_store::{LiveCatalog,PinBook,PinId,PinStore};
#[path="pin_dialog.rs"]
mod pin_dialog;
use crate::grid_model::{Direction, GridModel, MenuDirectory, Section, ShortcutId};
use crate::search::Entry;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED, SetScrollInfo}, HiDpi::*,
        Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const VIEW_CLASS: &str = "HoekLauncherGridViewport";
const SELECTED_PROP: &str = "Hoek.GridSelected";
pub(super) const PIN_ID: i32=106;
pub(super) const MANAGE_ID:i32=109;
const VIEW_ID: i32 = 107;
const FIRST_TILE_ID: i32 = 2000;
const LAST_TILE_ID: i32 = FIRST_TILE_ID+63;
pub(super) const RESIZE: u32 = WM_APP + 20;
pub(super) const RESTYLE: u32 = WM_APP + 21;
pub(super) const PIN:u32=WM_APP+22;
pub(super) const MANAGE:u32=WM_APP+26;
const OPEN: u32 = WM_APP + 23;
const FOCUS: u32 = WM_APP + 24;
const SCROLL: u32 = WM_APP + 25;
const GAP: i32 = 8;
const HEADING: i32 = 24;

struct Tile {
    hwnd: HWND,
    token: usize,
    id: ShortcutId,
    content: RECT,
}

struct Heading { hwnd: HWND, content: RECT }

pub(super) enum Action {
    Pass,
    Handled,
    Open(Entry),
    Close,
}

pub(super) struct GridView {
    parent: HWND,
    view: HWND,
    pin: HWND,
    manage:HWND,
    list: HWND,
    footer: HWND,
    edit: HWND,
    model: Option<GridModel>,
    theme:*const Theme,
    config:hoek_config::LauncherConfig,
    store:Option<PinStore>,
    book:PinBook,
    pin_notice:String,
    tiles: Vec<Tile>,
    headings: Vec<Heading>,
    next_token: usize,
    scroll: i32,
    content_height: i32,
    row_step: i32,
    wheel: i32,
    limit: usize,
}

unsafe fn rect(hwnd: HWND) -> RECT {
    let mut r = std::mem::zeroed();
    GetClientRect(hwnd, &mut r);
    r
}
unsafe fn dpi(hwnd: HWND) -> u32 { GetDpiForWindow(hwnd).max(96) }
unsafe fn parent_rect(hwnd: HWND, parent: HWND) -> RECT {
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(hwnd,&mut r);
    MapWindowPoints(null_mut(),parent,(&mut r as *mut RECT).cast(),2);
    r
}

unsafe fn tile_draw(d: &DRAWITEMSTRUCT, theme: &Theme) {
    let saved = SaveDC(d.hDC);
    if saved == 0 { return; }
    let hc = high_contrast();
    let selected = !GetPropW(d.hwndItem,wide(SELECTED_PROP).as_ptr()).is_null()
        || d.itemState & ODS_SELECTED != 0;
    let bg = if hc {
        GetSysColorBrush(if selected { COLOR_HIGHLIGHT } else { COLOR_WINDOW })
    } else if selected { theme.selection_brush } else { theme.brush };
    let fg = if hc {
        GetSysColor(if selected { COLOR_HIGHLIGHTTEXT } else { COLOR_WINDOWTEXT })
    } else { theme.fg };
    FillRect(d.hDC,&d.rcItem,bg);
    FrameRect(d.hDC,&d.rcItem,if hc {
        GetSysColorBrush(if selected { COLOR_HIGHLIGHTTEXT } else { COLOR_WINDOWTEXT })
    } else { theme.selection_brush });
    let scale = dpi(d.hwndItem);
    if selected && !hc {
        let stripe = RECT { right:(d.rcItem.left+dip(3,scale)).min(d.rcItem.right), ..d.rcItem };
        FillRect(d.hDC,&stripe,theme.accent_brush);
    }
    let content = text(d.hwndItem);
    // Keep a full descriptive native button name for MSAA/UIA, but paint
    // the shortcut's app label without redundant folder labels on every tile.
    let (label, detail) = content.split_once('\n').unwrap_or((&content,""));
    let initials:String = label.split(|c:char| !c.is_alphanumeric())
        .filter_map(|word| word.chars().next()).take(3)
        .flat_map(char::to_uppercase).collect();
    let inset = dip(10,scale);
    let mut name_rect = RECT { left:d.rcItem.left+inset, right:d.rcItem.right-inset,
        top:d.rcItem.top+((d.rcItem.bottom-d.rcItem.top)*45/100).max(dip(22,scale)),
        bottom:d.rcItem.bottom-dip(5,scale) };
    let mut top_rect = RECT { left:name_rect.left, right:name_rect.right,
        top:d.rcItem.top+dip(5,scale), bottom:name_rect.top };
    let font = SendMessageW(d.hwndItem,WM_GETFONT,0,0) as HFONT;
    if !font.is_null() { SelectObject(d.hDC,font); }
    SetBkMode(d.hDC,TRANSPARENT as i32);
    if !initials.is_empty() || detail.ends_with(", pinned") {
        let top = if detail.ends_with(", pinned") { format!("{initials}  ·  Pinned") } else { initials };
        SetTextColor(d.hDC,if hc { fg } else { theme.accent });
        let mut v = wide(top);
        DrawTextW(d.hDC,v.as_mut_ptr(),-1,&mut top_rect,DT_SINGLELINE|DT_VCENTER|DT_CENTER|DT_END_ELLIPSIS|DT_NOPREFIX);
    }
    SetTextColor(d.hDC,fg);
    let mut v=wide(label);
    DrawTextW(d.hDC,v.as_mut_ptr(),-1,&mut name_rect,DT_WORDBREAK|DT_CENTER|DT_END_ELLIPSIS|DT_NOPREFIX);
    if d.itemState & ODS_FOCUS != 0 {
        let focus=RECT {left:d.rcItem.left+dip(2,scale),top:d.rcItem.top+dip(2,scale),
            right:d.rcItem.right-dip(2,scale),bottom:d.rcItem.bottom-dip(2,scale)};
        DrawFocusRect(d.hDC,&focus);
    }
    RestoreDC(d.hDC,saved);
}

unsafe extern "system" fn viewport(hwnd: HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT {
    let theme=GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const Theme;
    match msg {
        WM_NCCREATE => {
            let create=&*(l as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd,GWLP_USERDATA,create.lpCreateParams as isize);
        }
        WM_NCDESTROY => { SetWindowLongPtrW(hwnd,GWLP_USERDATA,0); }
        WM_ERASEBKGND if !theme.is_null() => {
            FillRect(w as HDC,&rect(hwnd),if high_contrast(){GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush});
            return 1;
        }
        WM_CTLCOLORSTATIC if !theme.is_null() => {
            let dc=w as HDC;
            SetTextColor(dc,if high_contrast(){GetSysColor(COLOR_WINDOWTEXT)}else{(*theme).muted});
            SetBkColor(dc,if high_contrast(){GetSysColor(COLOR_WINDOW)}else{(*theme).bg});
            return (if high_contrast(){GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush}) as LRESULT;
        }
        WM_DRAWITEM if !theme.is_null() && (FIRST_TILE_ID..=LAST_TILE_ID).contains(&(w as i32)) => {
            tile_draw(&*(l as *const DRAWITEMSTRUCT),&*theme);
            return 1;
        }
        WM_COMMAND => {
            let child=l as HWND;
            if !child.is_null() && GetParent(child)==hwnd && (FIRST_TILE_ID..=LAST_TILE_ID).contains(&GetDlgCtrlID(child)) {
                let token=GetWindowLongPtrW(child,GWLP_USERDATA);
                let event=(w>>16) as u16;
                if token>0 && event==BN_CLICKED as u16 {
                    PostMessageW(GetParent(hwnd),OPEN,token as WPARAM,l);
                } else if token>0 && event==BN_SETFOCUS as u16 {
                    PostMessageW(GetParent(hwnd),FOCUS,token as WPARAM,l);
                }
            }
            return 0;
        }
        WM_VSCROLL => { PostMessageW(GetParent(hwnd),SCROLL,w,0); return 0; }
        _=>{}
    }
    DefWindowProcW(hwnd,msg,w,l)
}

impl GridView {
    pub(super) unsafe fn create(parent:HWND,list:HWND,footer:HWND,edit:HWND,theme:&Theme,config:&hoek_config::LauncherConfig)->Result<Self,String> {
        let hinst=GetModuleHandleW(null());
        let class=wide(VIEW_CLASS);
        let wc=WNDCLASSW{lpfnWndProc:Some(viewport),hInstance:hinst,lpszClassName:class.as_ptr(),
            hCursor:LoadCursorW(null_mut(),IDC_ARROW),..std::mem::zeroed()};
        if RegisterClassW(&wc)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS {
            return Err("Grid viewport class unavailable.".into());
        }
        let view=CreateWindowExW(0,class.as_ptr(),wide("Applications grid").as_ptr(),
            WS_CHILD|WS_CLIPCHILDREN|WS_CLIPSIBLINGS|WS_VSCROLL,0,0,1,1,parent,
            VIEW_ID as usize as HMENU,hinst,(theme as *const Theme).cast());
        if view.is_null() { return Err("Could not create grid viewport.".into()); }
        let pin=match control(parent,"BUTTON","Pin",PIN_ID,WS_TABSTOP|BS_PUSHBUTTON as u32) {
            Ok(pin)=>pin,
            Err(e)=>{DestroyWindow(view); return Err(e);}
        };
        let manage=match control(parent,"BUTTON","Pins…",MANAGE_ID,WS_TABSTOP|BS_PUSHBUTTON as u32){
            Ok(h)=>h,
            Err(e)=>{DestroyWindow(pin);DestroyWindow(view);return Err(e);}
        };
        // Open only: no directory/file/lock creation on launcher startup.
        let (store,book,pin_notice)=match PinStore::open_default(){
            Ok(store)=>{let book=store.book().clone();(Some(store),book,String::new())}
            Err(e)=>(None,PinBook::default(),e.to_string()),
        };
        let mut grid=Self{parent,view,pin,manage,list,footer,edit,model:None,theme,config:config.clone(),
            store,book,pin_notice,tiles:Vec::new(),headings:Vec::new(),
            next_token:1,scroll:0,content_height:0,row_step:1,wheel:0,limit:config.max_results.clamp(1,64)};
        EnableWindow(pin,0);EnableWindow(manage,0);
        grid.set_font();
        grid.reposition()?;
        ShowWindow(list,SW_HIDE);
        ShowWindow(view,SW_SHOW);
        Ok(grid)
    }

    pub(super) unsafe fn load(&mut self, roots:&[MenuDirectory], entries:Vec<Entry>, query:&str)->Result<(),String> {
        let count=entries.len();
        let mut model=GridModel::new(roots,entries,Vec::new(),self.limit,self.content_dips());
        if count>0 && model.rows().is_empty() {
            return Err("No unambiguous Start Menu shortcut IDs.".into());
        }
        model.set_query(query);
        self.model=Some(model);
        self.sync_order();
        // Initial selection follows the first shown (possibly pinned) app;
        // later rebuilds retain the exact selected identity.
        if let Some(model)=self.model.as_mut(){model.navigate(Direction::Home);}
        EnableWindow(self.manage,1);
        self.rebuild(false)
    }

    pub(super) unsafe fn query(&mut self, query:&str)->Result<(),String> {
        if let Some(model)=self.model.as_mut() { model.set_query(query); }
        else { return Ok(()); }
        self.rebuild(false)
    }

    unsafe fn content_dips(&self)->u32 {
        // Model columns have a minimum logical cell width. Increase the
        // physical cell size with text scale so labels fit; keep gaps at DPI.
        ((rect(self.view).right.max(1) as u64*96*100)
            /(dpi(self.parent) as u64*self.config.text_scale_percent as u64))
            .min(u32::MAX as u64) as u32
    }

    fn sync_order(&mut self){
        if let Some(model)=self.model.as_mut(){
            let ids={
                let live=LiveCatalog::new(model.catalog_ids());
                self.book.pins().iter().filter_map(|pin|live.resolve(pin).cloned()).collect::<Vec<_>>()
            };
            model.set_pin_order(ids);
        }
    }

    unsafe fn commit_book(&mut self,desired:PinBook)->Result<(),String>{
        if self.book==desired{return Ok(());}
        if let Some(store)=self.store.as_mut(){
            if let Err(e)=store.apply(desired.clone()){
                // Do not retry, merge, or claim durability after a conflict or
                // ambiguous write. The explicit preference is kept only in the
                // current launcher; other saved revisions are left untouched.
                let message=format!("Saved pins could not be verified: {e}\n\nThe requested change will be shown this session only. Reopen Hoek to reload saved pins.");
                MessageBoxW(self.parent,wide(&message).as_ptr(),wide("Hoek pins").as_ptr(),MB_OK|MB_ICONWARNING);
                self.pin_notice=e.to_string();
                self.store=None;
            }
        }
        self.book=desired;
        self.sync_order();
        self.rebuild(false)
    }

    unsafe fn toggle_pin(&mut self)->Result<(),String>{
        let Some(model)=self.model.as_ref() else{return Ok(());};
        let Some(id)=model.selected_id() else{return Ok(());};
        let mut desired=self.book.clone();
        let change=(||{
            let key=PinId::from_shortcut(id)?;
            if desired.pins().contains(&key){Ok(desired.remove(&key))}
            else{desired.pin_live(id,&LiveCatalog::new(model.catalog_ids()))}
        })();
        match change{
            Ok(true)=>self.commit_book(desired),
            Ok(false)=>Ok(()),
            Err(e)=>{
                MessageBoxW(self.parent,wide(e.to_string()).as_ptr(),wide("Hoek pins").as_ptr(),MB_OK|MB_ICONWARNING);
                Ok(())
            }
        }
    }

    unsafe fn manage_pins(&mut self)->Result<(),String>{
        let Some(model)=self.model.as_ref() else{return Ok(());};
        let mode=if self.store.is_some(){"Saved locally on explicit Apply."}else{"Session only; saved pins unavailable."};
        // Opening the editor is read-only. Stale entries are shown as missing
        // and can be removed or reordered without ever becoming launch targets.
        if self.store.is_none()&&!self.pin_notice.is_empty(){
            let msg=format!("Saved pin storage unavailable:\n{}\n\nYou can still manage session-only pins.",self.pin_notice);
            MessageBoxW(self.parent,wide(msg).as_ptr(),wide("Hoek pins").as_ptr(),MB_OK|MB_ICONINFORMATION);
        }
        let edited={
            let live=LiveCatalog::new(model.catalog_ids());
            pin_dialog::edit(self.parent,&*self.theme,&self.config,self.book.clone(),&live,mode)
        };
        match edited{
            Ok(Some(desired))=>self.commit_book(desired),
            Ok(None)=>Ok(()),
            Err(e)=>{
                MessageBoxW(self.parent,wide(e).as_ptr(),wide("Hoek pins").as_ptr(),MB_OK|MB_ICONWARNING);
                Ok(())
            }
        }
    }

    pub(super) unsafe fn set_font(&self) {
        let font=SendMessageW(self.edit,WM_GETFONT,0,0);
        if font==0 {return;}
        SendMessageW(self.pin,WM_SETFONT,font as WPARAM,1);
        SendMessageW(self.manage,WM_SETFONT,font as WPARAM,1);
        for tile in &self.tiles { SendMessageW(tile.hwnd,WM_SETFONT,font as WPARAM,1); }
        for heading in &self.headings { SendMessageW(heading.hwnd,WM_SETFONT,font as WPARAM,1); }
    }

    // Parent owns the outer layout. Mirror the list's client slot after DPI,
    // WM_SIZE or font updates, and keep the footer readable beside the pin UI.
    unsafe fn reposition(&mut self)->Result<(),String> {
        let r=parent_rect(self.list,self.parent);
        let f=parent_rect(self.footer,self.parent);
        let scale=dpi(self.parent);
        let percent=self.config.text_scale_percent;
        let width=(r.right-r.left).max(1);
        let button_w=text_dip(88,scale,percent).min(width/4).max(1);
        let gap=dip(8,scale);
        let button_h=text_dip(30,scale,percent).min((f.bottom-f.top).max(1));
        let footer_w=(width-button_w*2-gap*2).max(1);
        if MoveWindow(self.view,r.left,r.top,width,(r.bottom-r.top).max(1),1)==0
            || MoveWindow(self.footer,r.left,f.top,footer_w,(f.bottom-f.top).max(1),1)==0
            || MoveWindow(self.pin,r.right-button_w*2-gap,f.top,button_w,button_h,1)==0
            || MoveWindow(self.manage,r.right-button_w,f.top,button_w,button_h,1)==0 {
            return Err("Grid layout failed.".into());
        }
        let width=self.content_dips();
        if let Some(model)=self.model.as_mut() { model.resize(width); }
        Ok(())
    }

    pub(super) unsafe fn resize(&mut self)->Result<(),String> {
        self.reposition()?;
        self.rebuild(false)
    }

    unsafe fn clear_controls(&mut self) {
        for tile in self.tiles.drain(..) {
            if IsWindow(tile.hwnd)!=0 {
                RemovePropW(tile.hwnd,wide(SELECTED_PROP).as_ptr());
                DestroyWindow(tile.hwnd);
            }
        }
        for heading in self.headings.drain(..) {
            if IsWindow(heading.hwnd)!=0 {DestroyWindow(heading.hwnd);}
        }
    }

    unsafe fn rebuild(&mut self, keep_grid_focus:bool)->Result<(),String> {
        let had_focus=keep_grid_focus || self.tiles.iter().any(|tile|tile.hwnd==GetFocus());
        if had_focus {SetFocus(self.edit);}
        self.clear_controls();
        self.scroll=0;
        self.content_height=0;
        let Some(model)=self.model.as_ref() else { return Ok(()); };
        let scale=dpi(self.parent);
        let width=rect(self.view).right.max(1);
        let columns=model.columns() as i32;
        let gap=dip(GAP,scale);
        let heading_h=text_dip(HEADING,scale,self.config.text_scale_percent);
        let available=(width-gap*(columns-1)).max(columns);
        if width<text_dip(64,scale,self.config.text_scale_percent) {return Err("Grid viewport is too narrow.".into());}
        // Near-square angular tiles. Pixel rounding changes widths by at
        // most one pixel, never by an entire DIP column.
        let tile_h=(available/columns).max(1);
        self.row_step=tile_h+gap;
        let mut last:Option<&Section>=None;
        let mut y=0i32;
        for row in model.rows() {
            if last!=Some(&row.section) {
                let heading=control(self.view,"STATIC",row.heading(),0,0)?;
                self.headings.push(Heading{hwnd:heading,content:RECT{left:0,top:y,right:width,bottom:y+heading_h}});
                y+=heading_h;
                last=Some(&row.section);
            }
            for (col,&index) in row.cells.iter().enumerate() {
                let col=col as i32;
                let id=model.id(index).ok_or("Grid catalog mismatch")?.clone();
                let label=model.label(index).ok_or("Grid label missing")?;
                let accessible=model.accessible_label(index).ok_or("Grid accessible label missing")?;
                let detail=accessible.strip_prefix(label).and_then(|s|s.strip_prefix(", ")).unwrap_or(&accessible);
                let title=format!("{label}\n{detail}");
                let control_id=FIRST_TILE_ID+self.tiles.len() as i32;
                if control_id>LAST_TILE_ID { return Err("Grid tile capacity exceeded.".into()); }
                let hwnd=control(self.view,"BUTTON",&title,control_id,WS_TABSTOP|WS_CLIPSIBLINGS|BS_OWNERDRAW as u32|BS_NOTIFY as u32)?;
                let token=self.next_token;
                self.next_token=self.next_token.checked_add(1).filter(|n|*n<=isize::MAX as usize).ok_or("Grid binding exhausted")?;
                SetWindowLongPtrW(hwnd,GWLP_USERDATA,token as isize);
                if GetWindowLongPtrW(hwnd,GWLP_USERDATA)!=token as isize {return Err("Grid tile binding failed.".into());}
                let left=available*col/columns+gap*col;
                let right=available*(col+1)/columns+gap*col;
                self.tiles.push(Tile{hwnd,token,id,content:RECT{left,top:y,right,bottom:y+tile_h}});
            }
            y+=tile_h+gap;
        }
        self.content_height=y.saturating_sub(gap);
        self.set_font();
        self.update_selection(true)?;
        if had_focus { self.focus_selected(); }
        Ok(())
    }

    unsafe fn update_scroll(&mut self)->Result<(),String> {
        let page=rect(self.view).bottom.max(1);
        let max=self.content_height.saturating_sub(page).max(0);
        self.scroll=self.scroll.clamp(0,max);
        let info=SCROLLINFO{cbSize:std::mem::size_of::<SCROLLINFO>() as u32,
            fMask:SIF_RANGE|SIF_PAGE|SIF_POS|SIF_DISABLENOSCROLL,
            nMin:0,nMax:self.content_height.saturating_sub(1).max(0),nPage:page as u32,nPos:self.scroll,nTrackPos:0};
        SetScrollInfo(self.view,SB_VERT,&info,1);
        for (hwnd,r) in self.tiles.iter().map(|t|(t.hwnd,t.content))
            .chain(self.headings.iter().map(|h|(h.hwnd,h.content))) {
            if MoveWindow(hwnd,r.left,r.top-self.scroll,(r.right-r.left).max(1),(r.bottom-r.top).max(1),1)==0 {
                return Err("Grid tile layout failed.".into());
            }
        }
        InvalidateRect(self.view,null(),1);
        Ok(())
    }

    fn selected_tile(&self)->Option<&Tile> {
        let id=self.model.as_ref()?.selected_id()?;
        self.tiles.iter().find(|tile| &tile.id==id)
    }

    unsafe fn on_screen(&self,tile:&Tile)->bool {
        let page=rect(self.view).bottom.max(1);
        tile.content.bottom>self.scroll && tile.content.top<self.scroll+page
    }

    unsafe fn focus_selected(&self) {
        if let Some(tile)=self.selected_tile(){SetFocus(tile.hwnd);}else{SetFocus(self.edit);}
    }

    unsafe fn update_selection(&mut self,reveal:bool)->Result<(),String> {
        let selected=self.model.as_ref().and_then(|m|m.selected_id());
        let pin=selected.is_some_and(|id|self.model.as_ref().unwrap().pins().any(|p|p==id));
        let prop=wide(SELECTED_PROP);
        for tile in &self.tiles {
            if selected==Some(&tile.id) {
                if SetPropW(tile.hwnd,prop.as_ptr(),1usize as HANDLE)==0 {return Err("Could not highlight selected app.".into());}
            } else {
                RemovePropW(tile.hwnd,prop.as_ptr());
            }
            InvalidateRect(tile.hwnd,null(),1);
        }
        let pin_token=self.selected_tile().map(|tile|tile.token).unwrap_or(0);
        SetWindowLongPtrW(self.pin,GWLP_USERDATA,pin_token as isize);
        EnableWindow(self.pin,selected.is_some() as BOOL);
        SetWindowTextW(self.pin,wide(if pin{"Unpin"}else{"Pin"}).as_ptr());
        let mode=if self.store.is_some(){"Pins saved locally."}else{"Pins session only."};
        let missing=self.book.pins().len().saturating_sub(self.model.as_ref().map(|m|m.pins().count()).unwrap_or(0));
        let pins_status=if missing>0{format!("{mode} {missing} missing → Pins…")}else{mode.into()};
        let status=if self.model.is_none(){"Reading Start Menu…".into()}
            else if self.tiles.is_empty(){format!("No matches. Esc closes.\n{pins_status}")}
            else{format!("{} apps · Enter open · Esc close\n{pins_status}",self.tiles.len())};
        SetWindowTextW(self.footer,wide(status).as_ptr());
        if reveal {
            if let Some(tile)=self.selected_tile() {
                let top=tile.content.top;
                let bottom=tile.content.bottom;
                let page=rect(self.view).bottom.max(1);
                if top<self.scroll { self.scroll=top; }
                else if bottom>self.scroll+page { self.scroll=bottom-page; }
            }
        }
        self.update_scroll()
    }

    unsafe fn scroll_request(&mut self, w: WPARAM)->Result<(),String> {
        let step=self.row_step.max(1);
        let page=rect(self.view).bottom.max(1);
        match (w&0xffff) as i32 {
            SB_LINEUP=>self.scroll=self.scroll.saturating_sub(step),
            SB_LINEDOWN=>self.scroll=self.scroll.saturating_add(step),
            SB_PAGEUP=>self.scroll=self.scroll.saturating_sub(page),
            SB_PAGEDOWN=>self.scroll=self.scroll.saturating_add(page),
            SB_TOP=>self.scroll=0,
            SB_BOTTOM=>self.scroll=self.content_height,
            SB_THUMBTRACK|SB_THUMBPOSITION=>{
                let mut info=SCROLLINFO{cbSize:std::mem::size_of::<SCROLLINFO>() as u32,fMask:SIF_TRACKPOS,..std::mem::zeroed()};
                if GetScrollInfo(self.view,SB_VERT,&mut info)!=0 {self.scroll=info.nTrackPos;}
            }
            _=>return Ok(()),
        }
        self.update_scroll()
    }

    pub(super) fn handles_stale_action(&self,msg:&MSG,key:u16)->bool {
        (msg.hwnd==self.parent && matches!(msg.message,OPEN|FOCUS|PIN))
            || ((key==VK_RETURN || key==VK_UP || key==VK_DOWN || key==VK_LEFT || key==VK_RIGHT || key==VK_HOME || key==VK_END)
                && (msg.hwnd==self.edit || self.tiles.iter().any(|tile|tile.hwnd==msg.hwnd)))
    }

    pub(super) unsafe fn event(&mut self,msg:&MSG,key:u16,close:HWND)->Result<Action,String> {
        if msg.hwnd==self.parent {
            match msg.message {
                RESIZE=>{self.resize()?;return Ok(Action::Handled);}
                RESTYLE=>{
                    InvalidateRect(self.view,null(),1);
                    InvalidateRect(self.pin,null(),1);
                    InvalidateRect(self.manage,null(),1);
                    for tile in &self.tiles {InvalidateRect(tile.hwnd,null(),1);}
                    for heading in &self.headings {InvalidateRect(heading.hwnd,null(),1);}
                    return Ok(Action::Handled);
                }
                SCROLL=>{self.scroll_request(msg.wParam)?;return Ok(Action::Handled);}
                OPEN|FOCUS=>{
                    // Check both a never-reused per-binding token and HWND:
                    // a queued click must not launch another app after filtering.
                    if let Some(tile)=self.tiles.iter().find(|tile|tile.token==msg.wParam && tile.hwnd==msg.lParam as HWND) {
                        if msg.message==FOCUS && GetFocus()!=tile.hwnd {return Ok(Action::Handled);}
                        if msg.message==OPEN && !self.on_screen(tile) {return Ok(Action::Handled);}
                        let id=tile.id.clone();
                        if let Some(model)=self.model.as_mut(){model.select(&id);}
                        self.update_selection(true)?;
                        if msg.message==OPEN {
                            if let Some(entry)=self.model.as_ref().and_then(|m|m.explicit_target(&id)) {
                                return Ok(Action::Open(entry.clone()));
                            }
                        }
                    }
                    return Ok(Action::Handled);
                }
                PIN=>{
                    if msg.lParam as HWND!=self.pin || self.selected_tile().map(|tile|tile.token)!=Some(msg.wParam) {
                        return Ok(Action::Handled);
                    }
                    self.toggle_pin()?;
                    return Ok(Action::Handled);
                }
                MANAGE=>{
                    if msg.lParam as HWND==self.manage && IsWindowEnabled(self.manage)!=0{
                        self.manage_pins()?;
                    }
                    return Ok(Action::Handled);
                }
                _=>{}
            }
        }
        if msg.message==WM_MOUSEWHEEL {
            let mut r:RECT=std::mem::zeroed();
            let x=(msg.lParam as u16 as i16) as i32;
            let y=(((msg.lParam as usize>>16) as u16) as i16) as i32;
            if GetWindowRect(self.view,&mut r)!=0 && x>=r.left && x<r.right && y>=r.top && y<r.bottom {
                self.wheel=self.wheel.saturating_add(((msg.wParam>>16) as u16 as i16) as i32);
                let ticks=self.wheel/120;
                self.wheel%=120;
                self.scroll=self.scroll.saturating_sub(ticks.saturating_mul(self.row_step.max(1)));
                self.update_scroll()?;
                return Ok(Action::Handled);
            }
        }
        let tile_focused=self.tiles.iter().any(|tile|tile.hwnd==msg.hwnd);
        if key==VK_TAB {
            let focus=GetFocus();
            let backwards=GetKeyState(VK_SHIFT as i32)<0;
            let mut order=vec![self.edit];
            if let Some(tile)=self.selected_tile(){order.push(tile.hwnd);}
            if IsWindowEnabled(self.pin)!=0 {order.push(self.pin);}
            if IsWindowEnabled(self.manage)!=0{order.push(self.manage);}
            order.push(close);
            let current=order.iter().position(|&h|h==focus).unwrap_or(0);
            let next=if backwards{(current+order.len()-1)%order.len()}else{(current+1)%order.len()};
            SetFocus(order[next]);
            return Ok(Action::Handled);
        }
        if key==VK_RETURN && (msg.lParam as usize & (1usize<<30))!=0 {
            return Ok(Action::Handled); // no repeated launch/pin while Enter is held
        }
        if key==VK_RETURN && msg.hwnd==close {return Ok(Action::Close);}
        if key==VK_RETURN && msg.hwnd==self.manage && IsWindowEnabled(self.manage)!=0{
            PostMessageW(self.parent,MANAGE,0,self.manage as LPARAM);
            return Ok(Action::Handled);
        }
        if key==VK_RETURN && msg.hwnd==self.pin && IsWindowEnabled(self.pin)!=0 {
            let token=GetWindowLongPtrW(self.pin,GWLP_USERDATA);
            if token>0 {PostMessageW(self.parent,PIN,token as WPARAM,self.pin as LPARAM);}
            return Ok(Action::Handled);
        }
        if key==VK_RETURN && (msg.hwnd==self.edit || tile_focused) {
            if GetFocus()!=msg.hwnd {return Ok(Action::Handled);}
            if tile_focused {
                if let Some(tile)=self.tiles.iter().find(|tile|tile.hwnd==msg.hwnd) {
                    let id=tile.id.clone();
                    if let Some(model)=self.model.as_mut(){model.select(&id);}
                    self.update_selection(true)?;
                }
            }
            if self.selected_tile().is_some_and(|tile|!self.on_screen(tile)) {
                self.update_selection(true)?;
                return Ok(Action::Handled); // reveal before a further deliberate Enter
            }
            if let Some(entry)=self.model.as_ref().and_then(|m|m.selected_id().and_then(|id|m.explicit_target(id))) {
                return Ok(Action::Open(entry.clone()));
            }
            return Ok(Action::Handled);
        }
        if msg.hwnd==self.edit && (key==VK_DOWN || key==VK_UP) {
            self.update_selection(true)?;
            self.focus_selected();
            return Ok(Action::Handled);
        }
        if tile_focused && GetFocus()==msg.hwnd {
            let direction=match key {
                VK_LEFT=>Some(Direction::Left),VK_RIGHT=>Some(Direction::Right),
                VK_UP=>Some(Direction::Up),VK_DOWN=>Some(Direction::Down),
                VK_HOME=>Some(Direction::Home),VK_END=>Some(Direction::End),_=>None,
            };
            if let Some(direction)=direction {
                if let Some(tile)=self.tiles.iter().find(|tile|tile.hwnd==msg.hwnd) {
                    let id=tile.id.clone();
                    if let Some(model)=self.model.as_mut(){model.select(&id);model.navigate(direction);}
                }
                self.update_selection(true)?;
                self.focus_selected();
                return Ok(Action::Handled);
            }
        }
        Ok(Action::Pass)
    }
}

impl Drop for GridView {
    fn drop(&mut self) {
        unsafe {
            self.clear_controls();
            if IsWindow(self.pin)!=0 {DestroyWindow(self.pin);}
            if IsWindow(self.manage)!=0 {DestroyWindow(self.manage);}
            if IsWindow(self.view)!=0 {DestroyWindow(self.view);}
        }
    }
}
