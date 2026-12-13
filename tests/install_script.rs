//! Runs scripts/install.sh against a local fake release: a `curl` shim serves a
//! stub `hypercoop` whose setup exit code the test controls.
#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn write_exe(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn run_installer(setup_exit: Option<i32>) -> (bool, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let (pkg, shim, stage) = (
        tmp.path().join("pkg"),
        tmp.path().join("shim"),
        tmp.path().join("stage"),
    );
    for dir in [&pkg, &shim, &stage] {
        fs::create_dir_all(dir).unwrap();
    }
    write_exe(
        &stage.join("hypercoop"),
        "#!/bin/sh\nexit \"${STUB_SETUP_EXIT:-0}\"\n",
    );
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    };
    let archive = format!("hypercoop_linux_{arch}.tar.gz");
    let sh = |cmd: &str, dir: &Path| {
        let ok = Command::new("sh")
            .args(["-c", cmd])
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "{cmd}");
    };
    sh(
        &format!("tar -czf '{}' hypercoop", pkg.join(&archive).display()),
        &stage,
    );
    sh(
        &format!("sha256sum {archive} > checksums.txt || shasum -a 256 {archive} > checksums.txt"),
        &pkg,
    );
    write_exe(
        &shim.join("curl"),
        &format!(
            "#!/bin/sh\nfor a; do case $a in https://*) url=$a;; esac; [ \"$prev\" = -o ] && out=$a; prev=$a; done\ncp '{}'/\"$(basename \"$url\")\" \"$out\"\n",
            pkg.display()
        ),
    );

    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/install.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(script)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", shim.display()))
        .env("HOME", tmp.path().join("home"))
        .env("HYPERCOOP_INSTALL_DIR", tmp.path().join("bin"));
    match setup_exit {
        Some(code) => cmd.env("STUB_SETUP_EXIT", code.to_string()),
        None => cmd.env("HYPERCOOP_SKIP_SETUP", "1"),
    };
    let out = cmd.output().unwrap();
    assert!(tmp.path().join("bin/hypercoop").exists());
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn successful_setup_reports_global_setup() {
    let (ok, stdout, stderr) = run_installer(Some(0));
    assert!(ok, "{stderr}");
    assert!(stdout.contains("hypercoop is set up globally"), "{stdout}");
    assert!(!stderr.contains("did not finish"), "{stderr}");
}

#[test]
fn failed_setup_never_claims_success_and_suggests_force() {
    let (ok, stdout, stderr) = run_installer(Some(1));
    assert!(ok, "the binary is installed, so the script still succeeds");
    assert!(!stdout.contains("set up globally"), "{stdout}");
    assert!(stdout.contains("Global setup is incomplete."), "{stdout}");
    assert!(stderr.contains("Global setup did not finish"), "{stderr}");
    assert!(stderr.contains("--force"), "{stderr}");
}

#[test]
fn skipped_setup_says_it_was_skipped() {
    let (ok, stdout, stderr) = run_installer(None);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Agent setup was skipped."), "{stdout}");
    assert!(!stdout.contains("set up globally"), "{stdout}");
}
