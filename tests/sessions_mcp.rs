use hypercoop::{session_client::SharedSession, session_server, session_store::SessionStore};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    net::TcpListener,
    path::Path,
    process::{Command, Stdio},
    thread,
};

fn git(root: &Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    );
}
fn repo(root: &Path) {
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(root.join("docs/PRD.md"), "## Objective\nDeliver.\n## Scope\nCLI.\n## Out of Scope\nWeb.\n## User Stories\nAs a user.\n## Edge Cases\nFixed.\n## Acceptance Criteria\n- AC-001: Works.\n").unwrap();
    fs::write(root.join("docs/ARCHITECTURE.md"), "## Stack\nShell.\n## Directory Structure\nsrc/\n## Data Model\nStateless.\n## API/CLI Contracts\nCLI.\n").unwrap();
    fs::write(
        root.join("docs/TASKS.md"),
        "## Tasks\n- [ ] T001: Implement | depends: - | accepts: AC-001 | files: feature.txt\n",
    )
    .unwrap();
    git(root, &["init", "-b", "main"]);
    git(
        root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/team/project.git",
        ],
    );
    git(root, &["add", "."]);
    git(
        root,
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
fn call(config: &Path, name: &str, args: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .arg("mcp")
        .env("XDG_CONFIG_HOME", config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{}", json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":name, "arguments":args}})).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}
/// Runs `initialize` with a client name, `tools/list`, then one tool call in one MCP process.
fn call_as_client(config: &Path, client: &str, name: &str, args: Value) -> (Value, Value) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .arg("mcp")
        .env("XDG_CONFIG_HOME", config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{"protocolVersion":"2025-06-18", "capabilities":{}, "clientInfo":{"name":client, "version":"1.0"}}})).unwrap();
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0", "id":2, "method":"tools/list"})
    )
    .unwrap();
    writeln!(stdin, "{}", json!({"jsonrpc":"2.0", "id":3, "method":"tools/call", "params":{"name":name, "arguments":args}})).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap().stdout;
    let lines: Vec<Value> = output
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect();
    (lines[1].clone(), lines[2].clone())
}
fn tools_list(config: &Path) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .arg("mcp")
        .env("XDG_CONFIG_HOME", config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(
        child.stdin.take().unwrap(),
        "{}",
        json!({"jsonrpc":"2.0", "id":2, "method":"tools/list"})
    )
    .unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}
#[test]
fn shared_operations_fail_closed_and_handoff_has_no_secrets() {
    // Isolate the client's configuration without changing the test runner's environment.
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .env("XDG_CONFIG_HOME", dir.path().join("config"))
        .args(["--exact", "shared_child", "--ignored"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
#[test]
#[ignore]
fn shared_child() {
    let dir = tempfile::tempdir().unwrap();
    let host = dir.path().join("host");
    let peer = dir.path().join("peer");
    repo(&host);
    repo(&peer);
    let config = std::env::var_os("XDG_CONFIG_HOME").unwrap();
    let config = Path::new(&config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let store = SessionStore::open(&dir.path().join("db")).unwrap();
    let admin = "a".repeat(64);
    let admin2 = admin.clone();
    thread::spawn(move || session_server::serve(listener, store, &admin2).unwrap());
    let invitation = SharedSession::create(&host, &origin, "team", "Host", &admin).unwrap();
    SharedSession::join(&peer, &origin, "team", "Peer", &invitation.key).unwrap();
    let r = call(config, "get_ready_tasks", json!({"root": peer}));
    assert_eq!(r["result"]["structuredContent"]["backend"], "shared");
    assert_eq!(
        r["result"]["structuredContent"]["ready_tasks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let r = call(
        config,
        "claim_task",
        json!({"root": peer, "task_id":"T001"}),
    );
    let reservation = r["result"]["structuredContent"]["reservation"]["id"]
        .as_str()
        .unwrap();
    let conflict = call(
        config,
        "claim_task",
        json!({"root": host, "task_id":"T001"}),
    );
    assert_eq!(conflict["result"]["isError"], true);
    assert!(conflict.to_string().contains("Peer"));
    let r = call(
        config,
        "release_task",
        json!({"root": peer, "task_id":"T001", "reservation_id": reservation}),
    );
    assert_eq!(r["result"]["structuredContent"]["released"], true);
    let (tools, r) = call_as_client(
        config,
        "Claude Code",
        "claim_task",
        json!({"root": peer, "task_id":"T001"}),
    );
    assert_eq!(tools, tools_list(config));
    let claim = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "claim_task")
        .unwrap();
    assert!(claim["inputSchema"]["properties"].get("client").is_none());
    let reservation = r["result"]["structuredContent"]["reservation"]["id"]
        .as_str()
        .unwrap();
    let host_view = SharedSession::load(&host).unwrap().unwrap().view().unwrap();
    assert_eq!(host_view.reservations[0].client, "claude-code");
    let r = call(
        config,
        "release_task",
        json!({"root": peer, "task_id":"T001", "reservation_id": reservation}),
    );
    assert_eq!(r["result"]["structuredContent"]["released"], true);
    let handoff = call(
        config,
        "session_join",
        json!({"server":origin, "name":"team", "owner":"Peer"}),
    );
    assert_eq!(handoff["result"]["structuredContent"]["argv"][2], "join");
    let rejected = call(
        config,
        "session_join",
        json!({"server":origin, "name":"team", "owner":"Peer", "invitation":invitation.key}),
    );
    assert_eq!(rejected["error"]["code"], -32602);
    assert!(!rejected.to_string().contains(&invitation.key));
    let offline = TcpListener::bind("127.0.0.1:0").unwrap();
    let offline_origin = format!("http://{}", offline.local_addr().unwrap());
    drop(offline);
    for entry in fs::read_dir(config.join("hypercoop/sessions")).unwrap() {
        let path = entry.unwrap().path();
        let mut binding: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        binding["server"] = json!(offline_origin);
        fs::write(path, serde_json::to_vec(&binding).unwrap()).unwrap();
    }
    let disconnected = call(
        config,
        "claim_task",
        json!({"root": peer, "task_id": "T001"}),
    );
    assert_eq!(disconnected["result"]["isError"], true);
    assert!(disconnected.to_string().contains("could not reach"));
    assert!(!peer.join(".hypercoop/state.json").exists());
    fs::write(peer.join("docs/PRD.md"), "changed").unwrap();
    let mismatch = call(config, "claim_task", json!({"root":peer, "task_id":"T001"}));
    assert_eq!(mismatch["result"]["isError"], true);
    assert!(!peer.join(".hypercoop/state.json").exists());
}
