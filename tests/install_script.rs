//! Runs scripts/install.sh against a local fake release: a `curl` shim serves a
//! stub `hypercoop` whose setup exit code the test controls.
#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn write_exe(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[derive(Clone, Copy)]
enum Opencode {
    Absent,
    OnPath,
    ConfigDir,
}

fn run_installer(setup_exit: Option<i32>) -> (bool, String, String) {
    run_installer_with(setup_exit, Opencode::Absent, 0).0
}

fn run_installer_with(
    setup_exit: Option<i32>,
    opencode: Opencode,
    opencode_exit: i32,
) -> ((bool, String, String), String) {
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
        "#!/bin/sh\necho \"$*\" >> \"$STUB_LOG\"\ncase \"$*\" in *opencode*) exit \"${STUB_OPENCODE_EXIT:-0}\";; esac\nexit \"${STUB_SETUP_EXIT:-0}\"\n",
    );
    // A private tool directory keeps a real `opencode` in /usr/bin out of PATH.
    let tools = tmp.path().join("tools");
    fs::create_dir_all(&tools).unwrap();
    for name in [
        "awk",
        "basename",
        "cp",
        "gzip",
        "install",
        "mkdir",
        "mktemp",
        "mv",
        "rm",
        "sha256sum",
        "shasum",
        "tar",
        "uname",
    ] {
        if let Some(src) = ["/usr/bin", "/bin"]
            .iter()
            .map(|dir| Path::new(dir).join(name))
            .find(|path| path.exists())
        {
            std::os::unix::fs::symlink(src, tools.join(name)).unwrap();
        }
    }
    let log = tmp.path().join("calls.log");
    match opencode {
        Opencode::Absent => {}
        Opencode::OnPath => write_exe(&shim.join("opencode"), "#!/bin/sh\nexit 0\n"),
        Opencode::ConfigDir => {
            fs::create_dir_all(tmp.path().join("home/.config/opencode")).unwrap()
        }
    }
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
    let mut cmd = Command::new("/bin/sh");
    cmd.arg(script)
        .env_clear()
        .env("PATH", format!("{}:{}", shim.display(), tools.display()))
        .env("HOME", tmp.path().join("home"))
        .env("HYPERCOOP_INSTALL_DIR", tmp.path().join("bin"))
        .env("STUB_LOG", &log)
        .env("STUB_OPENCODE_EXIT", opencode_exit.to_string());
    match setup_exit {
        Some(code) => cmd.env("STUB_SETUP_EXIT", code.to_string()),
        None => cmd.env("HYPERCOOP_SKIP_SETUP", "1"),
    };
    let out = cmd.output().unwrap();
    assert!(tmp.path().join("bin/hypercoop").exists());
    let calls = fs::read_to_string(&log).unwrap_or_default();
    (
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ),
        calls,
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

#[test]
fn opencode_on_path_is_set_up_after_all() {
    let ((ok, stdout, stderr), calls) = run_installer_with(Some(0), Opencode::OnPath, 0);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("hypercoop is set up globally"), "{stdout}");
    assert!(stdout.contains("OpenCode is set up globally."), "{stdout}");
    assert!(
        calls.contains("setup --global --target opencode"),
        "{calls}"
    );
    assert!(calls.contains("init --global --target opencode"), "{calls}");
    assert!(
        !stderr.contains("OpenCode setup did not finish"),
        "{stderr}"
    );
}

#[test]
fn opencode_failure_is_reported_with_recovery_command() {
    let ((ok, stdout, stderr), _) = run_installer_with(Some(0), Opencode::ConfigDir, 1);
    assert!(ok, "the binary is installed, so the script still succeeds");
    assert!(stdout.contains("hypercoop is set up globally"), "{stdout}");
    assert!(!stdout.contains("OpenCode is set up globally."), "{stdout}");
    assert!(stdout.contains("OpenCode setup is incomplete."), "{stdout}");
    assert!(stderr.contains("OpenCode setup did not finish"), "{stderr}");
    assert!(stderr.contains("--target opencode"), "{stderr}");
    assert!(stderr.contains("--force"), "{stderr}");
}

#[test]
fn opencode_not_detected_is_skipped() {
    let ((ok, stdout, stderr), calls) = run_installer_with(Some(0), Opencode::Absent, 0);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("OpenCode not detected"), "{stdout}");
    assert!(!calls.contains("opencode"), "{calls}");
}

#[test]
fn skipped_setup_does_not_touch_opencode() {
    let ((ok, stdout, stderr), calls) = run_installer_with(None, Opencode::OnPath, 0);
    assert!(ok, "{stderr}");
    assert!(!stdout.contains("OpenCode"), "{stdout}");
    assert!(calls.is_empty(), "{calls}");
}

#[test]
fn failed_all_setup_does_not_attempt_opencode() {
    let ((_, stdout, _), calls) = run_installer_with(Some(1), Opencode::OnPath, 0);
    assert!(!stdout.contains("OpenCode"), "{stdout}");
    assert!(!calls.contains("opencode"), "{calls}");
}
