//! Programs that a test can run at once. Another process writes them, so that no test thread
//! starts a program while this one has the file open: running it would then fail with
//! "Text file busy".
#![allow(dead_code)] // each test program uses its own part

use std::{path::Path, process::Command};

/// Writes a script and makes it executable.
#[cfg(unix)]
pub fn write_script(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 700 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = writer.stdin.take().unwrap();
    std::io::Write::write_all(&mut input, text.as_bytes()).unwrap();
    drop(input);
    assert!(writer.wait().unwrap().success(), "{}", path.display());
}

/// Copies `program` into `dir` as `name`.
pub fn copy_program(program: &str, dir: &Path, name: &str) {
    let copy = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if cfg!(windows) {
        std::fs::copy(program, copy).unwrap();
    } else {
        let status = Command::new("cp").arg(program).arg(&copy).status().unwrap();
        assert!(status.success(), "{}", copy.display());
    }
}
