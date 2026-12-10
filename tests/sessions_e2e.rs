// The binary server (`hypercoop serve`) is Linux-only; Windows refusal is covered in tests/cli.rs.
#![cfg(unix)]

use hypercoop::session_client::SharedSession;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn server(address: &str, db: &Path, token: &Path) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .args(["serve", "--listen", address, "--db"])
        .arg(db)
        .arg("--admin-token-file")
        .arg(token)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let server = Server(child);
    for _ in 0..100 {
        if std::net::TcpStream::connect(address).is_ok() {
            return server;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("server failed to start");
}
fn cli(root: &Path, config: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(root)
        .env("XDG_CONFIG_HOME", config)
        .args(args)
        .output()
        .unwrap()
}
fn mcp(root: &Path, config: &Path, name: &str, args: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .arg("mcp")
        .env("XDG_CONFIG_HOME", config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(root.exists());
    result
}
#[test]
fn binary_server_cross_client_race_and_git_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .env("XDG_CONFIG_HOME", dir.path().join("config"))
        .args(["--exact", "scenario", "--ignored", "--nocapture"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
#[test]
#[ignore]
fn scenario() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let seed = root.join("seed");
    fs::create_dir_all(seed.join("docs")).unwrap();
    fs::write(seed.join("docs/PRD.md"), "## Objective\nDeliver.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nFixed.\n## Acceptance Criteria\n- AC-001: Works.\n").unwrap();
    fs::write(seed.join("docs/ARCHITECTURE.md"), "## Stack\nShell.\n## Directory Structure\nsrc/\n## Data Model\nStateless.\n## API/CLI Contracts\nCLI.\n").unwrap();
    fs::write(seed.join("docs/TASKS.md"), "## Tasks\n- [ ] T001: Implement | depends: - | accepts: AC-001 | files: feature.txt\n- [ ] T002: Follow | depends: T001 | accepts: AC-001 | files: follow.txt\n").unwrap();
    git(&seed, &["init", "-b", "main"]);
    git(&seed, &["add", "."]);
    git(
        &seed,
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
    let remote = root.join("remote.git");
    git(
        root,
        &[
            "clone",
            "--bare",
            seed.to_str().unwrap(),
            remote.to_str().unwrap(),
        ],
    );
    let host = root.join("host");
    let peer = root.join("peer");
    for repo in [&host, &peer] {
        git(
            root,
            &["clone", remote.to_str().unwrap(), repo.to_str().unwrap()],
        );
        git(
            repo,
            &[
                "remote",
                "set-url",
                "origin",
                "https://github.com/team/project.git",
            ],
        );
    }
    let config = std::env::var_os("XDG_CONFIG_HOME").unwrap();
    let config = Path::new(&config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let origin = format!("http://{address}");
    let db = root.join("sessions.sqlite");
    let token = root.join("admin");
    let secret = "a".repeat(64);
    fs::write(&token, &secret).unwrap();
    let running = server(&address, &db, &token);
    let invite = SharedSession::create(&host, &origin, "team", "Host", &secret).unwrap();
    SharedSession::join(&peer, &origin, "team", "Peer", &invite.key).unwrap();
    let (claim, response) = thread::scope(|s| {
        let claim = s.spawn(|| cli(&host, config, &["claim", "T001", "--json"]));
        let response = s.spawn(|| {
            mcp(
                &peer,
                config,
                "claim_task",
                json!({"root":peer,"task_id":"T001"}),
            )
        });
        (claim.join().unwrap(), response.join().unwrap())
    });
    let mcp_success = response["result"]["isError"] != true;
    assert_ne!(
        claim.status.success(),
        mcp_success,
        "CLI: {} {}; MCP: {}",
        String::from_utf8_lossy(&claim.stdout),
        String::from_utf8_lossy(&claim.stderr),
        response
    );
    let loser = if mcp_success {
        String::from_utf8_lossy(&claim.stderr).into_owned()
    } else {
        response.to_string()
    };
    assert!(
        loser.contains(if mcp_success { "Peer" } else { "Host" }),
        "{loser}"
    );
    git(&peer, &["checkout", "-b", "task"]);
    fs::write(peer.join("feature.txt"), "work").unwrap();
    git(&peer, &["add", "feature.txt"]);
    git(
        &peer,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            "work",
        ],
    );
    let sha = git(&peer, &["rev-parse", "HEAD"]);
    drop(running);
    let offline = cli(&peer, config, &["claim", "T001"]);
    assert!(!offline.status.success());
    assert!(String::from_utf8_lossy(&offline.stderr).contains("no local operation was performed"));
    assert_eq!(git(&peer, &["rev-parse", "HEAD"]), sha);
    let _running = server(&address, &db, &token);
    let view = SharedSession::load(&host).unwrap().unwrap().view().unwrap();
    assert_eq!(view.reservations.len(), 1);
    assert!(cli(&host, config, &["release", "T001"]).status.success());
    git(&host, &["fetch", peer.to_str().unwrap(), "task"]);
    git(&host, &["merge", "--ff-only", "FETCH_HEAD"]);
    let completed = cli(
        &host,
        config,
        &[
            "session",
            "complete",
            "T001",
            "--commit",
            &sha,
            "--integration-ref",
            "refs/heads/main",
            "--qa-passed",
        ],
    );
    assert!(
        completed.status.success(),
        "{}",
        String::from_utf8_lossy(&completed.stderr)
    );
    let view = SharedSession::load(&peer).unwrap().unwrap().view().unwrap();
    assert_eq!(view.completed["T001"], Some(sha));
    assert!(view.ready.iter().any(|task| task.id == "T002"));
}
