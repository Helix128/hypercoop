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
            "secret",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("secret"));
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
