use std::{
    ffi::OsString,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

// The embedded installers download the release and verify its checksum.
const INSTALL_SH: &str = include_str!("../scripts/install.sh");
const INSTALL_PS1: &str = include_str!("../scripts/install.ps1");

/// Release archive name for an OS and architecture (`std::env::consts` values).
/// Linux ships amd64 and arm64, Windows ships amd64 only.
fn archive_name(os: &str, arch: &str) -> Result<String, String> {
    match (os, arch) {
        ("linux", "x86_64") => Ok("hypercoop_linux_amd64.tar.gz".into()),
        ("linux", "aarch64") => Ok("hypercoop_linux_arm64.tar.gz".into()),
        ("windows", "x86_64") => Ok("hypercoop_windows_amd64.zip".into()),
        _ => Err(format!("unsupported platform: {os}/{arch}")),
    }
}

/// Compare an archive's SHA-256 (hex) with its line in a `checksums.txt` file.
/// Mirrors the check done by `install.sh` and `install.ps1`; a missing entry
/// or a mismatch is an error.
#[allow(dead_code)] // the installer scripts do the real check; this pins the rule in tests
fn checksum_matches(checksums: &str, archive: &str, actual: &str) -> Result<(), String> {
    let expected = checksums
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let hash = parts.next()?;
            let name = parts.next()?.trim_start_matches('*');
            let name = name.strip_prefix("./").unwrap_or(name);
            (name == archive).then(|| hash.to_ascii_lowercase())
        })
        .next()
        .ok_or_else(|| format!("{archive} not found in checksums.txt"))?;
    if expected == actual.to_ascii_lowercase() {
        Ok(())
    } else {
        Err(format!(
            "Checksum mismatch for {archive} (expected {expected}, got {actual})"
        ))
    }
}

// `-Command -` runs stdin line by line and keeps going after a `throw`, exiting 0.
// Run the whole script as one block so a terminating error exits 1.
const PS_RUNNER: &str = "try { & ([ScriptBlock]::Create([Console]::In.ReadToEnd())); exit 0 } \
catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }";

/// Installer process for this platform. `exe_dir` is the directory of the
/// running executable. On Linux an explicit `HYPERCOOP_INSTALL_DIR` wins; on
/// Windows the exe directory is forced because the running exe is moved aside.
/// Agent setup is left to `hypercoop setup` / `hypercoop init`.
fn installer_command(
    windows: bool,
    version: Option<&str>,
    exe_dir: &Path,
    install_dir_override: Option<OsString>,
    system_root: Option<OsString>,
) -> Result<Command, String> {
    let mut command = if windows {
        // Absolute path under SystemRoot: a bare name would search the exe's own
        // (user-writable) directory first.
        let root = system_root.ok_or("hypercoop update: SystemRoot is not set")?;
        let mut c =
            Command::new(Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
        c.args(["-NoProfile", "-NonInteractive", "-Command", PS_RUNNER]);
        c.env("HYPERCOOP_INSTALL_DIR", exe_dir);
        // Started from PowerShell 7, 5.1 inherits a module path that hides Get-FileHash.
        c.env_remove("PSModulePath");
        c
    } else {
        let mut c = Command::new("sh");
        c.arg("-s");
        match install_dir_override.filter(|d| !d.is_empty()) {
            Some(dir) => c.env("HYPERCOOP_INSTALL_DIR", dir),
            None => c.env("HYPERCOOP_INSTALL_DIR", exe_dir),
        };
        c
    };
    command.stdin(Stdio::piped());
    command.env("HYPERCOOP_SKIP_SETUP", "1");
    if let Some(version) = version {
        command.env("HYPERCOOP_VERSION", version);
    }
    Ok(command)
}

pub fn run(version: Option<&str>) -> Result<(), String> {
    archive_name(std::env::consts::OS, std::env::consts::ARCH)
        .map_err(|e| format!("hypercoop update: {e}"))?;
    let windows = cfg!(windows);
    let exe = std::env::current_exe().map_err(|e| format!("hypercoop update: {e}"))?;
    let dir = exe
        .parent()
        .ok_or("hypercoop update: no install directory")?;
    let mut command = installer_command(
        windows,
        version,
        dir,
        std::env::var_os("HYPERCOOP_INSTALL_DIR"),
        std::env::var_os("SystemRoot"),
    )?;
    // Windows cannot overwrite a running exe but can rename it: move it aside
    // and install into its directory; undo if the install fails.
    let old = if windows {
        let old = exe.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        rename_program(&exe, &old).map_err(|e| format!("hypercoop update: rename: {e}"))?;
        Some(old)
    } else {
        None
    };
    let result = spawn_script(&mut command, if windows { INSTALL_PS1 } else { INSTALL_SH });
    if let Some(old) = &old {
        restore_on_failure(&result, &exe, old);
    }
    result
}

/// After a failed install, move the original executable back if nothing
/// replaced it. Runs only after the installer has exited.
/// Renames a program. On Windows an antivirus often has a new program open for a moment, so a
/// file in use is tried again for up to three seconds.
pub(crate) fn rename_program(from: &Path, to: &Path) -> std::io::Result<()> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let start = std::time::Instant::now();
    loop {
        match std::fs::rename(from, to) {
            Err(error)
                if cfg!(windows)
                    && error.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
                    && start.elapsed().as_secs() < 3 =>
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

fn restore_on_failure(result: &Result<(), String>, exe: &Path, old: &Path) {
    if result.is_err() && !exe.exists() {
        let _ = std::fs::rename(old, exe);
    }
}

fn spawn_script(command: &mut Command, script: &str) -> Result<(), String> {
    let mut child = command
        .spawn()
        .map_err(|e| format!("hypercoop update: {e}"))?;
    // Always wait for the child, even if writing the script failed, so callers
    // never touch the executable while the installer may still be running.
    let written = match child.stdin.take() {
        Some(mut stdin) => stdin
            .write_all(script.as_bytes())
            .map_err(|e| format!("hypercoop update: {e}")),
        None => Err("hypercoop update: no stdin".into()),
    };
    let status = child.wait().map_err(|e| format!("hypercoop update: {e}"))?;
    written?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "hypercoop update failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_archive_by_platform() {
        assert_eq!(
            archive_name("linux", "x86_64").unwrap(),
            "hypercoop_linux_amd64.tar.gz"
        );
        assert_eq!(
            archive_name("linux", "aarch64").unwrap(),
            "hypercoop_linux_arm64.tar.gz"
        );
        assert_eq!(
            archive_name("windows", "x86_64").unwrap(),
            "hypercoop_windows_amd64.zip"
        );
        assert!(archive_name("windows", "aarch64").is_err());
        assert!(archive_name("macos", "aarch64").is_err());
    }

    #[test]
    fn compares_checksums() {
        let sums = "AB12  hypercoop_linux_amd64.tar.gz\ncd34 *hypercoop_windows_amd64.zip\n";
        assert!(checksum_matches(sums, "hypercoop_linux_amd64.tar.gz", "ab12").is_ok());
        assert!(checksum_matches(sums, "hypercoop_windows_amd64.zip", "CD34").is_ok());
        assert!(checksum_matches(sums, "hypercoop_windows_amd64.zip", "ab12").is_err());
        assert!(checksum_matches(sums, "hypercoop_linux_arm64.tar.gz", "ab12").is_err());
    }
    fn env_of(c: &Command, key: &str) -> Option<OsString> {
        c.get_envs()
            .find(|(k, _)| *k == key)
            .and_then(|(_, v)| v.map(OsString::from))
    }

    #[test]
    fn linux_installs_next_to_exe_unless_overridden() {
        let dir = Path::new("/opt/hc/bin");
        let c = installer_command(false, Some("v1.2.3"), dir, None, None).unwrap();
        assert_eq!(c.get_program(), "sh");
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["-s"]);
        assert_eq!(env_of(&c, "HYPERCOOP_INSTALL_DIR").unwrap(), "/opt/hc/bin");
        assert_eq!(env_of(&c, "HYPERCOOP_SKIP_SETUP").unwrap(), "1");
        assert_eq!(env_of(&c, "HYPERCOOP_VERSION").unwrap(), "v1.2.3");

        let c = installer_command(false, None, dir, Some("/custom".into()), None).unwrap();
        assert_eq!(env_of(&c, "HYPERCOOP_INSTALL_DIR").unwrap(), "/custom");
        assert!(env_of(&c, "HYPERCOOP_VERSION").is_none());

        let c = installer_command(false, None, dir, Some("".into()), None).unwrap();
        assert_eq!(env_of(&c, "HYPERCOOP_INSTALL_DIR").unwrap(), "/opt/hc/bin");
    }

    #[test]
    fn windows_runs_script_as_one_block_in_exe_dir() {
        let dir = Path::new(r"C:\hc");
        let c = installer_command(
            true,
            None,
            dir,
            Some("D:\\x".into()),
            Some("C:\\Windows".into()),
        )
        .unwrap();
        assert!(
            c.get_program()
                .to_string_lossy()
                .ends_with("powershell.exe")
        );
        let args: Vec<_> = c.get_args().collect();
        assert_eq!(args[..3], ["-NoProfile", "-NonInteractive", "-Command"]);
        assert!(!args.contains(&"-".as_ref()));
        let runner = args[3].to_string_lossy();
        assert!(runner.contains("[ScriptBlock]::Create([Console]::In.ReadToEnd())"));
        assert!(runner.contains("catch") && runner.contains("exit 1"));
        assert_eq!(env_of(&c, "HYPERCOOP_INSTALL_DIR").unwrap(), r"C:\hc");
        assert_eq!(env_of(&c, "HYPERCOOP_SKIP_SETUP").unwrap(), "1");
        assert!(installer_command(true, None, dir, None, None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn failing_script_is_an_error() {
        let mut ok = Command::new("sh");
        ok.arg("-s").stdin(Stdio::piped());
        assert!(spawn_script(&mut ok, "true\n").is_ok());
        let mut bad = Command::new("sh");
        bad.arg("-s").stdin(Stdio::piped());
        assert!(spawn_script(&mut bad, "exit 3\n").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn waits_for_a_program_that_is_open_elsewhere() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let (exe, old) = (tmp.path().join("a.exe"), tmp.path().join("a.exe.old"));
        std::fs::write(&exe, "program").unwrap();
        let open = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&exe)
            .unwrap();
        assert_eq!(
            std::fs::rename(&exe, &old).unwrap_err().raw_os_error(),
            Some(32)
        );
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(open);
        });
        rename_program(&exe, &old).unwrap();
        release.join().unwrap();
        assert!(old.exists() && !exe.exists());
    }

    #[test]
    fn restores_original_exe_only_after_failure() {
        let tmp = std::env::temp_dir().join(format!("hc-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let (exe, old) = (tmp.join("hypercoop.exe"), tmp.join("hypercoop.exe.old"));

        std::fs::write(&old, "original").unwrap();
        restore_on_failure(&Ok(()), &exe, &old);
        assert!(!exe.exists() && old.exists());

        restore_on_failure(&Err("failed".into()), &exe, &old);
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "original");
        assert!(!old.exists());

        // A replacement that is already in place is kept.
        std::fs::write(&old, "original").unwrap();
        std::fs::write(&exe, "new").unwrap();
        restore_on_failure(&Err("failed".into()), &exe, &old);
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");

        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
