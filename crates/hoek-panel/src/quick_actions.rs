//! Fixed, shared context-menu policy for primary and multi-monitor panels.
//! There is no URI/parser/string input from configuration or external IPC.
//! Only a result of the panel's own foreground native popup can select one
//! of these typed actions. The Windows adapter opens a system Settings page,
//! not a shell command, and changes no individual setting.
#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowsPage { Sound, Network, DateAndTime }
impl WindowsPage {
    pub const fn uri(self)->&'static str {
        match self {
            Self::Sound=>"ms-settings:sound",
            Self::Network=>"ms-settings:network-status",
            Self::DateAndTime=>"ms-settings:dateandtime",
        }
    }
    pub const fn name(self)->&'static str {
        match self {
            Self::Sound=>"Sound",
            Self::Network=>"Network & internet",
            Self::DateAndTime=>"Date & time",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAction {
    Apps,
    HoekSettings,
    WindowsSettings(WindowsPage),
    Deactivate,
    ExitPanelOnly,
}
impl MenuAction {
    // Preserve legacy command IDs 1–4, reserve nonoverlapping fixed values.
    pub const fn command(self)->i32 {
        match self {
            Self::Apps=>1,
            Self::ExitPanelOnly=>2,
            Self::Deactivate=>3,
            Self::HoekSettings=>4,
            Self::WindowsSettings(WindowsPage::Sound)=>10,
            Self::WindowsSettings(WindowsPage::Network)=>11,
            Self::WindowsSettings(WindowsPage::DateAndTime)=>12,
        }
    }
    /// Win32 text menu with accessible visible names, unique mnemonics,
    /// and escaped literal ampersands (no owner-drawn or icon-only items).
    pub const fn label(self,multi:bool)->&'static str{
        match self {
            Self::Apps=>"Open &apps",
            Self::HoekSettings=>"Open &Hoek settings",
            Self::WindowsSettings(WindowsPage::Sound)=>"Windows &Sound settings",
            Self::WindowsSettings(WindowsPage::Network)=>"Windows &Network && internet settings",
            Self::WindowsSettings(WindowsPage::DateAndTime)=>"Windows Date && &time settings",
            Self::Deactivate=>"&Deactivate Hoek",
            Self::ExitPanelOnly if multi=>"&Exit Hoek panels only",
            Self::ExitPanelOnly=>"&Exit panel only",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuEntry { Item(MenuAction), Separator }

pub fn entries(allow_exit:bool)->impl Iterator<Item=MenuEntry>{
    use MenuAction::*;
    use MenuEntry::*;
    [
        Item(Apps),Item(HoekSettings),Separator,
        Item(WindowsSettings(WindowsPage::Sound)),
        Item(WindowsSettings(WindowsPage::Network)),
        Item(WindowsSettings(WindowsPage::DateAndTime)),
        Separator,Item(Deactivate),
    ].into_iter().chain(allow_exit.then_some(Item(ExitPanelOnly)))
}
/// TrackPopupMenu with TPM_RETURNCMD returns 0 on cancellation/failure.
/// Accept only actions actually displayed under this session's policy.
pub fn resolve(command:i32,allow_exit:bool)->Option<MenuAction>{
    if command<=0{return None;}
    entries(allow_exit).find_map(|e|match e{
        MenuEntry::Item(a) if a.command()==command=>Some(a),
        _=>None,
    })
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::collections::BTreeSet;
    #[test]
    fn exact_closed_windows_settings_allowlist(){
        let pages=[WindowsPage::Sound,WindowsPage::Network,WindowsPage::DateAndTime];
        assert_eq!(pages.map(WindowsPage::uri),["ms-settings:sound","ms-settings:network-status","ms-settings:dateandtime"]);
        for page in pages{
            assert!(!page.name().is_empty());
            assert!(page.uri().chars().all(|c| !matches!(c,'?'|'#'|' '|'\0'|'&'|'/')));
            assert_eq!(resolve(MenuAction::WindowsSettings(page).command(),false),Some(MenuAction::WindowsSettings(page)));
            assert_eq!(resolve(MenuAction::WindowsSettings(page).command(),true),Some(MenuAction::WindowsSettings(page)));
        }
    }
    #[test]
    fn existing_commands_remain_and_exit_is_gated(){
        for (command,a) in [(1,MenuAction::Apps),(3,MenuAction::Deactivate),(4,MenuAction::HoekSettings)]{
            assert_eq!(resolve(command,false),Some(a));
            assert_eq!(resolve(command,true),Some(a));
        }
        assert_eq!(resolve(2,false),None);
        assert_eq!(resolve(2,true),Some(MenuAction::ExitPanelOnly));
        assert_eq!(MenuAction::ExitPanelOnly.label(false),"&Exit panel only");
        assert_eq!(MenuAction::ExitPanelOnly.label(true),"&Exit Hoek panels only");
    }
    #[test]
    fn menu_cancel_and_unknown_ids_never_dispatch(){
        for id in [-100,-1,0,5,6,7,8,9,13,14,1000,i32::MAX]{
            assert_eq!(resolve(id,false),None);
            assert_eq!(resolve(id,true),None);
        }
    }
    #[test]
    fn both_menu_variants_have_unique_positive_ids_names_and_mnemonics(){
        for allow_exit in [false,true]{
            for multi in [false,true]{
                let mut ids=BTreeSet::new();
                let mut mnemonics=BTreeSet::new();
                let ordered:Vec<_>=entries(allow_exit).collect();
                for e in &ordered{
                    if let MenuEntry::Item(a)=e{
                        assert!(a.command()>0&&ids.insert(a.command()));
                        let label=a.label(multi);
                        assert!(!label.is_empty());
                        let mut chars=label.chars();
                        let mut found=Vec::new();
                        while let Some(c)=chars.next(){
                            if c=='&' {
                                let next=chars.next().expect("trailing ampersand");
                                if next!='&'{found.push(next.to_ascii_lowercase());}
                            }
                        }
                        assert_eq!(found.len(),1);
                        assert!(mnemonics.insert(found[0]));
                    }
                }
                assert_eq!(ids.len(),if allow_exit{7}else{6});
                assert_eq!(ordered.iter().filter(|e|**e==MenuEntry::Separator).count(),2);
                assert!(matches!(ordered[0],MenuEntry::Item(MenuAction::Apps)));
                assert!(ordered.contains(&MenuEntry::Item(MenuAction::Deactivate)));
            }
        }
    }
}
