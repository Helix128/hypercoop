use std::{
    io::Write,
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

pub fn run(version: Option<&str>) -> Result<(), String> {
    archive_name(std::env::consts::OS, std::env::consts::ARCH)
        .map_err(|e| format!("hypercoop update: {e}"))?;
    let windows = cfg!(windows);
    let mut command = if windows {
        // Absolute path under SystemRoot: a bare name would search the exe's own
        // (user-writable) directory first.
        let root =
            std::env::var_os("SystemRoot").ok_or("hypercoop update: SystemRoot is not set")?;
        let mut c = Command::new(
            std::path::Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        );
        c.args(["-NoProfile", "-NonInteractive", "-Command", "-"]);
        c
    } else {
        let mut c = Command::new("sh");
        c.arg("-s");
        c
    };
    command.stdin(Stdio::piped());
    if let Some(version) = version {
        command.env("HYPERCOOP_VERSION", version);
    }
    // Windows cannot overwrite a running exe but can rename it: move it aside
    // and install into its directory; undo if the install fails.
    let old = if windows {
        let exe = std::env::current_exe().map_err(|e| format!("hypercoop update: {e}"))?;
        let dir = exe
            .parent()
            .ok_or("hypercoop update: no install directory")?;
        command.env("HYPERCOOP_INSTALL_DIR", dir);
        let old = exe.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&exe, &old).map_err(|e| format!("hypercoop update: rename: {e}"))?;
        Some((exe, old))
    } else {
        None
    };
    let result = spawn_script(&mut command, if windows { INSTALL_PS1 } else { INSTALL_SH });
    if let (Err(_), Some((exe, old))) = (&result, &old)
        && !exe.exists()
    {
        let _ = std::fs::rename(old, exe);
    }
    result
}

fn spawn_script(command: &mut Command, script: &str) -> Result<(), String> {
    let mut child = command
        .spawn()
        .map_err(|e| format!("hypercoop update: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("hypercoop update: no stdin")?
        .write_all(script.as_bytes())
        .map_err(|e| format!("hypercoop update: {e}"))?;
    let status = child.wait().map_err(|e| format!("hypercoop update: {e}"))?;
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
}
