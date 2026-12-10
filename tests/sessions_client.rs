use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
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
fn sessions_use_private_config_and_fail_closed() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .env("XDG_CONFIG_HOME", directory.path().join("config"))
        .args([
            "--exact",
            "session_client_child",
            "--ignored",
            "--nocapture",
        ])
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
#[ignore = "run by sessions_use_private_config_and_fail_closed with isolated configuration"]
fn session_client_child() {
    redirect_cannot_forward_invitation_and_errors_exclude_secrets();
    let directory = tempfile::tempdir().unwrap();
    let host_root = directory.path().join("host");
    let peer_root = directory.path().join("peer");
    let wrong_root = directory.path().join("wrong");
    repo(
        &host_root,
        "https://hidden-user:hidden-secret@GITHUB.com/team/project.git",
    );
    repo(&peer_root, "git@github.com:team/project.git");
    repo(&wrong_root, "git@github.com:team/wrong.git");
    assert!(SharedSession::load(&peer_root).unwrap().is_none());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let store = SessionStore::open(&directory.path().join("server.sqlite")).unwrap();
    let admin = "d".repeat(64);
    let server_admin = admin.clone();
    thread::spawn(move || session_server::serve(listener, store, &server_admin).unwrap());
    let invitation = SharedSession::create(&host_root, &origin, PROJECT, "Host", &admin).unwrap();
    SharedSession::join(&peer_root, &origin, PROJECT, "Peer", &invitation.key).unwrap();
    let wrong =
        SharedSession::join(&wrong_root, &origin, PROJECT, "Wrong", &invitation.key).unwrap_err();
    assert_eq!(wrong.status(), Some(409));
    assert!(SharedSession::load(&wrong_root).unwrap().is_none());

    let dashboard = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(&peer_root)
        .args(["session", "dashboard"])
        .output()
        .unwrap();
    assert!(dashboard.status.success());
    let text = String::from_utf8(dashboard.stdout).unwrap();
    assert!(text.contains(&format!("dashboard: {origin}/\n")));
    assert!(text.contains(&format!("session: {PROJECT}\n")));
    let credential = text
        .lines()
        .find_map(|line| line.strip_prefix("credential: "))
        .unwrap();
    assert_eq!(credential.len(), 64);
    assert_ne!(credential, invitation.key);
    assert!(text.contains("do not paste it into chats"));
    let unbound = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
        .current_dir(&wrong_root)
        .args(["session", "dashboard"])
        .output()
        .unwrap();
    assert!(!unbound.status.success());
    assert!(String::from_utf8_lossy(&unbound.stderr).contains("no shared session"));

    let host = SharedSession::load(&host_root).unwrap().unwrap();
    let peer = SharedSession::load(&peer_root).unwrap().unwrap();
    assert_eq!(peer.view().unwrap().repository, "github.com/team/project");
    let reservation = peer.claim("T001", Some("cli")).unwrap();
    assert_eq!(reservation.client, "cli");
    assert_eq!(host.view().unwrap().reservations[0].client, "cli");
    let conflict = host.claim("T001", None).unwrap_err();
    assert_eq!(conflict.status(), Some(409));
    assert!(conflict.to_string().contains("Peer"));
    assert!(!conflict.to_string().contains(&invitation.key));
    let integration_ref = "refs/heads/main";
    assert!(
        host.complete("T001", &"e".repeat(40), integration_ref)
            .is_err()
    );
    let valid_commit = git(&host_root, &["rev-parse", "HEAD"]);
    host.complete("T001", &valid_commit, integration_ref)
        .unwrap();
    assert_eq!(peer.view().unwrap().completed["T001"], Some(valid_commit));

    let worktree = directory.path().join("worktree");
    git(
        &peer_root,
        &["worktree", "add", "--detach", worktree.to_str().unwrap()],
    );
    assert_eq!(
        SharedSession::load(&worktree)
            .unwrap()
            .unwrap()
            .view()
            .unwrap()
            .member_id,
        reservation.member_id
    );
    fs::write(peer_root.join("docs/TASKS.md"), TASKS.replace("[ ]", "[x]")).unwrap();
    assert!(SharedSession::load(&peer_root).unwrap().is_some());
    fs::write(
        peer_root.join("docs/PRD.md"),
        PRD.replace("Deliver.", "Deliver more."),
    )
    .unwrap();
    assert!(SharedSession::load(&peer_root).is_err());

    let config = std::env::var_os("XDG_CONFIG_HOME").unwrap();
    let storage = Path::new(&config).join("hypercoop/sessions");
    let files: Vec<_> = fs::read_dir(&storage)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(files.len(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&storage).unwrap().permissions().mode() & 0o777,
            0o700
        );
        for path in &files {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    for path in &files {
        let content = fs::read_to_string(path).unwrap();
        assert!(!content.contains("hidden-secret"));
        assert!(!content.contains(&admin));
        assert!(!content.contains(&invitation.key));
    }
    assert!(SharedSession::leave(&peer_root).unwrap());
    assert!(SharedSession::load(&worktree).unwrap().is_none());
    assert!(!SharedSession::leave(&peer_root).unwrap());

    let unreachable = TcpListener::bind("127.0.0.1:0").unwrap();
    let offline = format!("http://{}", unreachable.local_addr().unwrap());
    drop(unreachable);
    let host_binding = fs::read_dir(storage)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut binding: serde_json::Value =
        serde_json::from_slice(&fs::read(&host_binding).unwrap()).unwrap();
    binding["server"] = serde_json::json!(offline);
    fs::write(&host_binding, serde_json::to_vec(&binding).unwrap()).unwrap();
    let session = SharedSession::load(&host_root).unwrap().unwrap();
    let error = session.claim("T001", None).unwrap_err();
    assert!(error.to_string().contains("could not reach"));
    assert!(host_binding.is_file());
    let error = SharedSession::join(&wrong_root, &offline, PROJECT, "Offline", &invitation.key)
        .unwrap_err();
    assert!(error.to_string().contains("could not reach"));
    assert!(SharedSession::load(&wrong_root).unwrap().is_none());
    assert!(
        SharedSession::join(
            &wrong_root,
            "http://example.com",
            PROJECT,
            "Insecure",
            &invitation.key
        )
        .is_err()
    );
}

fn redirect_cannot_forward_invitation_and_errors_exclude_secrets() {
    let directory = tempfile::tempdir().unwrap();
    repo(directory.path(), "ssh://git@github.com/team/project.git");
    let source = TcpListener::bind("127.0.0.1:0").unwrap();
    let source_uri = format!("http://{}", source.local_addr().unwrap());
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let target_addr = target.local_addr().unwrap();
    let invitation = "b".repeat(64);
    let echoed_secret = invitation.clone();
    let server = thread::spawn(move || {
        let (mut stream, _) = source.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&stream);
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
        }
        reader.read_exact(&mut vec![0; length]).unwrap();
        let body = format!("{{\"error\":\"{echoed_secret}\"}}");
        write!(
            stream,
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{target_addr}/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ).unwrap();
    });
    let error = SharedSession::join(directory.path(), &source_uri, PROJECT, "Peer", &invitation)
        .unwrap_err();
    assert_eq!(error.status(), Some(307));
    assert!(!error.to_string().contains(&invitation));
    server.join().unwrap();
    target.set_nonblocking(true).unwrap();
    assert!(target.accept().is_err());
}

#[test]
fn dashboard_url_carries_only_a_ticket_and_browser_override_gets_it_as_one_argument() {
    let directory = tempfile::tempdir().unwrap();
    let launcher = directory.path().join("launcher.sh");
    let record = directory.path().join("arguments");
    fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$#\" > '{0}.tmp'\nprintf '%s' \"$1\" >> '{0}.tmp'\nmv '{0}.tmp' '{0}'\n",
            record.display()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .env("XDG_CONFIG_HOME", directory.path().join("config"))
        .env("HYPERCOOP_BROWSER", &launcher)
        .env("LAUNCH_RECORD", &record)
        .args(["--exact", "browser_child", "--ignored", "--nocapture"])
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
fn browser_child() {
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
    let (_, _, credential) = SharedSession::credentials(&root).unwrap().unwrap();
    let url = SharedSession::dashboard_url(&root).unwrap();
    let ticket = url.strip_prefix(&format!("{origin}/#ticket=")).unwrap();
    assert_eq!(ticket.len(), 64);
    assert!(!url.contains(&credential) && !url.contains(&admin));
    assert!(hypercoop::session_client::open_browser(&url));
    let record = std::path::PathBuf::from(std::env::var_os("LAUNCH_RECORD").unwrap());
    for _ in 0..100 {
        if record.exists() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(fs::read_to_string(&record).unwrap(), format!("1\n{url}"));
}
