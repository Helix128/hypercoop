//! `hypercoop admin` against an in-process loopback server with throwaway secrets.
#![cfg(unix)]

mod common;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use hypercoop::session_server;
use hypercoop::session_store::SessionStore;

const PRD: &str = "## Objective\nDeliver.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nFixed.\n## Acceptance Criteria\n- AC-001: Works.\n";
const ARCH: &str = "## Stack\nShell.\n## Directory Structure\nsrc/\n## Data Model\nStateless.\n## API/CLI Contracts\nCLI.\n";
const TASKS: &str =
    "## Tasks\n- [ ] T001: Implement | depends: - | accepts: AC-001 | files: feature.txt\n";

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success());
}

fn private_file(path: &Path, content: &str, mode: u32) {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// True when the text holds a run of 64 hex digits: a secret, ticket, cookie id or CSRF token.
fn leaks_token(text: &str) -> bool {
    let mut run = 0;
    text.bytes().any(|b| {
        run = if matches!(b, b'0'..=b'9' | b'a'..=b'f') {
            run + 1
        } else {
            0
        };
        run >= 64
    })
}

struct World {
    dir: tempfile::TempDir,
    config: PathBuf,
    server: String,
    admin: String,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let store = SessionStore::open(&dir.path().join("db.sqlite")).unwrap();
    let admin = "d".repeat(64);
    let token = admin.clone();
    thread::spawn(move || session_server::serve(listener, store, &token).unwrap());
    let config = dir.path().join("config");
    private_file(
        &config.join("hypercoop/admin-token"),
        &format!("{admin}\n"),
        0o600,
    );
    World {
        dir,
        config,
        server,
        admin,
    }
}

impl World {
    fn command(&self, args: &[&str]) -> Command {
        // setsid drops the controlling terminal.
        let mut command = Command::new("setsid");
        command
            .arg(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(self.dir.path())
            .env("XDG_CONFIG_HOME", &self.config)
            .env("HYPERCOOP_BROWSER", "/bin/false")
            .args(args)
            .stdin(Stdio::null());
        command
    }

    fn admin(&self, args: &[&str]) -> Output {
        let mut all = vec!["admin"];
        all.extend(args);
        all.extend(["--server", &self.server]);
        self.command(&all).output().unwrap()
    }

    fn create(&self, name: &str) {
        let root = self.dir.path().join(format!("repo-{name}"));
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(root.join("docs/PRD.md"), PRD).unwrap();
        fs::write(root.join("docs/ARCHITECTURE.md"), ARCH).unwrap();
        fs::write(root.join("docs/TASKS.md"), TASKS).unwrap();
        git(&root, &["init", "-b", "main"]);
        git(
            &root,
            &["remote", "add", "origin", "git@github.com:team/project.git"],
        );
        git(&root, &["add", "."]);
        git(
            &root,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-m",
                "base",
            ],
        );
        let file = self.config.join("hypercoop/admin-token");
        let output = self
            .command(&[
                "session",
                "create",
                "--server",
                &self.server,
                "--name",
                name,
                "--owner",
                "Host",
                "--secret-file",
                file.to_str().unwrap(),
                "--no-browser",
            ])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    /// Runs `hypercoop admin delete <name>` on a pseudo-terminal that types `typed`.
    fn delete_on_tty(&self, name: &str, typed: &str) -> (i32, String) {
        self.delete_on_tty_at(&self.server, name, typed)
    }

    fn delete_on_tty_at(&self, server: &str, name: &str, typed: &str) -> (i32, String) {
        let script = r#"
import errno, os, pty, select, sys
typed = sys.argv[1].encode()
argv = sys.argv[2:]
pid, fd = pty.fork()
if pid == 0:
    os.execv(argv[0], argv)
def read_some():
    if not select.select([fd], [], [], 10)[0]:
        os.kill(pid, 9)
        raise AssertionError('timed out')
    try:
        return os.read(fd, 4096)
    except OSError as e:
        if e.errno == errno.EIO:
            return b''
        raise
out = b''
while b'confirm deletion: ' not in out:
    chunk = read_some()
    if not chunk:
        break
    out += chunk
else:
    os.write(fd, typed + b'\n')
while True:
    chunk = read_some()
    if not chunk:
        break
    out += chunk
_, status = os.waitpid(pid, 0)
sys.stdout.write(out.decode(errors='replace'))
sys.stdout.write('\nEXIT:%d\n' % os.waitstatus_to_exitcode(status))
"#;
        let output = Command::new("python3")
            .args([
                "-c",
                script,
                typed,
                env!("CARGO_BIN_EXE_hypercoop"),
                "admin",
                "delete",
                name,
                "--server",
                server,
            ])
            .current_dir(self.dir.path())
            .env("XDG_CONFIG_HOME", &self.config)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        let (body, code) = text.rsplit_once("EXIT:").unwrap();
        (code.trim().parse().unwrap(), body.to_owned())
    }

    fn listed(&self) -> String {
        let out = self.admin(&["list"]);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn list_prints_table_and_json_without_secrets() {
    let w = world();
    w.create("alpha-team");
    w.create("beta");
    let out = w.admin(&["list"]);
    assert!(out.status.success(), "{out:?}");
    let shown = text(&out);
    assert!(
        shown.contains("alpha-team") && shown.contains("beta"),
        "{shown}"
    );
    assert!(shown.contains("2 sessions, database"), "{shown}");
    assert!(shown.contains("0/1") && shown.contains("active"), "{shown}");
    assert!(!leaks_token(&shown) && !shown.contains(&w.admin));
    let json = w.admin(&["list", "--json"]);
    assert!(json.status.success());
    let shown = text(&json);
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(value["session_count"], 2);
    assert!(!leaks_token(&shown));
    // An explicit secret file works too.
    let file = w.config.join("other");
    private_file(&file, &w.admin, 0o600);
    let out = w.admin(&["list", "--secret-file", file.to_str().unwrap()]);
    assert!(out.status.success());
}

#[test]
fn bad_secrets_and_servers_fail_cleanly() {
    let w = world();
    let secret = "e".repeat(64);
    let file = w.config.join("wrong");
    private_file(&file, &secret, 0o600);
    let out = w.admin(&["list", "--secret-file", file.to_str().unwrap()]);
    let shown = text(&out);
    assert!(!out.status.success());
    assert!(shown.contains("admin secret was rejected"), "{shown}");
    assert!(!shown.contains(&secret) && !leaks_token(&shown));
    // Loose permissions are refused before any request.
    let loose = w.config.join("loose");
    private_file(&loose, &w.admin, 0o644);
    let out = w.admin(&["list", "--secret-file", loose.to_str().unwrap()]);
    let shown = text(&out);
    assert!(
        !out.status.success() && shown.contains("mode 600"),
        "{shown}"
    );
    assert!(!shown.contains(&w.admin));
    // An untrusted https origin is refused and the secret is not sent.
    let out = w
        .command(&["admin", "list", "--server", "https://sessions.example"])
        .output()
        .unwrap();
    let shown = text(&out);
    assert!(!out.status.success());
    assert!(shown.contains("hypercoop session trust https://sessions.example"));
    assert!(!shown.contains(&w.admin));
    // Plain http to a non-loopback host is refused.
    let out = w
        .command(&["admin", "list", "--server", "http://sessions.example"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    // No server and no binding, and the secret can never be an argument.
    assert!(
        !w.command(&["admin", "list"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let out = w.admin(&["list", "--secret", &w.admin]);
    assert!(!out.status.success() && !text(&out).contains(&w.admin));
}

#[test]
fn an_old_server_gets_the_upgrade_hint() {
    let w = world();
    let old = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}", old.local_addr().unwrap());
    thread::spawn(move || {
        while let Ok((mut stream, _)) = old.accept() {
            let mut buffer = [0; 4096];
            let _ = stream.read(&mut buffer);
            let body = r#"{"error":"unknown endpoint"}"#;
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    for action in ["list", "dashboard"] {
        let out = w
            .command(&["admin", action, "--server", &server])
            .output()
            .unwrap();
        let shown = text(&out);
        assert!(!out.status.success());
        assert!(
            shown.contains("server does not support admin; upgrade it"),
            "{shown}"
        );
    }
}

#[test]
fn delete_needs_the_exact_name_typed_on_the_terminal() {
    let w = world();
    w.create("keep-me");
    w.create("drop-me");
    // Wrong name: no delete request, the session survives.
    let (code, shown) = w.delete_on_tty("drop-me", "drop-me2");
    assert_ne!(code, 0, "{shown}");
    assert!(shown.contains("nothing was deleted"), "{shown}");
    assert!(
        shown.contains("permanently deletes session drop-me"),
        "{shown}"
    );
    assert!(!leaks_token(&shown));
    assert!(w.listed().contains("drop-me"));
    // No terminal: fails closed even with the name on stdin and env vars set.
    let mut child = w
        .command(&["admin", "delete", "drop-me", "--server", &w.server])
        .env("HYPERCOOP_CONFIRM", "drop-me")
        .env("HYPERCOOP_YES", "1")
        .env("CI", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"drop-me\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(text(&out).contains("no terminal"), "{}", text(&out));
    assert!(w.listed().contains("drop-me"));
    // No flag skips it.
    for flag in ["--yes", "--force", "--confirm"] {
        let out = w.admin(&["delete", "drop-me", flag]);
        assert!(!out.status.success());
    }
    assert!(w.listed().contains("drop-me"));
    // The right name deletes only that session.
    let (code, shown) = w.delete_on_tty("drop-me", "drop-me");
    assert_eq!(code, 0, "{shown}");
    assert!(shown.contains("deleted session drop-me"), "{shown}");
    assert!(!leaks_token(&shown));
    let rest = w.listed();
    assert!(
        rest.contains("keep-me") && !rest.contains("drop-me"),
        "{rest}"
    );
    // Unknown and malformed names.
    let (code, shown) = w.delete_on_tty("drop-me", "drop-me");
    assert_ne!(code, 0);
    assert!(shown.contains("no session with that name"), "{shown}");
    let (code, _) = w.delete_on_tty("Bad_Name", "Bad_Name");
    assert_ne!(code, 0);
}

#[test]
fn dashboard_opens_only_a_fragment_ticket() {
    let w = world();
    let log = w.config.join("browser.log");
    let launcher = w.config.join("launcher.sh");
    common::write_script(
        &launcher,
        &format!("#!/bin/sh\nprintf '%s\\n' \"$#:$1\" > {}\n", log.display()),
    );
    let out = w
        .command(&["admin", "dashboard", "--server", &w.server])
        .env("HYPERCOOP_BROWSER", &launcher)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!text(&out).contains(&w.admin) && !leaks_token(&text(&out)));
    let line = fs::read_to_string(&log).unwrap();
    let url = line.trim().strip_prefix("1:").expect("one argument");
    let ticket = url
        .strip_prefix(&format!("{}/admin#ticket=", w.server))
        .unwrap();
    assert_eq!(ticket.len(), 64);
    assert!(!url.contains(&w.admin));
    // Without a working browser the link is printed once.
    let out = w.admin(&["dashboard"]);
    assert!(out.status.success());
    let shown = text(&out);
    assert_eq!(shown.matches("/admin#ticket=").count(), 1, "{shown}");
    assert!(!shown.contains(&w.admin));
}

/// Control or invisible formatting characters that must never reach the terminal (CR and LF
/// are allowed here; the callers count lines separately).
fn has_bad_char(text: &str) -> bool {
    text.chars().any(|c| {
        (c.is_control() && c != '\n' && c != '\r')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    })
}

const HOSTILE: &str =
    "evil\u{1b}[2J\u{1b}]0;title\u{7}\n\0\u{85}\u{202e}\u{2066}\u{200b}\u{feff}\u{2028}end";

/// A stub admin server that records every request line. `missing` is a route suffix that
/// answers 404; the delete route answers `delete_status` with `delete_body`.
struct Stub {
    server: String,
    log: Arc<Mutex<Vec<String>>>,
}

fn stub(overview: serde_json::Value, missing: &'static str, delete: (u16, String)) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let mut buffer = [0; 8192];
            let n = stream.read(&mut buffer).unwrap_or(0);
            let head = String::from_utf8_lossy(&buffer[..n]).into_owned();
            let line = head.lines().next().unwrap_or("").to_owned();
            seen.lock().unwrap().push(line.clone());
            let route = line.split(' ').nth(1).unwrap_or("");
            let (status, extra, body) = if !missing.is_empty() && route.ends_with(missing) {
                (404, "", r#"{"error":"unknown endpoint"}"#.to_owned())
            } else if route.ends_with("/ticket") {
                (200, "", format!(r#"{{"ticket":"{}"}}"#, "1".repeat(64)))
            } else if route.ends_with("/login") {
                (
                    200,
                    "Set-Cookie: hc_admin=abc123; HttpOnly\r\n",
                    format!(r#"{{"csrf":"{}"}}"#, "2".repeat(64)),
                )
            } else if route.ends_with("/sessions") {
                (200, "", overview.to_string())
            } else if route.ends_with("/delete") {
                (delete.0, "", delete.1.clone())
            } else {
                (204, "", String::new())
            };
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    Stub { server, log }
}

fn row(name: &str, repository: &str, status: &str) -> serde_json::Value {
    serde_json::json!({"name": name, "repository": repository, "members": 2, "tasks_total": 3,
        "tasks_integrated": 1, "plan_revision": 1, "version": 1, "last_activity_at": 1_700_000_000u64,
        "status": status, "state_bytes": 2048})
}

fn overview(rows: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({"session_count": rows.len(), "database_bytes": 4096, "sessions": rows})
}

#[test]
fn hostile_server_text_never_reaches_the_terminal() {
    let w = world();
    let s = stub(
        overview(vec![
            row(HOSTILE, HOSTILE, HOSTILE),
            row("victim", HOSTILE, "active"),
        ]),
        "",
        (
            400,
            serde_json::json!({"error": "bad\u{202e}\u{200b}\u{2066} text"}).to_string(),
        ),
    );
    let out = w
        .command(&["admin", "list", "--server", &s.server])
        .output()
        .unwrap();
    let shown = text(&out);
    assert!(out.status.success() && !has_bad_char(&shown), "{shown:?}");
    assert_eq!(shown.lines().count(), 4, "one line per row: {shown:?}");
    // Delete summary and error message, typed on a terminal.
    let (code, shown) = w.delete_on_tty_at(&s.server, "victim", "victim");
    assert_ne!(code, 0);
    assert!(
        shown.contains("permanently deletes session victim"),
        "{shown:?}"
    );
    assert!(shown.contains("bad") && !has_bad_char(&shown), "{shown:?}");
}

#[test]
fn table_columns_align_with_normal_text() {
    let w = world();
    w.create("alpha-team");
    let shown = w.listed();
    let mut lines = shown.lines();
    let (header, row) = (lines.next().unwrap(), lines.next().unwrap());
    assert_eq!(header.find("STATUS"), row.find("active"), "{shown}");
    assert_eq!(header.len() - "STATUS".len(), row.len() - "active".len());
}

#[test]
fn no_terminal_means_no_request_at_all() {
    let w = world();
    let s = stub(
        overview(vec![row("victim", "r", "active")]),
        "",
        (204, String::new()),
    );
    let mut child = w
        .command(&["admin", "delete", "victim", "--server", &s.server])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The child may exit before reading stdin; a broken pipe is expected here.
    let _ = child.stdin.take().unwrap().write_all(b"victim\n");
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(
        text(&out).contains("no terminal available"),
        "{}",
        text(&out)
    );
    assert!(
        s.log.lock().unwrap().is_empty(),
        "{:?}",
        s.log.lock().unwrap()
    );
}

#[test]
fn not_found_gives_clear_hints_on_every_admin_route() {
    let w = world();
    for missing in ["/ticket", "/login", "/sessions"] {
        let s = stub(overview(vec![]), missing, (204, String::new()));
        for action in ["list", "dashboard"] {
            if action == "dashboard" && missing != "/ticket" {
                continue;
            }
            let out = w
                .command(&["admin", action, "--server", &s.server])
                .output()
                .unwrap();
            let shown = text(&out);
            assert!(!out.status.success());
            assert!(
                shown.contains("server does not support admin; upgrade it"),
                "{missing} {shown}"
            );
        }
    }
    // The session vanished between the list and the delete.
    let s = stub(
        overview(vec![row("victim", "r", "active")]),
        "",
        (404, r#"{"error":"not found"}"#.into()),
    );
    let (code, shown) = w.delete_on_tty_at(&s.server, "victim", "victim");
    assert_ne!(code, 0);
    assert!(shown.contains("no session with that name"), "{shown}");
    assert!(!shown.contains("upgrade"));
}

#[test]
fn linked_session_server_is_used_only_when_trusted() {
    let w = world();
    w.create("linked");
    let root = w.dir.path().join("repo-linked");
    let run = |root: &Path| {
        w.command(&["admin", "list"])
            .current_dir(root)
            .output()
            .unwrap()
    };
    let out = run(&root);
    assert!(
        out.status.success() && text(&out).contains("linked"),
        "{out:?}"
    );
    // Point the binding at an untrusted https origin: refused, secret not sent.
    let dir = w.config.join("hypercoop/sessions");
    let binding = fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
    let saved = fs::read_to_string(&binding).unwrap();
    fs::write(
        &binding,
        saved.replace(&w.server, "https://sessions.example"),
    )
    .unwrap();
    let out = run(&root);
    let shown = text(&out);
    assert!(!out.status.success());
    assert!(
        shown.contains("hypercoop session trust https://sessions.example"),
        "{shown}"
    );
    assert!(!shown.contains(&w.admin));
    // Outside any linked repository there is no fallback.
    let out = run(w.dir.path());
    assert!(!out.status.success() && text(&out).contains("--server"));
}
