use std::{
    io::Write,
    process::{Command, Stdio},
};

// The embedded installer downloads the release and verifies its checksum.
const INSTALL_SH: &str = include_str!("../scripts/install.sh");

pub fn run(version: Option<&str>) -> Result<(), String> {
    let mut command = Command::new("sh");
    command.arg("-s").stdin(Stdio::piped());
    if let Some(version) = version {
        command.env("HYPERCOOP_VERSION", version);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("hypercoop update: sh: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("hypercoop update: no stdin")?
        .write_all(INSTALL_SH.as_bytes())
        .map_err(|e| format!("hypercoop update: {e}"))?;
    let status = child.wait().map_err(|e| format!("hypercoop update: {e}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "hypercoop update failed".into())
}
