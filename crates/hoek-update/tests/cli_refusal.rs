//! 0.3.0 source-only updater guard. Never supplies real config or credentials.
//! Runs the exact freshly compiled CLI only with a missing synthetic profile.
//! No networking, GUI, setup invocation or actual installation is requested.
use std::{
    env, fs,
    ffi::OsString,
    path::PathBuf,
    process::{self, Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const BLOCKED: &str = "Hoek update: Maintenance coordinator not integrated; update launch unavailable. Use check for signed release information.";
const MISSING: &str = "Hoek update: No trusted update configuration; updater disabled";

static NEXT_PROFILE: AtomicUsize = AtomicUsize::new(0);

struct MissingProfile(PathBuf);
impl MissingProfile {
    fn new() -> Self {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        Self::with_nonce(nonce)
    }

    fn with_nonce(nonce: u128) -> Self {
        // Windows clock resolution can give parallel tests the same nonce.
        // Reserve each directory atomically; never reuse an existing profile.
        for _ in 0..128 {
            let id = NEXT_PROFILE.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!("hoek-cli-refusal-{}-{nonce}-{id}", process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("create synthetic profile {}: {err}", path.display()),
            }
        }
        panic!("could not reserve a unique synthetic profile directory");
    }

    fn missing_path(&self) -> OsString {
        self.0.join("missing-update.conf").into_os_string()
    }

    fn run(&self, args: &[OsString]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hoek-update"));
        command
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("LOCALAPPDATA", &self.0)
            .env("TEMP", &self.0)
            .env("TMP", &self.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Retain only the Windows loader's system-root setting, never
        // inherited credentials, tokens, proxy or real profile variables.
        #[cfg(windows)]
        if let Some(value) = env::var_os("SystemRoot") {
            command.env("SystemRoot", value);
        }
        let output = command.output().expect("run verified test build of updater");
        assert!(
            fs::read_dir(&self.0).unwrap().next().is_none(),
            "updater refusal unexpectedly created local files"
        );
        output
    }
}
impl Drop for MissingProfile {
    fn drop(&mut self) {
        // Remove only our uniquely created, empty synthetic test directory.
        // Leave unexpected files in place for diagnosis, never purge blindly.
        let _ = fs::remove_dir(&self.0);
    }
}

fn strings(args: &[&str]) -> Vec<OsString> {
    args.iter().map(|arg| OsString::from(*arg)).collect()
}
fn assert_refusal(output: Output, diagnostic: &str) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stderr).trim_end(), diagnostic);
}

#[test]
fn profiles_created_at_the_same_clock_tick_are_isolated() {
    let a = MissingProfile::with_nonce(42);
    let b = MissingProfile::with_nonce(42);
    assert_ne!(a.0, b.0);
    assert!(a.0.is_dir() && b.0.is_dir());
    assert!(!a.0.join("missing-update.conf").exists());
    assert!(!b.0.join("missing-update.conf").exists());
}

#[test]
fn no_args_and_every_install_flag_refuse_before_profile_access() {
    let profile = MissingProfile::new();
    for args in [strings(&[]), strings(&["install"]), strings(&["install", "--yes"])] {
        assert_refusal(profile.run(&args), BLOCKED);
    }
    let missing = profile.missing_path();
    assert_refusal(
        profile.run(&[OsString::from("--config"), missing.clone(), OsString::from("install")]),
        BLOCKED,
    );
    assert_refusal(
        profile.run(&[OsString::from("install"), OsString::from("--yes"), OsString::from("--config"), missing]),
        BLOCKED,
    );
}

#[test]
fn missing_profile_check_and_trust_status_cannot_fetch_or_install() {
    let profile = MissingProfile::new();
    // Config absence makes check return before creating an HTTP client.
    assert_refusal(profile.run(&strings(&["check"])), MISSING);
    let missing = profile.missing_path();
    assert_refusal(
        profile.run(&[OsString::from("check"), OsString::from("--config"), missing.clone()]),
        MISSING,
    );
    for args in [
        strings(&["trust-status"]),
        vec![OsString::from("trust-status"), OsString::from("--config"), missing],
    ] {
        let output = profile.run(&args);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim_end(), "not-configured");
        assert!(output.stderr.is_empty(), "{output:?}");
    }
}
