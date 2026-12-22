//! The session tools are listed only once the MCP server has seen a linked project. Every test
//! gets its own project and config directory through the child's environment.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

const HIDDEN: [&str; 4] = [
    "session_create",
    "session_join",
    "session_plan",
    "session_progress",
];

fn git(root: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    output.stdout
}

struct Fixture {
    _dir: tempfile::TempDir,
    project: PathBuf,
    other: PathBuf,
    config: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let other = dir.path().join("other");
    for repo in [&project, &other] {
        fs::create_dir_all(repo).unwrap();
        git(repo, &["init", "-q"]);
    }
    Fixture {
        config: dir.path().join("config"),
        project,
        other,
        _dir: dir,
    }
}

/// Where the client looks for the link of `repo`: named after its Git common directory.
fn link_path(config: &Path, repo: &Path) -> PathBuf {
    let output = git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let common = std::str::from_utf8(&output).unwrap().trim_end();
    // The client hashes the canonical path, which on Windows differs from Git's output.
    let common = fs::canonicalize(common).unwrap();
    let name: String = Sha256::digest(common.as_os_str().as_encoded_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    config.join(format!("hypercoop/sessions/{name}.json"))
}

/// Existence is all that counts, so the content is deliberately not a valid link.
fn link(config: &Path, repo: &Path) {
    let path = link_path(config, repo);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "damaged").unwrap();
}

struct Mcp {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Mcp {
    fn start(cwd: &Path, config: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .arg("mcp")
            .current_dir(cwd)
            .env("XDG_CONFIG_HOME", config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            next: 0,
        }
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        assert_ne!(self.output.read_line(&mut line).unwrap(), 0, "MCP closed");
        serde_json::from_str(&line).unwrap()
    }

    /// The next line must answer this request, so an unexpected notification fails the test.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let request =
            json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params});
        writeln!(self.input, "{request}").unwrap();
        let response = self.read();
        assert_eq!(response["id"], self.next, "{response}");
        response
    }

    fn list(&mut self) -> Vec<String> {
        self.request("tools/list", json!({}))["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }

    fn ping(&mut self) {
        self.request("ping", json!({}));
    }

    fn assert_list_changed(&mut self) {
        assert_eq!(
            self.read(),
            json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})
        );
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn assert_short(tools: &[String]) {
    assert_eq!(tools.len(), 12, "{tools:?}");
    for name in ["session_connect", "open_dashboard"] {
        assert!(tools.iter().any(|tool| tool == name), "{name} is missing");
    }
    for name in HIDDEN {
        assert!(!tools.iter().any(|tool| tool == name), "{name} is listed");
    }
}

fn assert_full(tools: &[String]) {
    assert_eq!(tools.len(), 16, "{tools:?}");
    for name in HIDDEN.into_iter().chain(["session_connect"]) {
        assert!(tools.iter().any(|tool| tool == name), "{name} is missing");
    }
}

#[test]
fn an_unlinked_project_lists_only_session_connect_and_never_announces_a_change() {
    let f = fixture();
    let mut mcp = Mcp::start(&f.project, &f.config);
    let init = mcp.request("initialize", json!({"protocolVersion": "2025-11-25"}));
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
    assert_short(&mcp.list());
    mcp.call("validate_specs", json!({}));
    mcp.ping();
    assert_short(&mcp.list());
}

#[test]
fn a_linked_project_lists_every_session_tool_without_a_notification() {
    let f = fixture();
    link(&f.config, &f.project);
    let mut mcp = Mcp::start(&f.project, &f.config);
    assert_full(&mcp.list());
    mcp.call("validate_specs", json!({}));
    mcp.ping();
}

#[test]
fn a_link_made_while_the_server_runs_is_announced_once_and_the_list_stays_full() {
    let f = fixture();
    let mut mcp = Mcp::start(&f.project, &f.config);
    assert_short(&mcp.list());
    link(&f.config, &f.project);
    mcp.call("session_connect", json!({"action": "status"}));
    mcp.assert_list_changed();
    mcp.call("session_connect", json!({"action": "status"}));
    mcp.ping();
    assert_full(&mcp.list());
    fs::remove_file(link_path(&f.config, &f.project)).unwrap();
    assert_full(&mcp.list());
}

#[test]
fn a_list_that_notices_the_link_itself_announces_nothing() {
    let f = fixture();
    let mut mcp = Mcp::start(&f.project, &f.config);
    assert_short(&mcp.list());
    link(&f.config, &f.project);
    assert_full(&mcp.list());
    mcp.call("validate_specs", json!({}));
    mcp.ping();
}

#[test]
fn a_linked_root_other_than_the_working_directory_counts() {
    let f = fixture();
    link(&f.config, &f.other);
    let mut mcp = Mcp::start(&f.project, &f.config);
    assert_short(&mcp.list());
    mcp.call("validate_specs", json!({"root": f.other}));
    mcp.assert_list_changed();
    assert_full(&mcp.list());
}

#[test]
fn a_root_seen_before_the_first_list_needs_no_notification() {
    let f = fixture();
    link(&f.config, &f.other);
    let mut mcp = Mcp::start(&f.project, &f.config);
    mcp.call("validate_specs", json!({"root": f.other}));
    assert_full(&mcp.list());
    mcp.ping();
}

#[cfg(unix)]
#[test]
fn a_link_with_wrong_permissions_counts() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    link(&f.config, &f.project);
    fs::set_permissions(
        link_path(&f.config, &f.project),
        fs::Permissions::from_mode(0o666),
    )
    .unwrap();
    assert_full(&Mcp::start(&f.project, &f.config).list());
}

#[cfg(unix)]
#[test]
fn an_open_sessions_directory_without_a_link_does_not_count() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    link(&f.config, &f.other);
    let sessions = f.config.join("hypercoop/sessions");
    fs::set_permissions(&sessions, fs::Permissions::from_mode(0o777)).unwrap();
    assert_short(&Mcp::start(&f.project, &f.config).list());
}

#[cfg(unix)]
#[test]
fn an_unsearchable_sessions_directory_without_a_link_does_not_count() {
    use std::os::unix::fs::PermissionsExt;
    /// Restores the mode on drop, so the temporary directory can be removed after a failure.
    struct Restore(PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }
    let f = fixture();
    let sessions = f.config.join("hypercoop/sessions");
    fs::create_dir_all(&sessions).unwrap();
    let _restore = Restore(sessions.clone());
    for mode in [0o000, 0o600] {
        fs::set_permissions(&sessions, fs::Permissions::from_mode(mode)).unwrap();
        // Permissions do not stop root, so there is nothing to check then.
        if fs::symlink_metadata(sessions.join("probe"))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
        {
            assert_short(&Mcp::start(&f.project, &f.config).list());
        }
    }
}

#[test]
fn git_and_config_errors_without_a_link_do_not_count() {
    let f = fixture();
    let plain = tempfile::tempdir().unwrap();
    assert_short(&Mcp::start(plain.path(), &f.config).list());
    // A relative config directory is refused, so no link path can be resolved.
    assert_short(&Mcp::start(&f.project, Path::new("relative")).list());
    fs::write(f.project.join(".git/config"), "[broken").unwrap();
    assert_short(&Mcp::start(&f.project, &f.config).list());
}

#[test]
fn hidden_tools_still_work_when_called_by_name() {
    let f = fixture();
    let mut mcp = Mcp::start(&f.project, &f.config);
    assert_short(&mcp.list());
    let plan = mcp.call("session_plan", json!({"action": "check"}));
    assert!(
        plan.to_string()
            .contains("no shared session is bound to this checkout"),
        "{plan}"
    );
    let join = mcp.call(
        "session_join",
        json!({"server": "http://127.0.0.1:1", "name": "team", "owner": "Ada"}),
    );
    assert_eq!(join["result"]["structuredContent"]["argv"][2], "join");
}

#[test]
fn session_connect_names_the_terminal_commands() {
    let f = fixture();
    let mut mcp = Mcp::start(&f.project, &f.config);
    let list = mcp.request("tools/list", json!({}));
    let connect = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "session_connect")
        .unwrap();
    let description = connect["description"].as_str().unwrap();
    for command in ["create", "join", "plan", "progress"] {
        let command = format!("`hypercoop session {command}`");
        assert!(description.contains(&command), "{description}");
    }
}
