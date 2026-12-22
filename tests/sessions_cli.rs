use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::thread;

use hypercoop::session_client::SharedSession;
use hypercoop::session_server;
use hypercoop::session_store::SessionStore;

const PROJECT: &str = "demo-team";
const PRD: &str = "## Objective\nDeliver.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nFixed.\n## Acceptance Criteria\n- AC-001: Works.\n";
const ARCH: &str = "## Stack\nShell.\n## Directory Structure\nsrc/\n## Data Model\nStateless.\n## API/CLI Contracts\nCLI.\n";
const TASKS: &str =
    "## Tasks\n- [ ] T001: Implement | depends: - | accepts: AC-001 | files: feature.txt\n";

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

fn repo(path: &Path, origin: &str) {
    let docs = path.join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("PRD.md"), PRD).unwrap();
    fs::write(docs.join("ARCHITECTURE.md"), ARCH).unwrap();
    fs::write(docs.join("TASKS.md"), TASKS).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["remote", "add", "origin", origin]);
    git(path, &["add", "."]);
    git(
        path,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            "baseline",
        ],
    );
}

#[test]
fn shared_cli_routes_operations_and_fails_closed() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .env("XDG_CONFIG_HOME", directory.path().join("config"))
        .args(["--exact", "shared_cli_child", "--ignored", "--nocapture"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore]
fn shared_cli_child() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("repo");
    repo(&root, "git@github.com:team/project.git");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let store = SessionStore::open(&directory.path().join("db.sqlite")).unwrap();
    let admin = "d".repeat(64);
    let admin_server = admin.clone();
    thread::spawn(move || session_server::serve(listener, store, &admin_server).unwrap());
    SharedSession::create(&root, &origin, PROJECT, "Host", &admin).unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap()
    };
    let ready = cli(&["ready", "--json"]);
    assert!(ready.status.success());
    assert!(String::from_utf8_lossy(&ready.stdout).contains("\"backend\":\"shared\""));
    let claimed = cli(&["claim", "T001", "--json"]);
    assert!(claimed.status.success());
    assert!(String::from_utf8_lossy(&claimed.stdout).contains("\"owner\":\"Host\""));
    assert!(cli(&["release", "T001"]).status.success());
    let storage = std::path::PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap())
        .join("hypercoop/sessions");
    let binding = fs::read_dir(storage)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let saved = fs::read_to_string(&binding).unwrap();
    let offline = TcpListener::bind("127.0.0.1:0").unwrap();
    let offline_origin = format!("http://{}", offline.local_addr().unwrap());
    drop(offline);
    fs::write(&binding, saved.replace(&origin, &offline_origin)).unwrap();
    let failed = cli(&["claim", "T001"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("no local operation was performed"));
    fs::write(&binding, saved).unwrap();
    assert!(
        SharedSession::load(&root)
            .unwrap()
            .unwrap()
            .view()
            .unwrap()
            .reservations
            .is_empty()
    );
    assert!(!cli(&["complete", "T001", "--skip-qa"]).status.success());
    git(&root, &["checkout", "-b", "task"]);
    fs::write(root.join("feature.txt"), "task work").unwrap();
    git(&root, &["add", "feature.txt"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            "implement task",
        ],
    );
    let commit = git(&root, &["rev-parse", "HEAD"]);
    git(&root, &["checkout", "main"]);
    let completion = [
        "session",
        "complete",
        "T001",
        "--commit",
        &commit,
        "--integration-ref",
        "refs/heads/main",
    ];
    assert!(!cli(&completion).status.success());
    let mut attested = completion.to_vec();
    attested.push("--qa-passed");
    assert!(!cli(&attested).status.success());
    assert!(
        SharedSession::load(&root)
            .unwrap()
            .unwrap()
            .view()
            .unwrap()
            .completed
            .is_empty()
    );
    git(&root, &["merge", "--ff-only", "task"]);
    assert!(!cli(&completion).status.success());
    assert!(
        SharedSession::load(&root)
            .unwrap()
            .unwrap()
            .view()
            .unwrap()
            .completed
            .is_empty()
    );
    assert!(cli(&attested).status.success());
    assert_eq!(
        SharedSession::load(&root)
            .unwrap()
            .unwrap()
            .view()
            .unwrap()
            .completed["T001"],
        Some(commit)
    );
    assert!(cli(&["session", "leave"]).status.success());
}

#[test]
fn secret_commands_reject_arguments_and_require_terminal() {
    let output = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .args([
            "session",
            "join",
            "--server",
            "http://127.0.0.1:8787",
            "--name",
            "test",
            "--owner",
            "me",
            "--key",
            "s3cretvalue",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("s3cretvalue"));
    #[cfg(unix)]
    {
        let output = Command::new("setsid")
            .arg(env!("CARGO_BIN_EXE_hypercoop"))
            .args([
                "session",
                "join",
                "--server",
                "http://127.0.0.1:8787",
                "--name",
                "test",
                "--owner",
                "me",
            ])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(!output.status.success());
    }
}

#[cfg(windows)]
#[test]
fn windows_join_without_secret_file_fails_before_any_request() {
    let output = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .args([
            "session",
            "join",
            "--server",
            "http://127.0.0.1:9",
            "--name",
            "test",
            "--owner",
            "me",
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--secret-file") && stderr.contains("Windows"),
        "{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn terminal_prompt_hides_immediately_pasted_key() {
    let script = r#"
import errno, os, pty, select, sys, termios
key = b'a' * 64
for _ in range(10):
    pid, fd = pty.fork()
    if pid == 0:
        os.execv(sys.argv[1], [sys.argv[1], 'session', 'join', '--server', 'http://127.0.0.1:8787', '--name', 'test', '--owner', 'me'])
    output = b''
    while b'Invitation key: ' not in output:
        if not select.select([fd], [], [], 5)[0]:
            os.kill(pid, 9)
            raise AssertionError('prompt timed out')
        output += os.read(fd, 4096)
    os.write(fd, key + b'\n')
    while True:
        if not select.select([fd], [], [], 5)[0]:
            os.kill(pid, 9)
            raise AssertionError('command timed out')
        try:
            chunk = os.read(fd, 4096)
        except OSError as e:
            if e.errno == errno.EIO:
                break
            raise
        if not chunk:
            break
        output += chunk
    _, status = os.waitpid(pid, 0)
    assert os.waitstatus_to_exitcode(status) != 0
    assert key not in output, 'key was echoed'
    assert termios.tcgetattr(fd)[3] & termios.ECHO, 'terminal echo not restored'
    os.close(fd)
"#;
    let output = Command::new("python3")
        .args(["-c", script, env!("CARGO_BIN_EXE_hypercoop")])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
mod secret_files {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;

    const ORIGIN: &str = "git@github.com:team/project.git";

    struct World {
        _dir: tempfile::TempDir,
        root: PathBuf,
        config: PathBuf,
        server: String,
        admin: String,
    }

    fn private_file(path: &Path, content: &str) {
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(path, content).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn world() -> World {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        repo(&root, ORIGIN);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let store = SessionStore::open(&dir.path().join("db.sqlite")).unwrap();
        let admin = "d".repeat(64);
        let admin_server = admin.clone();
        thread::spawn(move || session_server::serve(listener, store, &admin_server).unwrap());
        World {
            config: dir.path().join("config"),
            root,
            server,
            admin,
            _dir: dir,
        }
    }

    impl World {
        fn hypercoop(&self, root: &Path, args: &[&str]) -> std::process::Output {
            // setsid drops the controlling terminal so the no-terminal paths are exercised.
            Command::new("setsid")
                .arg(env!("CARGO_BIN_EXE_hypercoop"))
                .current_dir(root)
                .env("XDG_CONFIG_HOME", &self.config)
                .env("HYPERCOOP_BROWSER", "/bin/false")
                .args(args)
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap()
        }

        fn join_with(&self, server: &str, file: &Path) -> std::process::Output {
            self.hypercoop(
                &self.root,
                &[
                    "session",
                    "join",
                    "--server",
                    server,
                    "--name",
                    "demo-team",
                    "--owner",
                    "Peer",
                    "--secret-file",
                    file.to_str().unwrap(),
                ],
            )
        }
    }

    fn refused(output: &std::process::Output, secret: &str) -> String {
        assert!(!output.status.success());
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!text.contains(secret), "secret echoed: {text}");
        text
    }

    #[test]
    fn secret_file_checks_refuse_unsafe_files_without_echoing_content() {
        let w = world();
        let key = "a".repeat(64);
        let file = w.config.join("secret");
        let bad = |content: &str| {
            private_file(&file, content);
            w.join_with(&w.server, &file)
        };
        // Wrong mode.
        private_file(&file, &key);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        refused(&w.join_with(&w.server, &file), &key);
        // Oversize, even if it starts with a valid key.
        refused(&bad(&format!("{key}{}", " ".repeat(5000))), &key);
        // Bad format: wrong length, uppercase, extra line.
        refused(&bad("not-a-key-but-secretish"), "secretish");
        refused(&bad(&key.to_uppercase()), &key.to_uppercase());
        refused(&bad(&format!("{key}\nsecond")), "second");
        // Symlink to a perfectly valid file.
        let target = w.config.join("target");
        private_file(&target, &key);
        let link = w.config.join("link");
        symlink(&target, &link).unwrap();
        refused(&w.join_with(&w.server, &link), &key);
        // Directory and missing file.
        refused(&w.join_with(&w.server, &w.config), &key);
        let missing = refused(&w.join_with(&w.server, &w.config.join("absent")), &key);
        assert!(missing.contains("does not exist"));
        // Nothing was linked by any refusal.
        assert!(!w.config.join("hypercoop/sessions").exists());
    }

    #[test]
    fn secret_file_is_never_sent_to_untrusted_or_insecure_origins() {
        let w = world();
        let key = "b".repeat(64);
        let file = w.config.join("secret");
        private_file(&file, &key);
        let untrusted = refused(&w.join_with("https://sessions.example", &file), &key);
        assert!(untrusted.contains("hypercoop session trust https://sessions.example"));
        refused(&w.join_with("http://sessions.example", &file), &key);
        refused(&w.join_with("http://127.0.0.2:1", &file), &key);
        // A trusted file with a bad line rejects the whole file; so does a loose mode.
        let trusted = w.config.join("hypercoop/trusted-servers");
        private_file(
            &trusted,
            "# note\n\nhttps://sessions.example\nhttp://nope.example\n",
        );
        let text = refused(&w.join_with("https://sessions.example", &file), &key);
        assert!(text.contains("malformed"));
        private_file(&trusted, "https://sessions.example\n");
        fs::set_permissions(&trusted, fs::Permissions::from_mode(0o644)).unwrap();
        refused(&w.join_with("https://sessions.example", &file), &key);
        // Trusting is normalized and idempotent; the origin then passes the allowlist and
        // fails only on the network.
        fs::remove_file(&trusted).unwrap();
        for _ in 0..2 {
            let out = w.hypercoop(
                &w.root,
                &["session", "trust", "HTTPS://Sessions.Example:443/"],
            );
            assert!(out.status.success());
        }
        assert_eq!(
            fs::read_to_string(&trusted).unwrap(),
            "https://sessions.example\n"
        );
        assert_eq!(
            fs::metadata(&trusted).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let reach = refused(&w.join_with("https://sessions.example", &file), &key);
        assert!(!reach.contains("not a trusted server"), "{reach}");
        // Only https origins can be trusted.
        assert!(
            !w.hypercoop(&w.root, &["session", "trust", "http://sessions.example"])
                .status
                .success()
        );
    }

    #[test]
    fn requests_carrying_a_file_secret_do_not_follow_redirects() {
        let w = world();
        let key = "c".repeat(64);
        let file = w.config.join("secret");
        private_file(&file, &key);
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let location = format!("http://{}/stolen", target.local_addr().unwrap());
        let redirector = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", redirector.local_addr().unwrap());
        thread::spawn(move || {
            while let Ok((mut stream, _)) = redirector.accept() {
                let mut buffer = [0; 4096];
                let _ = stream.read(&mut buffer);
                let _ = std::io::Write::write_all(
                    &mut stream,
                    format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes(),
                );
            }
        });
        let text = refused(&w.join_with(&origin, &file), &key);
        assert!(text.contains("redirected"), "{text}");
        assert!(target.accept().is_err(), "redirect target was contacted");
    }

    #[test]
    fn create_with_secret_file_writes_private_invitation_and_never_prints_it() {
        let w = world();
        let file = w.config.join("hypercoop/admin-token");
        private_file(&file, &format!("{}\n", w.admin));
        let hypercoop = w.config.join("hypercoop");
        fs::set_permissions(&hypercoop, fs::Permissions::from_mode(0o700)).unwrap();
        // A planted symlink must be replaced, not followed.
        let victim = w.config.join("victim");
        fs::write(&victim, "keep").unwrap();
        symlink(&victim, hypercoop.join("last-invitation")).unwrap();
        let log = w.config.join("browser.log");
        let launcher = w.config.join("launcher.sh");
        private_file(
            &launcher,
            &format!("#!/bin/sh\necho \"$1\" >> {}\nexit 0\n", log.display()),
        );
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700)).unwrap();
        let output = Command::new("setsid")
            .arg(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(&w.root)
            .env("XDG_CONFIG_HOME", &w.config)
            .env("HYPERCOOP_BROWSER", &launcher)
            .args([
                "session",
                "create",
                "--server",
                &w.server,
                "--name",
                PROJECT,
                "--owner",
                "Host",
                "--secret-file",
                file.to_str().unwrap(),
            ])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout).unwrap();
        let path = hypercoop.join("last-invitation");
        assert!(stdout.contains(path.to_str().unwrap()));
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
        let meta = fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_file());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let invitation = fs::read_to_string(&path).unwrap();
        let key = invitation
            .lines()
            .find_map(|l| l.strip_prefix("key: "))
            .unwrap()
            .to_owned();
        for line in ["server: ", "name: ", "expires: "] {
            assert!(invitation.contains(line));
        }
        assert!(!stdout.contains(&key) && !stdout.contains(&w.admin));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(&key));
        assert!(
            fs::read_to_string(&log)
                .unwrap()
                .contains(&format!("{}/#ticket=", w.server))
        );
        // The peer joins with the key saved as a private file.
        let peer = w.config.join("peer");
        repo(&peer, ORIGIN);
        let key_file = w.config.join("invitation");
        private_file(&key_file, &key);
        let out = w.hypercoop(
            &peer,
            &[
                "session",
                "join",
                "--server",
                &w.server,
                "--name",
                PROJECT,
                "--owner",
                "Peer",
                "--secret-file",
                key_file.to_str().unwrap(),
            ],
        );
        assert!(out.status.success(), "{out:?}");
    }

    fn fake(dir: &Path, name: &str, body: &str) {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn create_with(w: &World, env: &[(&str, &std::ffi::OsStr)]) -> std::process::Output {
        let file = w.config.join("admin");
        private_file(&file, &w.admin);
        let mut command = Command::new("setsid");
        command
            .arg(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(&w.root)
            .env("XDG_CONFIG_HOME", &w.config)
            .args([
                "session", "create", "--server", &w.server, "--name", PROJECT,
            ])
            .args(["--owner", "Host", "--secret-file", file.to_str().unwrap()])
            .stdin(std::process::Stdio::null());
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    #[test]
    fn browser_launchers_fall_through_in_order_and_the_link_is_the_last_resort() {
        let w = world();
        let bin = w.config.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let log = w.config.join("order.log");
        for name in ["wslview", "explorer.exe"] {
            fake(
                &bin,
                name,
                &format!("echo {name} >> {}\nexit 3", log.display()),
            );
        }
        fake(
            &bin,
            "xdg-open",
            &format!("echo xdg-open >> {}\nexit 0", log.display()),
        );
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let out = create_with(&w, &[("PATH", path.as_ref())]);
        assert!(out.status.success(), "{out:?}");
        let order = fs::read_to_string(&log).unwrap();
        let lines: Vec<_> = order.lines().collect();
        assert_eq!(lines.first(), Some(&"wslview"));
        assert_eq!(lines.last(), Some(&"xdg-open"));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("#ticket="));

        // Every launcher failing (HYPERCOOP_BROWSER alone) still succeeds and prints the link
        // to standard error because setsid left no terminal.
        let w = world();
        let out = create_with(&w, &[("HYPERCOOP_BROWSER", "/bin/false".as_ref())]);
        assert!(out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(&format!("{}/#ticket=", w.server)),
            "{stderr}"
        );

        // A missing launcher program falls back the same way.
        let w = world();
        let out = create_with(
            &w,
            &[("HYPERCOOP_BROWSER", "/nonexistent/launcher".as_ref())],
        );
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("#ticket="));
    }

    #[test]
    fn launcher_that_keeps_running_or_exits_one_as_explorer_counts_as_success() {
        let w = world();
        let bin = w.config.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fake(&bin, "explorer.exe", "exit 1");
        fake(&bin, "slow", "exec sleep 6");
        let out = create_with(
            &w,
            &[("HYPERCOOP_BROWSER", bin.join("explorer.exe").as_os_str())],
        );
        assert!(out.status.success());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("#ticket="));
        let w = world();
        let start = std::time::Instant::now();
        let out = create_with(&w, &[("HYPERCOOP_BROWSER", bin.join("slow").as_os_str())]);
        assert!(out.status.success());
        assert!(start.elapsed() < std::time::Duration::from_secs(6));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("#ticket="));
    }
}

#[test]
fn plan_and_progress_cli_show_diffs_and_never_print_the_token() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .env("XDG_CONFIG_HOME", directory.path().join("config"))
        .args(["--exact", "plan_cli_child", "--ignored", "--nocapture"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore]
fn plan_cli_child() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("repo");
    repo(&root, "git@github.com:team/project.git");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let store = SessionStore::open(&directory.path().join("db.sqlite")).unwrap();
    let admin = "d".repeat(64);
    let admin_server = admin.clone();
    thread::spawn(move || session_server::serve(listener, store, &admin_server).unwrap());
    let invitation = SharedSession::create(&root, &origin, PROJECT, "Host", &admin).unwrap();
    let member_root = directory.path().join("member");
    repo(&member_root, "git@github.com:team/project.git");
    SharedSession::join(&member_root, &origin, PROJECT, "Member", &invitation.key).unwrap();
    let (_, _, token) = SharedSession::credentials(&root).unwrap().unwrap();
    let cli = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!text.contains(&token) && !text.contains(&admin), "{text}");
        (output.status.success(), text)
    };
    assert!(cli(&["claim", "T001"]).0);
    fs::write(
        root.join("docs/TASKS.md"),
        "## Tasks\n- [ ] T001: Implement | depends: - | accepts: AC-001 | files: feature.txt | subtasks: one; two\n- [ ] T002: Next | depends: T001 | accepts: AC-001 | files: next.txt\n",
    )
    .unwrap();

    // Mutating calls refuse the mismatching checkout, naming the live revision.
    let (ok, text) = cli(&["session", "progress", "T001", "--subtasks", "0"]);
    assert!(!ok && text.contains("revision 1") && text.contains("session plan check"));
    // Reads keep working and print the notice.
    let (ok, text) = cli(&["ready"]);
    assert!(ok && text.contains("revision 1"));

    let (ok, text) = cli(&["session", "plan", "check"]);
    assert!(ok, "{text}");
    assert!(
        text.contains("added: T002") && text.contains("changed: T001"),
        "{text}"
    );
    assert!(text.contains("critical path: 1 -> 2"), "{text}");
    let (ok, text) = cli(&["session", "plan", "check", "--json"]);
    assert!(ok && text.contains("\"added\":[\"T002\"]"), "{text}");
    // A check never changes the live revision: a push after it still reports revision 2.
    let (ok, text) = cli(&["session", "plan", "push"]);
    assert!(ok && text.contains("live revision is now 2"), "{text}");
    let (ok, text) = cli(&["session", "plan", "push"]);
    assert!(!ok && text.contains("identical"), "{text}");
    let (ok, text) = cli(&["session", "plan", "push", "--bogus"]);
    assert!(!ok && text.contains("Usage"), "{text}");

    // A member (not the host) can check and push, but not release claims.
    let member = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(&member_root)
            .args(args)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !text.contains(&token) && !text.contains(&invitation.key),
            "{text}"
        );
        (output.status.success(), text)
    };
    fs::write(
        member_root.join("docs/TASKS.md"),
        "## Tasks\n- [ ] T001: Implement | depends: - | accepts: AC-001 | files: feature.txt | subtasks: one; two\n",
    )
    .unwrap();
    let (ok, text) = member(&["session", "plan", "check", "--release-claims"]);
    assert!(!ok && text.contains("only the host"), "{text}");
    let (ok, text) = member(&["session", "plan", "push", "--release-claims"]);
    assert!(!ok && text.contains("only the host"), "{text}");
    let (ok, text) = member(&["session", "plan", "check"]);
    assert!(ok && text.contains("removed: T002"), "{text}");
    let (ok, text) = member(&["session", "plan", "push"]);
    assert!(ok && text.contains("live revision is now 3"), "{text}");
    // The host's checkout now differs; put it back so the progress calls below still work.
    fs::write(
        root.join("docs/TASKS.md"),
        fs::read_to_string(member_root.join("docs/TASKS.md")).unwrap(),
    )
    .unwrap();

    let (ok, text) = cli(&[
        "session",
        "progress",
        "T001",
        "--subtasks",
        "0",
        "--note",
        "going",
    ]);
    assert!(ok && text.contains("50%"), "{text}");
    let (ok, text) = cli(&["session", "progress", "T001", "--subtasks", "1", "--json"]);
    assert!(
        ok && text.contains("\"progress_percent\":50") && text.contains("subtasks"),
        "{text}"
    );
    let (ok, _) = cli(&["session", "progress", "T001", "--percent", "10"]);
    assert!(!ok);
    let (ok, _) = cli(&["session", "progress", "T002", "--percent", "10"]);
    assert!(!ok);
    assert!(cli(&["session", "leave"]).0);
}

/// `hypercoop session open` (AC-058) against a real `hypercoop serve` process and a stub browser.
#[cfg(target_os = "linux")]
mod open_dashboard {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::{Child, Output, Stdio};
    use std::time::{Duration, Instant};

    struct World {
        _dir: tempfile::TempDir,
        repo: PathBuf,
        config: PathBuf,
        origin: String,
        port: u16,
        db: PathBuf,
        token: PathBuf,
        admin: String,
        browser: PathBuf,
        log: PathBuf,
        serve: Option<Child>,
    }

    /// Kills every process whose command line mentions `needle`, except this one.
    fn kill_matching(needle: &str) {
        for entry in fs::read_dir("/proc").unwrap().flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let cmdline = fs::read(entry.path().join("cmdline")).unwrap_or_default();
            if pid != std::process::id() && String::from_utf8_lossy(&cmdline).contains(needle) {
                let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
            }
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            if let Some(mut child) = self.serve.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            kill_matching(self.db.to_str().unwrap());
        }
    }

    fn private(path: &Path, content: &str, mode: u32) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn world() -> World {
        let dir = tempfile::tempdir().unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let repo_path = dir.path().join("repo");
        repo(&repo_path, "git@github.com:team/project.git");
        let admin = "f".repeat(64);
        let token = dir.path().join("admin-token");
        private(&token, &admin, 0o600);
        let browser = dir.path().join("browser.sh");
        let log = dir.path().join("browser.log");
        private(
            &browser,
            &format!("#!/bin/sh\necho \"$1\" >> {}\n", log.display()),
            0o700,
        );
        World {
            config: dir.path().join("config"),
            origin: format!("http://127.0.0.1:{port}"),
            port,
            db: dir.path().join("sessions.sqlite"),
            repo: repo_path,
            token,
            admin,
            browser,
            log,
            serve: None,
            _dir: dir,
        }
    }

    fn healthy(origin: &str) -> bool {
        hypercoop::session_client::server_healthy(origin)
    }

    impl World {
        fn start_serve(&mut self) {
            self.serve = Some(
                Command::new(env!("CARGO_BIN_EXE_hypercoop"))
                    .env("XDG_CONFIG_HOME", &self.config)
                    .args(["serve", "--listen", &format!("127.0.0.1:{}", self.port)])
                    .arg("--db")
                    .arg(&self.db)
                    .arg("--admin-token-file")
                    .arg(&self.token)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap(),
            );
            let deadline = Instant::now() + Duration::from_secs(10);
            while !healthy(&self.origin) {
                assert!(Instant::now() < deadline, "serve did not start");
                thread::sleep(Duration::from_millis(50));
            }
        }

        fn stop_serve(&mut self) {
            let mut child = self.serve.take().unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(!healthy(&self.origin));
        }

        fn link(&self) {
            let out = Command::new("setsid")
                .arg(env!("CARGO_BIN_EXE_hypercoop"))
                .current_dir(&self.repo)
                .env("XDG_CONFIG_HOME", &self.config)
                .args(["session", "create", "--server", &self.origin])
                .args(["--name", "demo", "--owner", "Host", "--no-browser"])
                .arg("--secret-file")
                .arg(&self.token)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        }

        fn open(&self, browser: &Path) -> Output {
            Command::new(env!("CARGO_BIN_EXE_hypercoop"))
                .current_dir(&self.repo)
                .env("XDG_CONFIG_HOME", &self.config)
                .env("HYPERCOOP_BROWSER", browser)
                .args(["session", "open"])
                .stdin(Stdio::null())
                .output()
                .unwrap()
        }

        fn launches(&self) -> Vec<String> {
            fs::read_to_string(&self.log)
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }

        fn member_token(&self) -> String {
            let storage = self.config.join("hypercoop/sessions");
            let binding = fs::read_dir(storage).unwrap().next().unwrap().unwrap();
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(binding.path()).unwrap()).unwrap();
            value["token"].as_str().unwrap().to_owned()
        }
    }

    fn text(output: &[u8]) -> String {
        String::from_utf8_lossy(output).into_owned()
    }

    #[test]
    fn serve_records_loopback_start_and_open_prints_no_secret() {
        let mut w = world();
        w.start_serve();
        let record_path = w.config.join("hypercoop/local-server.json");
        let mode = fs::metadata(&record_path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let raw = fs::read_to_string(&record_path).unwrap();
        let record: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            record,
            serde_json::json!({
                "listen": format!("127.0.0.1:{}", w.port),
                "db": w.db,
                "admin_token_file": w.token,
            })
        );
        assert!(!raw.contains(&w.admin));

        w.link();
        let out = w.open(&w.browser);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            text(&out.stdout),
            format!(
                "session: demo\nserver: {}\ndashboard_opened: true\n",
                w.origin
            )
        );
        assert_eq!(text(&out.stderr), "");
        let launches = w.launches();
        assert_eq!(launches.len(), 1);
        let ticket = launches[0]
            .strip_prefix(&format!("{}/#ticket=", w.origin))
            .expect("the browser got the origin and a ticket fragment");
        let member = w.member_token();
        for secret in [ticket, &member, &w.admin] {
            assert!(!text(&out.stdout).contains(secret));
            assert!(!text(&out.stderr).contains(secret));
        }
    }

    #[test]
    fn open_starts_a_dead_loopback_server_from_the_record() {
        let mut w = world();
        w.start_serve();
        w.link();
        w.stop_serve();
        let out = w.open(&w.browser);
        assert!(out.status.success(), "{out:?}");
        assert!(text(&out.stdout).contains("dashboard_opened: true"));
        assert!(healthy(&w.origin), "the server was restarted");
        let log = fs::read_to_string(format!("{}.log", w.db.display())).unwrap();
        assert!(!log.contains(&w.admin));
        assert_eq!(w.launches().len(), 1);
        // The restarted server keeps serving the same database: the session still signs in.
        assert!(w.open(&w.browser).status.success());
        assert_eq!(w.launches().len(), 2);
    }

    #[test]
    fn open_without_a_usable_record_is_server_unreachable() {
        let mut w = world();
        w.start_serve();
        w.link();
        w.stop_serve();
        let record = w.config.join("hypercoop/local-server.json");
        let saved = fs::read_to_string(&record).unwrap();
        // A record for a different port is not the server this origin points at.
        let other = saved.replace(&format!(":{}\"", w.port), ":1\"");
        assert_ne!(other, saved);
        private(&record, &other, 0o600);
        for case in ["mismatch", "missing", "world-readable"] {
            match case {
                "missing" => fs::remove_file(&record).unwrap(),
                "world-readable" => private(&record, &saved, 0o644),
                _ => {}
            }
            let out = w.open(&w.browser);
            assert!(!out.status.success(), "{case}: {out:?}");
            let stdout = text(&out.stdout);
            assert!(
                stdout.contains("reason: server_unreachable"),
                "{case}: {stdout}"
            );
            assert!(
                stdout.contains("dashboard_opened: false"),
                "{case}: {stdout}"
            );
            assert!(!healthy(&w.origin), "{case}");
            assert!(w.launches().is_empty(), "{case}");
        }
    }

    #[test]
    fn open_in_an_unlinked_project_points_to_session_connect() {
        let w = world();
        let out = w.open(&w.browser);
        assert!(!out.status.success());
        let stdout = text(&out.stdout);
        assert!(stdout.contains("reason: not_linked"), "{stdout}");
        assert!(!stdout.contains("session:"), "{stdout}");
        assert!(text(&out.stderr).contains("session_connect"));
        assert!(w.launches().is_empty());
    }

    #[test]
    fn open_without_a_browser_says_so_and_points_to_the_terminal_command() {
        let mut w = world();
        w.start_serve();
        w.link();
        let out = w.open(Path::new("/nonexistent/browser"));
        assert!(!out.status.success());
        let stdout = text(&out.stdout);
        assert!(stdout.contains("dashboard_opened: false"), "{stdout}");
        assert!(!stdout.contains("reason:"), "{stdout}");
        assert!(text(&out.stderr).contains("hypercoop session dashboard"));
        assert!(!text(&out.stderr).contains("ticket"));
    }

    #[test]
    fn usage_lists_session_open() {
        let out = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .args(["session", "--help"])
            .output()
            .unwrap();
        assert!(text(&out.stdout).contains("hypercoop session open"));
    }
}
