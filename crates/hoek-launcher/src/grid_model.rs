//! Future native launcher grid state. Pure model; no filesystem, launch,
//! windowing, persistence or network side effects. Feed only the existing
//! vetted local Start Menu shortcut scan. A renderer must perform the same
//! existing launch-time shortcut/ancestor revalidation before ShellExecute.
use crate::search::{filter, Entry};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

const MAX_PINS: usize = 128;
const MAX_COLUMNS: usize = 8;
const CELL_MIN_DIP: u32 = 144;
const GAP_DIP: u32 = 8;

/// Relative to a documented, local FOLDERID_Programs or CommonPrograms
/// directory, not an absolute path, label, application command or executable.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum MenuRoot { User, Common }

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ShortcutId {
    root: MenuRoot,
    relative: PathBuf,
}
impl ShortcutId {
    /// Used when decoding explicitly saved pins. This never grants filesystem
    /// access. Only an exact match in a fresh vetted catalog is selectable.
    pub fn from_relative(root: MenuRoot, relative: PathBuf) -> Option<Self> {
        if relative.as_os_str().is_empty()
            || !relative.components().all(|c| matches!(c, Component::Normal(_)))
            || !relative.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            return None;
        }
        // Store normalized lexical components, preserving exact native names
        // (including Unicode). Do not use display labels or lossy case-folding.
        let relative: PathBuf = relative.components().map(|component| component.as_os_str()).collect();
        Some(Self { root, relative })
    }
    pub fn root(&self) -> MenuRoot { self.root }
    pub fn relative(&self) -> &Path { &self.relative }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuDirectory {
    pub root: MenuRoot,
    pub directory: PathBuf,
}

#[derive(Clone, Debug)]
struct Item {
    id: ShortcutId,
    group: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Section { Pinned, Folder(String), Results }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GridRow {
    pub section: Section,
    /// Catalog indices, not user-provided paths; stable only for this model
    /// generation. Headers sit before each section, never in the focus order.
    pub cells: Vec<usize>,
}
impl GridRow {
    pub fn heading(&self) -> &str {
        match &self.section {
            Section::Pinned => "Pinned",
            Section::Folder(group) => group.as_str(),
            Section::Results => "Search results",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction { Left, Right, Up, Down, Home, End }

/// Horizontal wrap uses the visual row order. Vertical moves keep the
/// preferred column even through a short final row of a group. No wrap at the
/// boundaries. Layout inputs are DIPs (the native renderer owns DPI conversion).
pub fn columns_for_width(content_width_dip: u32) -> usize {
    (content_width_dip.saturating_add(GAP_DIP) / (CELL_MIN_DIP + GAP_DIP))
        .clamp(1, MAX_COLUMNS as u32) as usize
}

pub struct GridModel {
    entries: Vec<Entry>,
    items: Vec<Item>,
    pins: Vec<ShortcutId>,
    query: String,
    limit: usize,
    columns: usize,
    rows: Vec<GridRow>,
    selected: Option<ShortcutId>,
    preferred_column: usize,
}

impl GridModel {
    pub fn new(roots: &[MenuDirectory], entries: Vec<Entry>, pins: Vec<ShortcutId>,
               limit: usize, content_width_dip: u32) -> Self {
        let (entries, items) = catalog(roots, entries);
        let mut model = Self {
            entries, items, pins: ordered_unique(pins),
            query: String::new(), limit, columns: columns_for_width(content_width_dip),
            rows: Vec::new(), selected: None, preferred_column: 0,
        };
        model.rebuild();
        model
    }
    /// Re-enumeration (e.g. explicit refresh). Removed entries are never kept
    /// as launch targets; missing pin IDs can remain saved without executing.
    pub fn replace_catalog(&mut self, roots: &[MenuDirectory], entries: Vec<Entry>) {
        (self.entries, self.items) = catalog(roots, entries);
        self.rebuild();
    }
    pub fn set_query(&mut self, query: &str) {
        if self.query != query {
            self.query = query.to_string();
            self.rebuild();
        }
    }
    pub fn resize(&mut self, content_width_dip: u32) {
        let columns = columns_for_width(content_width_dip);
        if columns != self.columns {
            self.columns = columns;
            self.rebuild();
        }
    }
    pub fn columns(&self) -> usize { self.columns }
    pub fn rows(&self) -> &[GridRow] { &self.rows }
    pub fn selected_id(&self) -> Option<&ShortcutId> { self.selected.as_ref() }
    pub fn id(&self, index: usize) -> Option<&ShortcutId> {
        self.items.get(index).map(|item| &item.id)
    }
    pub fn label(&self, index: usize) -> Option<&str> {
        self.entries.get(index).map(|entry| entry.label.as_str())
    }
    pub fn accessible_label(&self, index: usize) -> Option<String> {
        let item = self.items.get(index)?;
        let entry = self.entries.get(index)?;
        // Distinguish same app labels across per-user vs shared Start Menu.
        let scope = match item.id.root { MenuRoot::User => "Your apps", MenuRoot::Common => "All users" };
        let pinned = if self.pins.contains(&item.id) { ", pinned" } else { "" };
        Some(format!("{}, {}, {}{}", entry.label, item.group, scope, pinned))
    }
    pub fn selected_position(&self) -> Option<(usize, usize)> {
        let id = self.selected.as_ref()?;
        self.rows.iter().enumerate().find_map(|(r, row)| {
            row.cells.iter().position(|i| self.items[*i].id.eq(id)).map(|c| (r,c))
        })
    }
    /// Pointer/UIA selection exposes IDs. Ignore stale UI requests for cells
    /// no longer visible after filtering or catalog refresh. Returns true only
    /// when the selection changed.
    pub fn select(&mut self, id: &ShortcutId) -> bool {
        // A native focus notification can confirm a vertical move onto a short row.
        // Re-selecting that tile must not overwrite the preferred column.
        if self.selected_id() == Some(id) { return false; }
        let Some((r,c)) = self.rows.iter().enumerate().find_map(|(r,row)| {
            row.cells.iter().position(|i| self.items[*i].id.eq(id)).map(|c| (r,c))
        }) else { return false; };
        self.select_position(r,c,true)
    }
    /// The caller executes only on an explicit Enter/click action. No fallback
    /// to another app if the expected selection became stale between events.
    pub fn explicit_target(&self, expected: &ShortcutId) -> Option<&Entry> {
        if self.selected_id()? != expected { return None; }
        let (r,c) = self.selected_position()?;
        self.entries.get(self.rows[r].cells[c])
    }
    /// Explicit user action only; no inferred favorites, telemetry or history.
    /// Return false for stale IDs, a full pin store, or an unchanged preference.
    pub fn set_pinned(&mut self, expected: &ShortcutId, pinned: bool) -> bool {
        if self.explicit_target(expected).is_none() { return false; }
        let changed = if pinned {
            if self.pins.len() >= MAX_PINS || self.pins.contains(expected) { return false; }
            self.pins.push(expected.clone());
            true
        } else if let Some(i)=self.pins.iter().position(|p|p==expected) {
            self.pins.remove(i);true
        } else {false};
        if changed { self.rebuild(); }
        changed
    }
    /// Serialize only root + relative shortcut IDs, never absolute command
    /// paths. Rendering/model construction itself must not write preferences.
    pub fn pins(&self) -> impl Iterator<Item=&ShortcutId> { self.pins.iter() }
    pub fn catalog_ids(&self) -> impl Iterator<Item=&ShortcutId> { self.items.iter().map(|item|&item.id) }
    /// Input order is explicit preference order. The caller resolves stored
    /// IDs against the current catalog before handing them to the model.
    pub fn set_pin_order(&mut self, pins:Vec<ShortcutId>) {
        self.pins=ordered_unique(pins);
        self.rebuild();
    }
    /// Explicit removal also supports stale saved pins in a settings view,
    /// where they cannot be shown in the grid or launched.
    pub fn remove_pin(&mut self, id: &ShortcutId) -> bool {
        let Some(i)=self.pins.iter().position(|p|p==id) else{return false;};
        self.pins.remove(i);
        self.rebuild();
        true
    }
    pub fn navigate(&mut self, direction: Direction) -> bool {
        let Some((r,c)) = self.selected_position() else { return false; };
        let next = match direction {
            Direction::Left if c > 0 => Some((r,c-1)),
            Direction::Left if r > 0 => Some((r-1,self.rows[r-1].cells.len()-1)),
            Direction::Right if c+1 < self.rows[r].cells.len() => Some((r,c+1)),
            Direction::Right if r+1 < self.rows.len() => Some((r+1,0)),
            Direction::Up if r > 0 => Some((r-1,self.preferred_column.min(self.rows[r-1].cells.len()-1))),
            Direction::Down if r+1 < self.rows.len() => Some((r+1,self.preferred_column.min(self.rows[r+1].cells.len()-1))),
            Direction::Home => Some((0,0)),
            Direction::End => self.rows.last().map(|row| (self.rows.len()-1,row.cells.len()-1)),
            _ => None,
        };
        next.is_some_and(|(row,col)| self.select_position(row,col,
            !matches!(direction,Direction::Up|Direction::Down)))
    }
    fn select_position(&mut self, r: usize, c: usize, remember: bool) -> bool {
        let Some(i) = self.rows.get(r).and_then(|row| row.cells.get(c)) else { return false };
        let id = self.items[*i].id.clone();
        let changed = self.selected.as_ref() != Some(&id);
        self.selected = Some(id);
        if remember { self.preferred_column = c; }
        changed
    }
    fn push_section(&mut self, section: Section, indices: &[usize]) {
        self.rows.extend(indices.chunks(self.columns).map(|chunk| GridRow {
            section: section.clone(), cells: chunk.to_vec(),
        }));
    }
    fn rebuild(&mut self) {
        self.rows.clear();
        if self.query.trim().is_empty() {
            // Search ranking provides deterministic unpinned ordering; pinned
            // shortcuts follow explicit user order, not alphabetical sort.
            // Missing IDs are never synthesized into launchable cells.
            let order=filter(&self.entries,"",self.entries.len());
            let index:BTreeMap<&ShortcutId,usize>=self.items.iter().enumerate().map(|(i,item)|(&item.id,i)).collect();
            let pinned:Vec<_>=self.pins.iter().filter_map(|id|index.get(id).copied()).take(self.limit).collect();
            let remaining = self.limit.saturating_sub(pinned.len());
            let mut groups = BTreeMap::<(String,String),Vec<usize>>::new();
            for i in order.into_iter().filter(|&i| !self.pins.contains(&self.items[i].id)).take(remaining) {
                let name = &self.items[i].group;
                groups.entry((name.to_lowercase(),name.clone())).or_default().push(i);
            }
            self.push_section(Section::Pinned,&pinned);
            for ((_,name),indices) in groups {
                self.push_section(Section::Folder(name),&indices);
            }
        } else {
            // Filtered search is flat ranked results. A pin cannot override
            // exact matches or fuzzy ordering. This avoids duplicate cells.
            let hits = filter(&self.entries,&self.query,self.limit);
            self.push_section(Section::Results,&hits);
        }
        // Keep the exact shortcut identity, not old ordinal, across filtering,
        // reordering and resize. If it disappears, the shown first result is
        // selected; Enter still requires that exact identity at dispatch time.
        if let Some((r,c)) = self.selected_position() {
            self.select_position(r,c,true);
        } else {
            self.selected = None;
            self.preferred_column = 0;
            self.select_position(0,0,true);
        }
    }
}

fn ordered_unique(ids:Vec<ShortcutId>)->Vec<ShortcutId> {
    let mut seen=BTreeSet::new();
    ids.into_iter().filter(|id|seen.insert(id.clone())).take(MAX_PINS).collect()
}

fn catalog(roots: &[MenuDirectory], entries: Vec<Entry>) -> (Vec<Entry>,Vec<Item>) {
    let mut admitted = Vec::new();
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    // Exactly one root per scope. If input accidentally supplies two roots
    // for the same scope, neither is eligible; an opaque relative ID could
    // otherwise silently refer to a different file after a rescan.
    let mut scope_counts = BTreeMap::<MenuRoot,usize>::new();
    for root in roots {
        *scope_counts.entry(root.root).or_default() += 1;
    }
    for entry in entries {
        // Both roots and entries come from the trusted process's Start Menu
        // scanner. This is a conservative lexical membership check, not a
        // replacement for scanner/launch reparse and fixed-drive checks.
        if !entry.path.is_absolute() { continue; }
        let mut matches = roots.iter().filter_map(|root| {
            if scope_counts.get(&root.root) != Some(&1)
                || !root.directory.is_absolute()
                || root.directory.components().any(|c| matches!(c,Component::ParentDir)) { return None; }
            let relative = entry.path.strip_prefix(&root.directory).ok()?.to_path_buf();
            ShortcutId::from_relative(root.root,relative)
        });
        let Some(id) = matches.next() else { continue; };
        if matches.next().is_some() || !seen.insert(id.clone()) { continue; }
        let group = id.relative.parent().filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "Apps".to_string());
        items.push(Item { id, group });
        admitted.push(entry);
    }
    (admitted,items)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root_path() -> PathBuf {
        if cfg!(windows) { PathBuf::from(r"C:\Programs") } else { PathBuf::from("/Programs") }
    }
    fn roots() -> Vec<MenuDirectory> {
        vec![MenuDirectory{root:MenuRoot::User,directory:root_path()},
            MenuDirectory{root:MenuRoot::Common,directory:root_path().with_file_name("Shared")}]
    }
    fn app(name:&str,folder:&str) -> Entry {
        Entry::new(name.into(),folder.into(),root_path().join(folder).join(format!("{name}.lnk")))
    }
    fn id(name:&str,folder:&str) -> ShortcutId {
        ShortcutId::from_relative(MenuRoot::User,Path::new(folder).join(format!("{name}.lnk"))).unwrap()
    }
    fn labels(m:&GridModel) -> Vec<&str> {
        m.rows().iter().flat_map(|row| row.cells.iter().map(|i|m.label(*i).unwrap())).collect()
    }
    #[test]
    fn columns_are_bounded_and_resize_preserves_identity() {
        assert_eq!(columns_for_width(0),1);
        assert_eq!(columns_for_width(448),3);
        assert_eq!(columns_for_width(u32::MAX),8);
        let mut m=GridModel::new(&roots(),vec![app("A","G"),app("B","G"),app("C","G")],vec![],20,448);
        assert!(m.select(&id("C","G")));
        m.resize(10);
        assert_eq!(m.selected_position(),Some((2,0)));
        assert_eq!(m.selected_id(),Some(&id("C","G")));
    }
    #[test]
    fn stable_identity_across_fuzzy_filter_and_reordered_catalog() {
        let mut m=GridModel::new(&roots(),vec![app("Visual Studio Code","Dev"),app("VSC Viewer","Dev")],vec![],20,500);
        let code=id("Visual Studio Code","Dev");
        m.select(&code);
        m.set_query("vsc");
        assert_eq!(labels(&m),["VSC Viewer","Visual Studio Code"]);
        assert_eq!(m.selected_id(),Some(&code));
        m.replace_catalog(&roots(),vec![app("VSC Viewer","Dev"),app("Visual Studio Code","Dev")]);
        assert_eq!(m.explicit_target(&code).unwrap().label,"Visual Studio Code");
        m.set_query("Viewer");
        assert!(m.explicit_target(&code).is_none());
        assert_eq!(m.selected_id(),Some(&id("VSC Viewer","Dev")));
        m.set_query("nothing matches");
        assert!(m.selected_id().is_none());
        assert!(!m.navigate(Direction::Down));
    }
    #[test]
    fn pins_are_unique_catalog_ids_and_search_respects_rank() {
        let pinned=id("Visual Studio Code","Dev");
        let missing=id("Missing","Other");
        let mut m=GridModel::new(&roots(),vec![app("VSC Viewer","Dev"),app("Visual Studio Code","Dev"),app("A","Tools")],
            vec![pinned.clone(),missing.clone(),pinned.clone()],20,500);
        assert_eq!(m.rows()[0].section,Section::Pinned);
        assert_eq!(labels(&m),["Visual Studio Code","VSC Viewer","A"]);
        assert_eq!(m.pins().count(),2);
        let selected=m.rows()[0].cells[0];
        assert!(m.accessible_label(selected).unwrap().contains("pinned"));
        m.set_query("vsc");
        assert_eq!(labels(&m),["VSC Viewer","Visual Studio Code"]);
        assert!(m.explicit_target(&missing).is_none());
        assert!(!m.set_pinned(&missing,false));
        assert!(m.set_pinned(&pinned,false));
        assert!(m.remove_pin(&missing));
        assert_eq!(m.pins().count(),0);
    }
    #[test]
    fn vertical_navigation_remembers_column_across_short_group_row() {
        let mut m=GridModel::new(&roots(),vec![app("A","A"),app("B","A"),app("C","A"),app("D","B"),
            app("E","C"),app("F","C"),app("G","C")],vec![],20,448);
        m.select(&id("C","A"));
        assert_eq!(m.selected_position(),Some((0,2)));
        assert!(m.navigate(Direction::Down));
        assert_eq!(m.selected_id(),Some(&id("D","B")));
        assert!(m.navigate(Direction::Down));
        assert_eq!(m.selected_id(),Some(&id("G","C")));
        assert!(!m.navigate(Direction::Down));
        assert!(m.navigate(Direction::Up));
        assert!(m.navigate(Direction::Up));
        assert_eq!(m.selected_id(),Some(&id("C","A")));
        m.navigate(Direction::Right);
        assert_eq!(m.selected_id(),Some(&id("D","B")));
        m.navigate(Direction::Home);
        assert_eq!(m.selected_id(),Some(&id("A","A")));
        m.navigate(Direction::End);
        assert_eq!(m.selected_id(),Some(&id("G","C")));
    }
    #[test]
    fn native_focus_sync_preserves_column_through_a_short_row() {
        let mut m=GridModel::new(&roots(),vec![app("A","A"),app("B","A"),app("C","A"),app("D","B"),
            app("E","C"),app("F","C"),app("G","C")],vec![],20,448);
        assert!(m.select(&id("C","A")));
        assert!(m.navigate(Direction::Down));
        // Both the native focus notification and the next arrow key sync the focused tile.
        assert!(!m.select(&id("D","B")));
        assert!(!m.select(&id("D","B")));
        assert!(m.navigate(Direction::Down));
        assert_eq!(m.selected_id(),Some(&id("G","C")));
    }
    #[test]
    fn no_arbitrary_commands_or_non_catalog_targets() {
        assert!(ShortcutId::from_relative(MenuRoot::User,PathBuf::from("../outside.lnk")).is_none());
        assert!(ShortcutId::from_relative(MenuRoot::User,root_path().join("x.lnk")).is_none());
        assert!(ShortcutId::from_relative(MenuRoot::User,PathBuf::from("cmd.exe")).is_none());
        let outside=Entry::new("Outside".into(),"".into(),root_path().join("..").join("outside.lnk"));
        let mut m=GridModel::new(&roots(),vec![outside,app("A","G"),app("A","G")],vec![],10,500);
        assert_eq!(labels(&m),["A"]);
        let a=id("A","G");
        assert!(m.explicit_target(&a).is_some());
        // A catalog entry removed mid-interaction cannot launch, even if a
        // stale render node still sends the earlier opaque ID.
        m.replace_catalog(&roots(),vec![app("B","G")]);
        assert!(m.explicit_target(&a).is_none());
        assert!(!m.select(&a));
        assert!(!m.set_pinned(&a,true));
    }
    #[test]
    fn identical_labels_in_user_and_shared_roots_have_distinct_ids() {
        let roots=roots();
        let other=Entry::new("A".into(),"G".into(),roots[1].directory.join("G").join("A.lnk"));
        let shared=ShortcutId::from_relative(MenuRoot::Common,Path::new("G").join("A.lnk")).unwrap();
        let user=id("A","G");
        let mut m=GridModel::new(&roots,vec![app("A","G"),other],vec![],10,500);
        assert_eq!(labels(&m),["A","A"]);
        assert_ne!(user,shared);
        m.select(&shared);
        let target=m.explicit_target(&shared).unwrap();
        assert_eq!(target.path,roots[1].directory.join("G").join("A.lnk"));
        let (r,c)=m.selected_position().unwrap();
        assert!(m.accessible_label(m.rows()[r].cells[c]).unwrap().contains("All users"));
        assert!(m.set_pinned(&shared,true));
        assert_eq!(m.pins().cloned().collect::<Vec<_>>(),[shared]);
        assert!(m.explicit_target(&user).is_none());
    }
    #[test]
    fn ambiguous_root_scope_fails_closed() {
        let mut roots=roots();
        roots.push(MenuDirectory{root:MenuRoot::User,directory:root_path().with_file_name("Ambiguous")});
        let m=GridModel::new(&roots,vec![app("A","G")],vec![],10,500);
        assert!(m.rows().is_empty());
    }
    #[test]
    fn pinned_section_preserves_exact_user_order(){
        let a=id("A","G");let b=id("B","G");let c=id("C","G");
        let mut m=GridModel::new(&roots(),vec![app("A","G"),app("B","G"),app("C","G")],
            vec![c.clone(),a.clone(),c.clone(),b.clone()],20,500);
        assert_eq!(labels(&m),["C","A","B"]);
        assert_eq!(m.pins().cloned().collect::<Vec<_>>(),[c.clone(),a.clone(),b.clone()]);
        m.select(&a);
        m.set_pin_order(vec![b,c,a.clone()]);
        assert_eq!(labels(&m),["B","C","A"]);
        assert_eq!(m.selected_id(),Some(&a));
        m.set_query("A");
        assert_eq!(labels(&m),["A"]);
    }
    #[test]
    fn bounded_grid_prioritizes_explicit_pins_without_duplicates() {
        let entries=||vec![app("A","G"),app("B","G"),app("C","G")];
        let pinned=id("C","G");
        let m=GridModel::new(&roots(),entries(),vec![pinned],2,500);
        assert_eq!(labels(&m),["C","A"]);
        assert!(GridModel::new(&roots(),entries(),vec![],0,500).rows().is_empty());
    }
}
