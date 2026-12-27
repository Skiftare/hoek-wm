//! Terminal fallback order and the native launch boundary. No PATH resolution,
//! shell interpolation, or silent installation; failed mechanisms are observable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Candidate {
    Custom,
    WindowsTerminal,
    PowerShell,
    Cmd,
}
struct Selection {
    chosen: Option<Candidate>,
    failures: Vec<(Candidate, String)>,
}
fn select(custom: bool, mut try_launch: impl FnMut(Candidate) -> Result<(), String>) -> Selection {
    let order = [
        Candidate::Custom,
        Candidate::WindowsTerminal,
        Candidate::PowerShell,
        Candidate::Cmd,
    ];
    let mut failures = Vec::new();
    for item in order.into_iter().skip(usize::from(!custom)) {
        match try_launch(item) {
            Ok(()) => {
                return Selection {
                    chosen: Some(item),
                    failures,
                }
            }
            Err(message) => failures.push((item, message)),
        }
    }
    Selection {
        chosen: None,
        failures,
    }
}
#[cfg(windows)]
mod native {
    use super::*;
    use crate::platform;
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, process::CommandExt},
        path::{Path, PathBuf},
        process::Command,
        ptr::{null, null_mut},
        sync::atomic::{AtomicBool, Ordering},
    };
    use windows_sys::Win32::{
        Foundation::{HINSTANCE, HWND},
        System::Threading::CREATE_NEW_CONSOLE,
        UI::WindowsAndMessaging::{
            MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_YESNO, SW_SHOWNORMAL,
        },
    };
    // Small documented ABI declarations keep feature changes out of the Cargo
    // manifest shared with the release builder.
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHGetFolderPathW(
            hwnd: HWND,
            csidl: i32,
            token: *mut std::ffi::c_void,
            flags: u32,
            path: *mut u16,
        ) -> i32;
        fn ShellExecuteW(
            hwnd: HWND,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> HINSTANCE;
    }
    fn system_dir() -> Result<PathBuf, String> {
        let mut buf = vec![0u16; 32768];
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return Err("GetSystemDirectoryW failed".into());
        }
        Ok(PathBuf::from(OsString::from_wide(&buf[..n])))
    }
    fn local_app_data() -> Result<PathBuf, String> {
        // CSIDL_LOCAL_APPDATA, SHGFP_TYPE_CURRENT. This asks Windows for the
        // actual known directory instead of trusting PATH or current directory.
        let mut buf = [0u16; 260];
        let hr = unsafe { SHGetFolderPathW(null_mut(), 0x001c, null_mut(), 0, buf.as_mut_ptr()) };
        let n = buf.iter().position(|&n| n == 0).unwrap_or(buf.len());
        if hr < 0 || n == 0 || n == buf.len() {
            return Err("LocalAppData location unavailable".into());
        }
        Ok(PathBuf::from(OsString::from_wide(&buf[..n])))
    }
    // Same local-drive-only constraint as the config parser, checked again at
    // the process boundary in case an in-memory config bypassed the loader.
    fn local_executable(value: &str) -> bool {
        let b = value.as_bytes();
        b.len() > 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && [b'\\', b'/'].contains(&b[2])
            && !value.contains('\0')
            && Path::new(value).is_absolute()
            && Path::new(value)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    }
    fn launch(item: Candidate, p: &Option<String>, args: &[String]) -> Result<(), String> {
        let (path, argv) = match item {
            Candidate::Custom => {
                let path = p
                    .as_deref()
                    .filter(|s| local_executable(s))
                    .ok_or_else(|| "custom terminal executable has an invalid path".to_owned())?;
                (PathBuf::from(path), args)
            }
            Candidate::WindowsTerminal => (
                local_app_data()?.join(r"Microsoft\WindowsApps\wt.exe"),
                &[][..],
            ),
            Candidate::PowerShell => (
                system_dir()?.join(r"WindowsPowerShell\v1.0\powershell.exe"),
                &[][..],
            ),
            Candidate::Cmd => (system_dir()?.join("cmd.exe"), &[][..]),
        };
        // Full path; Command passes literal arguments using Windows quoting.
        // Powershell/cmd receive no user-provided arguments unless explicitly
        // chosen as the custom executable. A new console preserves the shell
        // window even when Hoek itself was started from a console.
        if !path.is_absolute() {
            return Err("resolved terminal path was not absolute".into());
        }
        Command::new(&path)
            .args(argv)
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", path.display()))
    }
    static NOTICE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
    fn notify(message: String, offer: bool) -> bool {
        if NOTICE_IN_FLIGHT.swap(true, Ordering::AcqRel) {
            return false;
        }
        let result=std::thread::Builder::new().name("hoek-terminal-notice".into()).spawn(move||{
            unsafe{
                let label=platform::wide("Hoek — terminal");
                let choice=MessageBoxW(null_mut(),platform::wide(&message).as_ptr(),label.as_ptr(),
                    if offer{MB_YESNO|MB_ICONINFORMATION}else{MB_OK|MB_ICONERROR});
                if offer && choice==IDYES{
                    let open=platform::wide("open");
                    let url=platform::wide("https://learn.microsoft.com/windows/terminal/install");
                    if ShellExecuteW(null_mut(),open.as_ptr(),url.as_ptr(),null(),null(),SW_SHOWNORMAL) as isize<=32{
                        MessageBoxW(null_mut(),platform::wide("Couldn't open the help page. Open https://learn.microsoft.com/windows/terminal/install yourself.").as_ptr(),label.as_ptr(),MB_OK|MB_ICONERROR);
                    }
                }
            }
            NOTICE_IN_FLIGHT.store(false,Ordering::Release);
        });
        if result.is_err() {
            NOTICE_IN_FLIGHT.store(false, Ordering::Release);
            return false;
        }
        true
    }
    pub fn registration_failed(message: &str) {
        notify(format!("Could not register the terminal shortcut: {message}. Choose another terminal binding in Hoek config and restart. You can run hoek-wm.exe --check-hotkeys to test global registrations."),false);
    }
    #[derive(Default)]
    pub struct TerminalLauncher {
        offered: bool,
        warned_custom: bool,
    }
    impl TerminalLauncher {
        pub fn open(&mut self, cfg: &hoek_config::Config) {
            let config = &cfg.terminal;
            let result = select(config.program.is_some(), |candidate| {
                launch(candidate, &config.program, &config.args)
            });
            let custom_error = result
                .failures
                .iter()
                .find(|(kind, _)| *kind == Candidate::Custom)
                .map(|(_, e)| e.as_str());
            let mut custom_notice = String::new();
            if let Some(error) = custom_error {
                eprintln!("hoek-wm: custom terminal failed: {error}");
                if !self.warned_custom {
                    custom_notice =
                        format!("The configured terminal could not be opened ({error}). ");
                }
            }
            match result.chosen {
                Some(Candidate::PowerShell | Candidate::Cmd)
                    if cfg.terminal.suggest_install && !self.offered =>
                {
                    let fallback = if result.chosen == Some(Candidate::PowerShell) {
                        "Windows PowerShell"
                    } else {
                        "Command Prompt"
                    };
                    let msg=format!("{custom_notice}Windows Terminal could not be opened. Opened {fallback} instead. Open Microsoft's official Windows Terminal installation guide? Nothing will be installed automatically.");
                    if notify(msg, true) {
                        self.offered = true;
                        if custom_error.is_some() {
                            self.warned_custom = true;
                        }
                    }
                }
                Some(_) if !custom_notice.is_empty() => {
                    if notify(
                        format!("{custom_notice}Opened an available fallback terminal instead."),
                        false,
                    ) {
                        self.warned_custom = true;
                    }
                }
                Some(_) => {}
                None => {
                    let details = result
                        .failures
                        .iter()
                        .map(|(item, why)| format!("{item:?}: {why}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    eprintln!("hoek-wm: no terminal could be opened: {details}");
                    notify(format!("No terminal could be opened.\n{details}"), false);
                }
            }
        }
    }
}
#[cfg(windows)]
pub use native::{registration_failed, TerminalLauncher};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_wins_without_fallback() {
        let mut tried = Vec::new();
        let r = select(true, |c| {
            tried.push(c);
            Ok(())
        });
        assert_eq!(r.chosen, Some(Candidate::Custom));
        assert_eq!(tried, [Candidate::Custom]);
        assert!(r.failures.is_empty());
    }
    #[test]
    fn unavailable_wt_then_powershell() {
        let mut tried = Vec::new();
        let r = select(false, |c| {
            tried.push(c);
            if c == Candidate::PowerShell {
                Ok(())
            } else {
                Err("not found".into())
            }
        });
        assert_eq!(tried, [Candidate::WindowsTerminal, Candidate::PowerShell]);
        assert_eq!(r.chosen, Some(Candidate::PowerShell));
        assert_eq!(r.failures.len(), 1);
    }
    #[test]
    fn custom_failure_and_missing_wt_and_ps_then_cmd() {
        let r = select(true, |c| {
            if c == Candidate::Cmd {
                Ok(())
            } else {
                Err("failed".into())
            }
        });
        assert_eq!(r.chosen, Some(Candidate::Cmd));
        assert_eq!(
            r.failures.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
            [
                Candidate::Custom,
                Candidate::WindowsTerminal,
                Candidate::PowerShell
            ]
        );
    }
    #[test]
    fn no_terminal_available_is_failure() {
        let r = select(false, |_| Err("no".into()));
        assert_eq!(r.chosen, None);
        assert_eq!(r.failures.len(), 3);
    }
}
