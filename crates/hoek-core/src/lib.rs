//! Pure event-driven geometry model; one Layout per monitor/workspace.
#![forbid(unsafe_code)]

// Future 2.x read-only, geometry-only overview contract.
pub mod overview_model;
pub mod protocol_model;
pub mod wire_frame;
pub mod read_only_ipc;
pub mod overview_client;
pub mod module_manifest;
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
pub struct Layout {
    columns: Vec<Column>, selected: usize, gap: i32, percent: u8, scroll: i64,
    // Focus identity and its leading edge relative to the inner viewport
    // observed at the last layout. Preserve it when other columns disappear.
    anchor: Option<(WindowId,i64)>,
}
impl Default for Layout { fn default() -> Self { Self::new(8, 48) } }
impl Layout {
    pub fn new(gap_px: i32, default_width_percent: u8) -> Self {
        Self { columns: Vec::new(), selected: 0, gap: gap_px.max(0), percent: default_width_percent.clamp(1,100), scroll: 0, anchor: None }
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
            if self.columns.is_empty(){self.scroll=0;self.anchor=None;}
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
            Direction::Left if ci>0=>{self.columns.swap(ci,ci-1);self.selected-=1;self.anchor=None;}
            Direction::Right if ci+1<count=>{self.columns.swap(ci,ci+1);self.selected+=1;self.anchor=None;}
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
        self.selected=dst;self.anchor=None;
        if empty {self.columns.remove(src);if src<dst{self.selected-=1;}}
        true
    }
    pub fn unstack_focused(&mut self)->bool{
        let Some(c)=self.columns.get_mut(self.selected) else{return false};
        if c.rows.len()<=1{return false;}
        let id=c.rows.remove(c.selected);c.selected=c.selected.min(c.rows.len()-1);
        self.selected+=1;self.columns.insert(self.selected,Column::new(id));self.anchor=None;true
    }
    pub fn resize_focused(&mut self,delta_px:i32,area:Rect)->bool{
        let (_,inner)=axis(i64::from(area.width),i64::from(self.gap));
        let Some(c)=self.columns.get_mut(self.selected) else{return false};
        if inner==0{return false;}
        let old=c.width(inner,self.percent);let next=(old+i64::from(delta_px)).clamp(1,inner);
        if old==next{return false;} c.fixed_width=Some(next as i32);true
    }
    /// O(columns + tiles), on demand. Maximize usable complete columns
    /// without cropping the focused tile; preserve the nearest preferred camera offset.
    pub fn placements(&mut self,area:Rect)->Vec<Placement>{
        let gap=i64::from(self.gap);
        let (gx,vw)=axis(i64::from(area.width),gap);let (gy,vh)=axis(i64::from(area.height),gap);
        let mut rail=0i64;
        let mut spans=Vec::with_capacity(self.columns.len());
        for (i,c) in self.columns.iter().enumerate(){
            if i!=0{rail=rail.saturating_add(gx);}
            let right=rail.saturating_add(c.width(vw,self.percent));
            spans.push((rail,right));rail=right;
        }
        if let Some(&(start,_))=spans.get(self.selected) {
            let focus=self.focused().expect("nonempty column");
            let preferred=self.anchor.filter(|(id,_)|*id==focus)
                .map_or(self.scroll,|(_,x)|start.saturating_sub(x));
            // Select a camera position that guarantees focus visibility, then
            // favors whole columns. Windows cannot clip arbitrary client
            // windows at the output boundary; a partially visible sliver is
            // not useful when the host must park it to avoid monitor bleed.
            self.scroll=choose_scroll(&spans,self.selected,vw,gx,preferred);
            self.anchor=Some((focus,start.saturating_sub(self.scroll)));
        }else{self.scroll=0;self.anchor=None;}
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
/// Independent camera policy, using nonnegative rail coordinates. All
/// candidates keep the focused column fully inside the padded viewport.
/// Candidate score counts only complete columns inside the physical work
/// area (including allowed outer gap); tie-break by count then movement.
/// Each boundary is a possible discontinuity in complete visibility, so
/// testing both edge-aligned offsets and the preferred offset is sufficient.
fn choose_scroll(spans:&[(i64,i64)],selected:usize,vw:i64,gap:i64,preferred:i64)->i64 {
    if vw==0||spans.is_empty(){return 0;}
    let (a,b)=spans[selected];
    let last=spans.last().unwrap().1;
    let low=b.saturating_sub(vw).max(0);
    let high=a.min(last.saturating_sub(vw).max(0));
    // Spans are clamped to at most vw; selected range cannot be empty.
    let low=low.min(high);
    let preferred=preferred.clamp(low,high);
    let mut prefix=Vec::with_capacity(spans.len()+1);prefix.push(0i64);
    for &(l,r) in spans{
        prefix.push(prefix.last().copied().unwrap().saturating_add(r.saturating_sub(l)));
    }
    let make_score=|s:i64,first:usize,after:usize|{
        let count=after.saturating_sub(first);
        let pixels=if count==0{0}else{prefix[after].saturating_sub(prefix[first])};
        (pixels,count,std::cmp::Reverse(s.abs_diff(preferred)),std::cmp::Reverse(s))
    };
    let p_start=preferred.saturating_sub(gap);
    let p_end=preferred.saturating_add(vw).saturating_add(gap);
    let mut best=preferred;
    let mut best_score=make_score(preferred,spans.partition_point(|&(l,_)|l<p_start),
        spans.partition_point(|&(_,r)|r<=p_end));
    // The full-column score changes only when a column enters or leaves the
    // real work area. Both boundary streams are sorted along the rail. Merge
    // them, tracking first/after indices monotonically instead of performing
    // two searches per candidate (linear time even with numerous columns).
    let mut first=0usize;let mut after=0usize;
    let mut consider=|candidate:i64|{
        let s=candidate.clamp(low,high);
        let screen_start=s.saturating_sub(gap);
        let screen_end=s.saturating_add(vw).saturating_add(gap);
        while first<spans.len() && spans[first].0<screen_start{first+=1;}
        while after<spans.len() && spans[after].1<=screen_end{after+=1;}
        let value=make_score(s,first,after);
        if value>best_score{best=s;best_score=value;}
    };
    consider(low);
    let mut left=0usize;let mut right=0usize;
    while left<spans.len() || right<spans.len(){
        let a=spans.get(left).map(|p|p.0.saturating_add(gap));
        let b=spans.get(right).map(|p|p.1.saturating_sub(vw).saturating_sub(gap));
        match(a,b){
            (Some(x),Some(y)) if x<=y=>{consider(x);left+=1;}
            (Some(_),Some(y))=>{consider(y);right+=1;}
            (Some(x),None)=>{consider(x);left+=1;}
            (None,Some(y))=>{consider(y);right+=1;}
            (None,None)=>break,
        }
    }
    consider(high);
    best
}
fn axis(length:i64,gap:i64)->(i64,i64){let len=length.max(0);let g=gap.min((len-1).max(0)/2);(g,len-2*g)}
fn i32_sat(n:i64)->i32{n.clamp(i64::from(i32::MIN),i64::from(i32::MAX)) as i32}

#[cfg(test)]
mod camera_tests{
    use super::*;
    #[test]fn complete_column_beats_two_unusable_slivers(){
        let spans=[(0,390),(400,790),(800,1190)];
        // Focus is already visible at 195, but both adjacent columns would be
        // parked by the Win32 host. Either edge alignment is better. Equal
        // distance/area is resolved deterministically toward the left.
        assert_eq!(choose_scroll(&spans,1,800,0,195),0);
        // Prefer nearer alignment when equally good.
        assert_eq!(choose_scroll(&spans,1,800,0,220),390);
    }
    #[test]fn keeps_current_camera_when_equally_useful(){
        assert_eq!(choose_scroll(&[(0,100),(110,210),(220,320)],1,210,10,5),5);
    }
    #[test]fn linear_camera_matches_exhaustive_search(){
        let mut rng=7u32;
        let mut next=||{rng=rng.wrapping_mul(1664525).wrapping_add(1013904223);rng};
        for _ in 0..750{
            let vw=1+i64::from(next()%100);let gap=i64::from(next()%15);
            let n=1+(next()%16)as usize;let mut spans=Vec::new();let mut end=0i64;
            for _ in 0..n{let l=end;end=l+1+i64::from(next()%(vw as u32));spans.push((l,end));end+=gap;}
            let selected=(next()as usize)%n;let prior=i64::from(next())%(end+1);
            let (l,r)=spans[selected];let low=(r-vw).max(0);let high=l.min((spans.last().unwrap().1-vw).max(0));
            let prefer=prior.clamp(low,high);
            let score=|s:i64|{
                let mut pixels=0i64;let mut count=0usize;
                for &(a,b) in &spans{if a>=s-gap&&b<=s+vw+gap{pixels+=b-a;count+=1;}}
                (pixels,count,std::cmp::Reverse(s.abs_diff(prefer)),std::cmp::Reverse(s))
            };
            let expected=(low..=high).max_by_key(|&s|score(s)).unwrap();
            assert_eq!(choose_scroll(&spans,selected,vw,gap,prior),expected);
        }
    }
    #[test]fn extreme_rail_and_zero_width_are_safe(){
        let m=i64::MAX-1;
        assert_eq!(choose_scroll(&[(0,1),(m-100,m)],1,100,0,0),m-100);
        assert_eq!(choose_scroll(&[(0,0)],0,0,0,0),0);
    }
}
