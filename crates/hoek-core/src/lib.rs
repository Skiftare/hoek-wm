//! Pure event-driven geometry model; one Layout per monitor/workspace.
#![forbid(unsafe_code)]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct WindowId(pub u64);
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct Rect { pub x: i32, pub y: i32, pub width: i32, pub height: i32 }
impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self { Self { x, y, width, height } }
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Direction { Left, Right, Up, Down }
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct Placement {
    pub id: WindowId,
    /// Full unclipped rectangle; host chooses how to handle monitor seams.
    pub rect: Rect,
    /// Positive intersection with the viewport.
    pub visible: bool,
}
#[derive(Clone, Debug)]
struct Column { rows: Vec<WindowId>, selected: usize, fixed_width: Option<i32> }
impl Column {
    fn new(id: WindowId) -> Self { Self { rows: vec![id], selected: 0, fixed_width: None } }
    fn width(&self, inner: i64, percent: u8) -> i64 {
        if inner == 0 { return 0; }
        self.fixed_width.map(i64::from).unwrap_or(inner * i64::from(percent) / 100).clamp(1, inner)
    }
}
#[derive(Clone, Debug)]
pub struct Layout { columns: Vec<Column>, selected: usize, gap: i32, percent: u8, scroll: i64 }
impl Default for Layout { fn default() -> Self { Self::new(8, 48) } }
impl Layout {
    pub fn new(gap_px: i32, default_width_percent: u8) -> Self {
        Self { columns: Vec::new(), selected: 0, gap: gap_px.max(0), percent: default_width_percent.clamp(1,100), scroll: 0 }
    }
    pub fn set_gap(&mut self, px: i32) { self.gap = px.max(0); }
    pub fn set_default_width_percent(&mut self, p: u8) { self.percent = p.clamp(1,100); }
    pub fn is_empty(&self) -> bool { self.columns.is_empty() }
    pub fn len(&self) -> usize { self.columns.iter().map(|c| c.rows.len()).sum() }
    pub fn contains(&self, id: WindowId) -> bool { self.find(id).is_some() }
    pub fn scroll_x(&self) -> i64 { self.scroll }
    fn find(&self, id: WindowId) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(i,c)| c.rows.iter().position(|&w| w == id).map(|j|(i,j)))
    }
    pub fn focused(&self) -> Option<WindowId> { self.columns.get(self.selected).map(|c|c.rows[c.selected]) }
    /// Insert immediately to the right of active column. Duplicate announcements are no-ops.
    pub fn add(&mut self, id: WindowId) -> bool {
        if self.contains(id) { return false; }
        let i=if self.is_empty(){0}else{self.selected+1};
        self.columns.insert(i,Column::new(id)); self.selected=i; true
    }
    pub fn remove(&mut self, id: WindowId) -> bool {
        let Some((ci,ri))=self.find(id) else {return false};
        let col=&mut self.columns[ci]; col.rows.remove(ri);
        if col.rows.is_empty() {
            self.columns.remove(ci);
            if ci<self.selected {self.selected-=1;} else if ci==self.selected {self.selected=ci.min(self.columns.len().saturating_sub(1));}
            if self.columns.is_empty(){self.scroll=0;}
        } else if ri<col.selected {col.selected-=1;} else if ri==col.selected {col.selected=ri.min(col.rows.len()-1);}
        true
    }
    pub fn focus(&mut self,id:WindowId)->bool {
        let Some((ci,ri))=self.find(id) else{return false};
        self.selected=ci; self.columns[ci].selected=ri; true
    }
    /// No wrapping; horizontal movements remember the last selected row.
    pub fn focus_direction(&mut self,dir:Direction)->Option<WindowId>{
        let ci=self.selected; let count=self.columns.len(); let col=self.columns.get_mut(ci)?;
        match dir {
            Direction::Up if col.selected>0 => col.selected-=1,
            Direction::Down if col.selected+1<col.rows.len()=>col.selected+=1,
            Direction::Left if ci>0=>self.selected-=1,
            Direction::Right if ci+1<count=>self.selected+=1,
            _=>return None,
        }
        self.focused()
    }
    pub fn move_focused(&mut self,dir:Direction)->bool{
        let ci=self.selected; let count=self.columns.len();
        let Some(col)=self.columns.get_mut(ci) else{return false}; let ri=col.selected;
        match dir {
            Direction::Up if ri>0=>{col.rows.swap(ri,ri-1);col.selected-=1;}
            Direction::Down if ri+1<col.rows.len()=>{col.rows.swap(ri,ri+1);col.selected+=1;}
            Direction::Left if ci>0=>{self.columns.swap(ci,ci-1);self.selected-=1;}
            Direction::Right if ci+1<count=>{self.columns.swap(ci,ci+1);self.selected+=1;}
            _=>return false,
        }
        true
    }
    pub fn stack_focused(&mut self,dir:Direction)->bool{
        let src=self.selected;
        let dst=match dir{Direction::Left if src>0=>src-1,Direction::Right if src+1<self.columns.len()=>src+1,_=>return false};
        let col=&mut self.columns[src];let id=col.rows.remove(col.selected);
        let empty=col.rows.is_empty(); col.selected=col.selected.min(col.rows.len().saturating_sub(1));
        let target=&mut self.columns[dst];target.rows.push(id);target.selected=target.rows.len()-1;
        self.selected=dst;
        if empty {self.columns.remove(src);if src<dst{self.selected-=1;}}
        true
    }
    pub fn unstack_focused(&mut self)->bool{
        let Some(c)=self.columns.get_mut(self.selected) else{return false};
        if c.rows.len()<=1{return false;}
        let id=c.rows.remove(c.selected);c.selected=c.selected.min(c.rows.len()-1);
        self.selected+=1;self.columns.insert(self.selected,Column::new(id));true
    }
    pub fn resize_focused(&mut self,delta_px:i32,area:Rect)->bool{
        let (_,inner)=axis(i64::from(area.width),i64::from(self.gap));
        let Some(c)=self.columns.get_mut(self.selected) else{return false};
        if inner==0{return false;}
        let old=c.width(inner,self.percent);let next=(old+i64::from(delta_px)).clamp(1,inner);
        if old==next{return false;} c.fixed_width=Some(next as i32);true
    }
    /// O(columns + tiles), on demand. Retain the viewport until focus would leave it.
    pub fn placements(&mut self,area:Rect)->Vec<Placement>{
        let gap=i64::from(self.gap);
        let (gx,vw)=axis(i64::from(area.width),gap);let (gy,vh)=axis(i64::from(area.height),gap);
        let mut rail=0i64;let (mut sel_left,mut sel_right)=(0,0);
        for (i,c) in self.columns.iter().enumerate(){
            if i!=0{rail=rail.saturating_add(gx);}
            let right=rail.saturating_add(c.width(vw,self.percent));
            if i==self.selected{sel_left=rail;sel_right=right;}rail=right;
        }
        self.scroll=self.scroll.min((rail-vw).max(0));
        if sel_left<self.scroll{self.scroll=sel_left;}
        if sel_right-self.scroll>vw{self.scroll=sel_right-vw;}
        let mut out=Vec::with_capacity(self.len());let mut left=-self.scroll;
        for c in &self.columns{
            let width=c.width(vw,self.percent);let n=c.rows.len() as i64;
            let rg=if n>1{gy.min((vh-n).max(0)/(n-1))}else{0};
            let avail=vh-rg*(n-1);let (base,rem)=(avail/n,avail%n);
            let first_extra=if base==0&&rem>0{(c.selected as i64+1-rem).max(0)}else{0};
            let mut top=i64::from(area.y)+gy;
            for (j,&id) in c.rows.iter().enumerate(){
                let row=j as i64;let height=base+if row>=first_extra&&row<first_extra+rem{1}else{0};
                let rect=Rect::new(i32_sat(left.saturating_add(i64::from(area.x)+gx)),i32_sat(top),width as i32,height as i32);
                let visible=width>0&&height>0&&left<vw&&left.saturating_add(width)>0;
                out.push(Placement{id,rect,visible});top+=height+rg;
            }
            left=left.saturating_add(width).saturating_add(gx);
        }
        out
    }
}
fn axis(length:i64,gap:i64)->(i64,i64){let len=length.max(0);let g=gap.min((len-1).max(0)/2);(g,len-2*g)}
fn i32_sat(n:i64)->i32{n.clamp(i64::from(i32::MIN),i64::from(i32::MAX)) as i32}
