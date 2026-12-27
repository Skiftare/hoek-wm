//! Deterministic pure layout stress tests. No Windows native code, external
//! dependencies, timing assertions, or randomized nondeterministic failures.
use hoek_core::{Direction, Layout, Placement, Rect, WindowId};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // Nonzero xorshift64* seed; wrapping multiplication is deliberate.
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn pick(&mut self, n: u64) -> u64 { self.next() % n }
    fn dir(&mut self) -> Direction {
        [Direction::Left, Direction::Right, Direction::Up, Direction::Down][self.pick(4) as usize]
    }
}

fn extent(r: Rect) -> (i64,i64,i64,i64) {
    (i64::from(r.x),i64::from(r.y),
     i64::from(r.x)+i64::from(r.width),i64::from(r.y)+i64::from(r.height))
}
fn inner(area: Rect, gap: i32) -> (i64,i64,i64,i64) {
    let (a,b,_,_)=extent(area);
    let w=i64::from(area.width).max(0);
    let h=i64::from(area.height).max(0);
    let gx=i64::from(gap.max(0)).min((w-1).max(0)/2);
    let gy=i64::from(gap.max(0)).min((h-1).max(0)/2);
    (a+gx,b+gy,a+w-gx,b+h-gy)
}
fn verify(layout:&mut Layout, expected:&BTreeSet<WindowId>, area:Rect, gap:i32) -> Vec<Placement> {
    assert_eq!(layout.len(),expected.len());
    assert_eq!(layout.is_empty(),expected.is_empty());
    assert!(expected.iter().all(|&id|layout.contains(id)));
    let out=layout.placements(area);
    let ids=out.iter().map(|p|p.id).collect::<BTreeSet<_>>();
    assert_eq!(ids.len(),out.len(),"duplicate placement identity");
    assert_eq!(&ids,expected,"lost or added placement identity");
    assert!(layout.scroll_x()>=0);
    if expected.is_empty() {
        assert_eq!(layout.focused(),None);
        assert_eq!(layout.scroll_x(),0);
    }else{
        assert!(expected.contains(&layout.focused().expect("nonempty layout without focus")));
    }
    let scroll=layout.scroll_x();
    assert_eq!(layout.placements(area),out,"same input should not wobble");
    assert_eq!(layout.scroll_x(),scroll,"camera not idempotent");
    let (l,t,r,b)=inner(area,gap);
    let (iw,ih)=(r-l,b-t);
    let gx=l-i64::from(area.x);
    let gy=t-i64::from(area.y);
    for p in &out {
        let (x,y,right,bottom)=extent(p.rect);
        assert!(p.rect.width>=0 && i64::from(p.rect.width)<=iw);
        assert!(p.rect.height>=0 && i64::from(p.rect.height)<=ih);
        assert!(y>=t && bottom<=b,"row escaped vertical work area");
        // Placements are intentionally NOT clipped horizontally. Visible
        // tests positive intersection with the padded viewport, not fit
        // inside physical workarea; the host handles partially visible tiles.
        assert_eq!(p.visible,p.rect.width>0&&p.rect.height>0&&x<r&&right>l);
        if Some(p.id)==layout.focused() && iw>0 && ih>0 {
            assert!(p.visible,"focus tile must have positive area");
            assert!(x>=l&&right<=r,"focused column must fit inside viewport");
        }
    }
    // Ordinary representable geometry with positive width: same x identifies
    // a column. Vertical rows partition the available height without overlap.
    // Degenerate zero-width layouts can intentionally collapse column x.
    if iw>0 {
        let mut cols:BTreeMap<i64,Vec<&Placement>>=BTreeMap::new();
        for p in &out{cols.entry(i64::from(p.rect.x)).or_default().push(p);}
        let mut prior_end=None;
        for (x,rows) in cols {
            let width=i64::from(rows[0].rect.width);
            assert!(width>0);
            if let Some(end)=prior_end{assert_eq!(x,end+gx,"incorrect inter-column gap");}
            prior_end=Some(x+width);
            let mut last=t;
            for (i,p) in rows.iter().enumerate(){
                let (_,y,_,bottom)=extent(p.rect);
                assert_eq!(i64::from(p.rect.width),width);
                assert!(y>=last,"overlapping stack rows");
                assert!(if i==0 {y==t}else{y-last<=gy},"incorrect stack gap");
                last=bottom;
            }
            assert_eq!(last,b,"stack does not partition work area height");
        }
    }
    out
}
fn area_for(rng:&mut Rng)->Rect{
    let x=[-3840,-1920,-137,0,120,2560][rng.pick(6) as usize];
    let y=[-2160,-1080,-19,0,42,1400][rng.pick(6) as usize];
    let widths=[-1,0,1,2,7,31,100,1000,1920,3840,8192];
    let heights=[-5,0,1,2,3,7,19,600,1080,2160];
    Rect::new(x,y,widths[rng.pick(widths.len() as u64) as usize],
             heights[rng.pick(heights.len() as u64) as usize])
}

#[test]
fn operation_sequences_preserve_membership_focus_and_geometry() {
    // At most 48 possible unique IDs, 24 seeds x 800 operations. Stable
    // failing seed/step labels at operation-level assertions aid reproduction.
    for seed in 1..=24u64 {
        let mut rng=Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut layout=Layout::default();
        let mut expected=BTreeSet::new();
        let mut gap=8;
        let mut area=Rect::new(-1920,-160,1920,1080);
        verify(&mut layout,&expected,area,gap);
        for step in 0..800 {
            // Usually target an existing ID, but deliberately exercise
            // duplicate adds, missing removals/focus, and empty-state actions.
            let id=if rng.pick(3)!=0&&!expected.is_empty(){
                *expected.iter().nth(rng.pick(expected.len() as u64) as usize).unwrap()
            }else{WindowId(1+rng.pick(48))};
            let before=layout.focused();
            match rng.pick(15) {
                0|1|2=>{
                    let inserted=expected.insert(id);
                    assert_eq!(layout.add(id),inserted,"seed {seed},step {step}");
                    assert_eq!(layout.focused(),if inserted{Some(id)}else{before});
                }
                3|4=>{
                    let removed=expected.remove(&id);
                    assert_eq!(layout.remove(id),removed,"seed {seed},step {step}");
                    if before!=Some(id){assert_eq!(layout.focused(),before);}
                }
                5=>{
                    let exists=expected.contains(&id);
                    assert_eq!(layout.focus(id),exists);
                    assert_eq!(layout.focused(),if exists{Some(id)}else{before});
                }
                6|7=>{
                    let focused=layout.focus_direction(rng.dir());
                    assert_eq!(layout.focused(),focused.or(before));
                    if let Some(id)=focused{assert_ne!(Some(id),before);}
                }
                8=>{layout.move_focused(rng.dir());assert_eq!(layout.focused(),before);}
                9=>{layout.stack_focused(rng.dir());assert_eq!(layout.focused(),before);}
                10=>{layout.unstack_focused();assert_eq!(layout.focused(),before);}
                11=>{
                    let delta=[i32::MIN,-10000,-1,0,1,123,10000,i32::MAX][rng.pick(8) as usize];
                    layout.resize_focused(delta,area);
                    assert_eq!(layout.focused(),before);
                }
                12=>{
                    gap=[-20,0,1,5,8,90,10000,i32::MAX][rng.pick(8) as usize];
                    layout.set_gap(gap);
                }
                13=>layout.set_default_width_percent([0,1,10,37,48,50,100,255][rng.pick(8) as usize]),
                _=>area=area_for(&mut rng),
            }
            verify(&mut layout,&expected,area,gap);
        }
        // Every tracked window can be released without leaving stale focus,
        // placement or scroll in the previously populated layout.
        while let Some(&id)=expected.iter().next(){
            expected.remove(&id);assert!(layout.remove(id));
            verify(&mut layout,&expected,area,gap);
        }
    }
}

fn widths(l:&mut Layout,area:Rect)->BTreeMap<WindowId,i32>{
    l.placements(area).into_iter().map(|p|(p.id,p.rect.width)).collect()
}
#[test]
fn explicit_widths_survive_default_gap_move_stack_and_temporary_clamp(){
    let area=Rect::new(-1920,-100,1000,900);
    let a=WindowId(1);let b=WindowId(2);let c=WindowId(3);
    let mut l=Layout::new(0,40);
    assert!(l.add(a));assert!(l.resize_focused(125,area)); // 525 px fixed
    assert!(l.add(b));assert!(l.resize_focused(-100,area)); // 300 px fixed
    assert!(l.add(c)); // 400 px default
    assert_eq!(widths(&mut l,area),BTreeMap::from([(a,525),(b,300),(c,400)]));
    l.set_default_width_percent(70);
    assert_eq!(widths(&mut l,area),BTreeMap::from([(a,525),(b,300),(c,700)]));
    l.set_gap(10);
    assert_eq!(widths(&mut l,area),BTreeMap::from([(a,525),(b,300),(c,686)]));
    assert!(l.focus(a));assert!(l.move_focused(Direction::Right));
    assert_eq!(widths(&mut l,area),BTreeMap::from([(a,525),(b,300),(c,686)]));
    // Clamp actual rendered widths on a narrow monitor, never overwrite
    // the fixed size merely because available work area temporarily shrinks.
    let narrow=Rect::new(2560,-720,100,700);
    assert_eq!(widths(&mut l,narrow),BTreeMap::from([(a,80),(b,80),(c,56)]));
    assert_eq!(widths(&mut l,area),BTreeMap::from([(a,525),(b,300),(c,686)]));
    // Stack into b's existing column; destination column owns the width.
    assert!(l.stack_focused(Direction::Left));
    assert_eq!(widths(&mut l,area),BTreeMap::from([(a,300),(b,300),(c,686)]));
    assert!(l.unstack_focused()); // fresh column uses current 70% default
    assert_eq!(widths(&mut l,area),BTreeMap::from([(a,686),(b,300),(c,686)]));
}

#[test]
fn dense_stacks_keep_selected_row_even_when_height_smaller_than_row_count(){
    let mut l=Layout::new(30,100);let n=64;
    let ids=(1..=n).map(WindowId).collect::<BTreeSet<_>>();
    assert!(l.add(WindowId(1)));
    for i in 2..=n {
        assert!(l.add(WindowId(i)));assert!(l.stack_focused(Direction::Left));
    }
    // One column, more rows than physical pixels. Empty rows are allowed
    // at this impossible size, but the selected row must remain visible.
    for h in [1,2,3,17,64,1000] {
        let area=Rect::new(-5120,-100,17,h);
        for &id in &ids {
            assert!(l.focus(id));
            verify(&mut l,&ids,area,30);
        }
    }
}
#[test]
fn extreme_coordinate_arithmetic_saturates_offscreen_without_losing_focus(){
    let mut l=Layout::new(i32::MAX,100);
    let expected=(1..=32).map(WindowId).collect::<BTreeSet<_>>();
    for &id in &expected{assert!(l.add(id));}
    // Offscreen rail coordinates can exceed i32; full placement contract
    // saturates them. Real viewport is still representable. Do not equate
    // saturated offscreen x with an exact mathematical intersection.
    for area in [
        Rect::new(i32::MIN,i32::MIN,1000,1000),
        Rect::new(i32::MAX-1000,i32::MAX-1000,1000,1000),
        Rect::new(-i32::MAX/2,-i32::MAX/2,i32::MAX,i32::MAX),
    ]{
        let (left,top,right,bottom)=inner(area,i32::MAX);
        for &id in &expected{
            assert!(l.focus(id));
            let out=l.placements(area);
            assert_eq!(out.iter().map(|p|p.id).collect::<BTreeSet<_>>(),expected);
            assert_eq!(out.len(),expected.len());
            assert!(l.scroll_x()>=0);
            assert!(out.iter().all(|p|p.rect.width>=0&&p.rect.height>=0));
            let p=out.iter().find(|p|p.id==id).unwrap();
            let (x,y,r,b)=extent(p.rect);
            assert!(p.visible&&x>=left&&r<=right&&y>=top&&b<=bottom);
        }
    }
}
