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
    let peer = SharedSession::load(&peer_root).unwrap().unwrap();
    assert!(peer.view().is_ok());
    assert!(peer.claim("T001", None).is_err());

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

// The launcher is a shell script, so this runs on Unix only.
#[cfg(unix)]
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

#[cfg(unix)]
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

const TASKS_V2: &str = "## Tasks\n- [ ] T001: Implement | depends: - | accepts: AC-001 | files: feature.txt | subtasks: one; two\n- [ ] T002: Next | depends: T001 | accepts: AC-001 | files: next.txt\n";

fn write_tasks(root: &Path, tasks: &str) {
    fs::write(root.join("docs/TASKS.md"), tasks).unwrap();
}

#[test]
fn plan_operations_work_with_a_mismatching_checkout() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .env("XDG_CONFIG_HOME", directory.path().join("config"))
        .args(["--exact", "plan_client_child", "--ignored", "--nocapture"])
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
#[ignore = "run by plan_operations_work_with_a_mismatching_checkout with isolated configuration"]
fn plan_client_child() {
    let directory = tempfile::tempdir().unwrap();
    let host_root = directory.path().join("host");
    let peer_root = directory.path().join("peer");
    repo(&host_root, "git@github.com:team/project.git");
    repo(&peer_root, "git@github.com:team/project.git");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let store = SessionStore::open(&directory.path().join("server.sqlite")).unwrap();
    let admin = "d".repeat(64);
    let server_admin = admin.clone();
    thread::spawn(move || session_server::serve(listener, store, &server_admin).unwrap());
    let invitation = SharedSession::create(&host_root, &origin, PROJECT, "Host", &admin).unwrap();
    SharedSession::join(&peer_root, &origin, PROJECT, "Peer", &invitation.key).unwrap();
    let host = SharedSession::load(&host_root).unwrap().unwrap();
    let peer = SharedSession::load(&peer_root).unwrap().unwrap();
    let reservation = peer.claim("T001", Some("cli")).unwrap();
    assert_eq!(host.plan_revision().unwrap(), 1);

    // The host's checkout now differs from the live plan; load, read-only and plan calls work.
    write_tasks(&host_root, TASKS_V2);
    let host = SharedSession::load(&host_root).unwrap().unwrap();
    assert!(host.view().is_ok());
    let error = host.release("T001", &reservation.id).unwrap_err();
    assert!(error.to_string().contains("revision 1"), "{error}");
    assert!(error.to_string().contains("session plan check"), "{error}");

    // A claimed task's subtasks change is allowed; check writes nothing.
    let report = host.plan_check(false).unwrap();
    assert_eq!(report.added, ["T002"]);
    assert_eq!(report.changed, ["T001"]);
    assert!(report.released.is_empty());
    assert_eq!(report.plan_revision, None);
    assert_eq!(host.plan_revision().unwrap(), 1);

    // A non-host member can check and push, but not release claims.
    write_tasks(&peer_root, TASKS_V2);
    let report = peer.plan_check(false).unwrap();
    assert_eq!(report.added, ["T002"]);
    assert_eq!(report.changed, ["T001"]);
    for error in [
        peer.plan_check(true).unwrap_err(),
        peer.plan_push(true).unwrap_err(),
    ] {
        assert_eq!(error.status(), Some(400), "{error}");
        assert!(error.to_string().contains("only the host"), "{error}");
    }
    assert_eq!(host.plan_revision().unwrap(), 1);

    let pushed = peer.plan_push(false).unwrap();
    assert_eq!(pushed.plan_revision, Some(2));
    assert_eq!(host.plan_revision().unwrap(), 2);
    // The server's message is surfaced for rejected plans (a no-op here).
    let error = host.plan_push(false).unwrap_err();
    assert_eq!(error.status(), Some(409), "{error}");
    assert!(error.to_string().contains("identical"), "{error}");
    assert!(
        !error.to_string().contains("rejected the request"),
        "{error}"
    );
    assert_eq!(host.plan_revision().unwrap(), 2);

    // Release-claims: dropping a claimed task's files needs the flag.
    let released = TASKS_V2.replace("files: feature.txt", "files: other.txt");
    write_tasks(&host_root, &released);
    assert!(host.plan_check(false).is_err());
    let report = host.plan_check(true).unwrap();
    assert_eq!(report.released, ["T001"]);
    assert_eq!(peer.view().unwrap().reservations.len(), 1);
    // A second push builds on the live revision, so the base is not a stale constant.
    assert_eq!(host.plan_push(true).unwrap().plan_revision, Some(3));
    assert!(peer.view().unwrap().reservations.is_empty());

    // The peer's checkout is behind: reads work, mutations name the live revision.
    assert!(peer.view().is_ok());
    let error = peer.claim("T001", None).unwrap_err();
    assert!(error.to_string().contains("revision 3"), "{error}");
    write_tasks(&peer_root, &released);
    let reservation = peer.claim("T001", None).unwrap();

    // Progress round trip with the live claim ID.
    let progress = peer
        .report_progress("T001", Some(vec![0]), None, Some("halfway"))
        .unwrap();
    assert_eq!(progress.progress_percent, Some(50));
    assert_eq!(progress.progress_kind.as_deref(), Some("subtasks"));
    assert_eq!(progress.progress_note.as_deref(), Some("halfway"));
    assert_eq!(
        host.report_progress("T001", None, Some(10), None)
            .unwrap_err()
            .to_string(),
        "you hold no active claim on that task"
    );
    assert!(peer.report_progress("T001", None, Some(10), None).is_err());
    assert_eq!(reservation.task_id, "T001");

    // Bindings from older versions carry the hashes and still load; new ones never write them.
    let storage =
        Path::new(&std::env::var_os("XDG_CONFIG_HOME").unwrap()).join("hypercoop/sessions");
    for entry in fs::read_dir(storage).unwrap() {
        let path = entry.unwrap().path();
        let mut binding: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(binding.get("hashes").is_none());
        binding["hashes"] = serde_json::json!({"prd": "a", "architecture": "b", "tasks": "c"});
        fs::write(&path, serde_json::to_vec(&binding).unwrap()).unwrap();
    }
    assert!(
        SharedSession::load(&host_root)
            .unwrap()
            .unwrap()
            .view()
            .is_ok()
    );
    assert!(SharedSession::load(&peer_root).unwrap().is_some());

    // A proposal is captured once: a later local edit is not pushed (revision 3 -> 4).
    let line =
        |id: &str| format!("- [ ] {id}: Extra | depends: - | accepts: AC-001 | files: {id}.txt\n");
    let base = format!("{released}{}", line("T003"));
    write_tasks(&host_root, &base);
    let proposal = host.prepare_plan_push(false).unwrap();
    assert_eq!(
        (proposal.base_revision, &proposal.report.added[..]),
        (3, &["T003".to_string()][..])
    );
    write_tasks(&host_root, &format!("{base}{}", line("T004")));
    let pushed = host.push_proposal(&proposal).unwrap();
    assert_eq!(
        (pushed.plan_revision, &pushed.added[..]),
        (Some(4), &["T003".to_string()][..])
    );
    let left = host.plan_check(false).unwrap();
    assert_eq!(
        left.added,
        ["T004"],
        "the edit made after prepare was pushed"
    );

    // A plan changed on the server after prepare makes the push fail without overwriting.
    let stale = host.prepare_plan_push(false).unwrap();
    write_tasks(
        &host_root,
        &format!("{base}{}{}", line("T004"), line("T005")),
    );
    assert_eq!(host.plan_push(false).unwrap().plan_revision, Some(5));
    let error = host.push_proposal(&stale).unwrap_err();
    assert_eq!(error.status(), Some(409), "{error}");
    assert!(error.to_string().contains("revision is 5"), "{error}");
    assert_eq!(host.plan_revision().unwrap(), 5);
}

#[test]
fn server_error_messages_are_sanitized() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .env("XDG_CONFIG_HOME", directory.path().join("config"))
        .args(["--exact", "sanitize_child", "--ignored", "--nocapture"])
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
#[ignore = "run by server_error_messages_are_sanitized with isolated configuration"]
fn sanitize_child() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("host");
    repo(&root, "git@github.com:team/project.git");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let store = SessionStore::open(&directory.path().join("server.sqlite")).unwrap();
    let admin = "d".repeat(64);
    let server_admin = admin.clone();
    thread::spawn(move || session_server::serve(listener, store, &server_admin).unwrap());
    SharedSession::create(&root, &origin, PROJECT, "Host", &admin).unwrap();
    let storage =
        Path::new(&std::env::var_os("XDG_CONFIG_HOME").unwrap()).join("hypercoop/sessions");
    let binding = fs::read_dir(storage)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();

    let messages = [
        "bad\nline".to_owned(),
        "esc\u{1b}[31m".to_owned(),
        "nul\0byte".to_owned(),
        "x".repeat(513),
        "plan changed; live plan revision is 7".to_owned(),
    ];
    let fake = TcpListener::bind("127.0.0.1:0").unwrap();
    let fake_origin = format!("http://{}", fake.local_addr().unwrap());
    let served = messages.clone();
    let server = thread::spawn(move || {
        for message in served {
            let (mut stream, _) = fake.accept().unwrap();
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
            let body = serde_json::json!({ "error": message }).to_string();
            write!(
                stream,
                "HTTP/1.1 409 Conflict\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let saved = fs::read_to_string(&binding).unwrap();
    fs::write(&binding, saved.replace(&origin, &fake_origin)).unwrap();
    let session = SharedSession::load(&root).unwrap().unwrap();
    for message in &messages[..4] {
        let text = session.plan_check(false).unwrap_err().to_string();
        assert!(
            text.contains("conflicts with the session state"),
            "{text:?}"
        );
        assert!(!text.chars().any(char::is_control), "{text:?}");
        assert!(!text.contains(&message[..3]), "{text:?}");
        assert!(!text.contains("xxx"), "{text:?}");
    }
    let text = session.plan_check(false).unwrap_err().to_string();
    assert_eq!(text, "plan changed; live plan revision is 7");
    server.join().unwrap();
}
