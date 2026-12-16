//! Opening the shared-session dashboard on behalf of the agent: the one-call open (AC-058), the
//! loopback server autostart it relies on, and the once-per-12-hours open when an agent starts
//! (AC-059). Nothing here prints; no result carries a ticket, a URL fragment or a credential.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config;
use crate::session_client::{self, ClientError, SharedSession};

const RECORD_FILE: &str = "local-server.json";
const RECORD_LIMIT: u64 = 4096;
#[cfg(unix)]
const HEALTH_WAIT: Duration = Duration::from_secs(5);
/// A session's dashboard opens by itself at most once in this many seconds.
pub const AUTO_OPEN_INTERVAL: u64 = 12 * 60 * 60;
const LOCK_WAIT: Duration = Duration::from_secs(15);

/// What `hypercoop serve` writes on each loopback start so a dead local server can be restarted.
/// It holds paths and the listen address, never the admin token itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub listen: String,
    pub db: PathBuf,
    pub admin_token_file: PathBuf,
}

/// Whether a `--listen` value is a loopback address (`127.0.0.1:p`, `[::1]:p`, `localhost:p`).
pub fn is_loopback_listen(listen: &str) -> bool {
    if let Ok(address) = listen.parse::<SocketAddr>() {
        return address.ip().is_loopback();
    }
    listen
        .strip_prefix("localhost:")
        .is_some_and(|port| port.parse::<u16>().is_ok())
}

fn listen_port(listen: &str) -> Option<u16> {
    listen.rsplit_once(':')?.1.parse().ok()
}

/// Records a loopback server start. Does nothing for a non-loopback `listen`; the paths are made
/// absolute. The file is private (mode 600) and holds no secret.
pub fn write_record(listen: &str, db: &Path, admin_token_file: &Path) -> Result<(), ClientError> {
    if !is_loopback_listen(listen) {
        return Ok(());
    }
    let absolute = |path: &Path| {
        std::path::absolute(path).map_err(|_| ClientError::local("could not resolve a path"))
    };
    let record = Record {
        listen: listen.to_owned(),
        db: absolute(db)?,
        admin_token_file: absolute(admin_token_file)?,
    };
    let text = serde_json::to_string(&record)
        .map_err(|_| ClientError::local("could not encode the local server record"))?;
    session_client::write_private_config_file(RECORD_FILE, &text).map(|_| ())
}

/// The record, only when its file is private and every field is plausible.
pub fn read_record() -> Option<Record> {
    let text = session_client::read_private_config_file(RECORD_FILE, RECORD_LIMIT).ok()??;
    let record: Record = serde_json::from_str(&text).ok()?;
    (is_loopback_listen(&record.listen)
        && record.db.is_absolute()
        && record.admin_token_file.is_absolute())
    .then_some(record)
}

/// `(is loopback, port)` of a server origin.
fn origin_parts(origin: &str) -> Option<(bool, u16)> {
    let uri: ureq::http::Uri = origin.parse().ok()?;
    let authority = uri.authority()?;
    let host = authority.host().to_ascii_lowercase();
    let loopback = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    let default = if uri.scheme_str() == Some("https") {
        443
    } else {
        80
    };
    Some((loopback, authority.port_u16().unwrap_or(default)))
}

/// True when `origin` can be used: a non-loopback origin is not checked, a loopback one must
/// answer `/api/health`, starting it from the `hypercoop serve` record when it does not.
pub fn ensure_server(origin: &str) -> bool {
    let Some((loopback, port)) = origin_parts(origin) else {
        return false;
    };
    if !loopback || session_client::server_healthy(origin) {
        return true;
    }
    let Some(record) = read_record() else {
        return false;
    };
    // The record only helps when it is the server this origin points at.
    if listen_port(&record.listen) != Some(port) {
        return false;
    }
    start(&record, origin)
}

#[cfg(not(unix))]
fn start(_: &Record, _: &str) -> bool {
    false
}

/// Starts `hypercoop serve` detached from the record, output appended to `<db>.log`, and waits
/// at most five seconds for it to answer `/api/health`.
#[cfg(unix)]
fn start(record: &Record, origin: &str) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let Ok(program) = std::env::current_exe() else {
        return false;
    };
    let mut log_path: OsString = record.db.clone().into_os_string();
    log_path.push(".log");
    let Ok(log) = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_path)
    else {
        return false;
    };
    let Ok(errors) = log.try_clone() else {
        return false;
    };
    let Ok(mut child) = Command::new(program)
        .arg("serve")
        .args(["--listen", &record.listen, "--db"])
        .arg(&record.db)
        .arg("--admin-token-file")
        .arg(&record.admin_token_file)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors)
        .process_group(0)
        .spawn()
    else {
        return false;
    };
    let deadline = Instant::now() + HEALTH_WAIT;
    while Instant::now() < deadline {
        if session_client::server_healthy(origin) {
            return true;
        }
        if child.try_wait().is_ok_and(|status| status.is_some()) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    session_client::server_healthy(origin)
}

/// Result of an open attempt; it never holds a ticket, URL or credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub session: Option<String>,
    pub server: Option<String>,
    pub opened: bool,
    pub reason: Option<&'static str>,
    pub hint: Option<String>,
}

impl Opened {
    pub fn to_json(&self) -> Value {
        let mut data = json!({"dashboard_opened": self.opened});
        if let Some(session) = &self.session {
            data["session"] = json!(session);
        }
        if let Some(server) = &self.server {
            data["server"] = json!(server);
        }
        if let Some(reason) = self.reason {
            data["reason"] = json!(reason);
        }
        if let Some(hint) = &self.hint {
            data["hint"] = json!(hint);
        }
        data
    }
}

/// Opens the signed-in dashboard of the session linked to `root` (AC-058).
pub fn open_dashboard(root: &Path) -> Result<Opened, ClientError> {
    let Some((server, session, _)) = SharedSession::credentials(root)? else {
        return Ok(Opened {
            session: None,
            server: None,
            opened: false,
            reason: Some("not_linked"),
            hint: Some(
                "this project is not linked to a shared session; call session_connect (or run `hypercoop session create` or `join`)"
                    .into(),
            ),
        });
    };
    let failed = |reason, hint: String| Opened {
        session: Some(session.clone()),
        server: Some(server.clone()),
        opened: false,
        reason,
        hint: Some(hint),
    };
    let unreachable = || {
        failed(
            Some("server_unreachable"),
            format!(
                "the server at {server} did not answer and could not be started; start it, then run `hypercoop session open`"
            ),
        )
    };
    if !ensure_server(&server) {
        return Ok(unreachable());
    }
    let url = match SharedSession::dashboard_url(root) {
        Ok(url) => url,
        Err(error) if error.status().is_none() => return Ok(unreachable()),
        Err(error) => return Err(error),
    };
    if session_client::open_browser(&url) {
        return Ok(Opened {
            session: Some(session),
            server: Some(server),
            opened: true,
            reason: None,
            hint: None,
        });
    }
    Ok(failed(
        None,
        "no browser could be opened; run `hypercoop session dashboard` in a terminal".into(),
    ))
}

/// Whether the dashboard may open by itself on this machine (AC-059). `var` reads the
/// environment; `linux` says whether a display variable is required.
pub fn auto_open_allowed(
    auto_open: bool,
    linux: bool,
    var: impl Fn(&str) -> Option<OsString>,
) -> bool {
    let set = |name: &str| var(name).is_some();
    let non_empty = |name: &str| var(name).is_some_and(|v| !v.is_empty());
    auto_open
        && !set("HYPERCOOP_NO_BROWSER")
        && !set("CI")
        && (!linux || non_empty("DISPLAY") || non_empty("WAYLAND_DISPLAY"))
}

/// File name of the per-session marker under `<config>/hypercoop/`; it does not reveal the
/// server or the session name.
pub fn marker_name(server: &str, session: &str) -> String {
    let digest = Sha256::digest(format!("{server}\n{session}").as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("dashboard-opened-{hex}")
}

fn fresh(stamp: &str, now: u64, interval: u64) -> bool {
    stamp
        .trim()
        .parse::<u64>()
        .is_ok_and(|then| now >= then && now - then < interval)
}

/// An exclusive hold on a session's marker; the stamp is already written.
pub struct Claim(File);

impl Claim {
    /// Gives the claim back (the open failed), so a later start tries again.
    pub fn release(mut self) {
        let _ = self.0.set_len(0);
        let _ = self.0.flush();
    }
}

#[cfg(unix)]
fn open_marker(path: &Path) -> Option<File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    (metadata.is_file() && metadata.uid() == unsafe { libc::geteuid() }).then_some(file)
}

#[cfg(not(unix))]
fn open_marker(path: &Path) -> Option<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()
}

/// Takes the marker at `path` when its stamp is older than `interval` seconds before `now`,
/// stamping it `now`. The file lock makes this one winner across MCP processes; a process that
/// cannot get the lock within 15 seconds gives up. `None` means do not open.
pub fn claim_marker(path: &Path, now: u64, interval: u64) -> Option<Claim> {
    let mut file = open_marker(path)?;
    let deadline = Instant::now() + LOCK_WAIT;
    while file.try_lock().is_err() {
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut text = String::new();
    (&file).take(64).read_to_string(&mut text).ok()?;
    if fresh(&text, now, interval) {
        return None;
    }
    file.set_len(0).ok()?;
    file.seek(SeekFrom::Start(0)).ok()?;
    file.write_all(now.to_string().as_bytes()).ok()?;
    file.flush().ok()?;
    Some(Claim(file))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The automatic open that runs when `hypercoop mcp` starts. Every failure is silent and
/// nothing is written to standard output.
pub fn auto_open(root: &Path) {
    let Ok(cfg) = config::load(root) else {
        return;
    };
    if !auto_open_allowed(cfg.dashboard.auto_open, cfg!(target_os = "linux"), |name| {
        std::env::var_os(name)
    }) {
        return;
    }
    let Ok(Some((server, session, _))) = SharedSession::credentials(root) else {
        return;
    };
    let Ok(directory) = session_client::private_config_dir() else {
        return;
    };
    let marker = directory.join(marker_name(&server, &session));
    let Some(claim) = claim_marker(&marker, now(), AUTO_OPEN_INTERVAL) else {
        return;
    };
    if !open_dashboard(root).is_ok_and(|result| result.opened) {
        claim.release();
    }
}

/// Runs [`auto_open`] for `root` on a background thread.
pub fn spawn_auto_open(root: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("dashboard-auto-open".into())
        .spawn(move || auto_open(&root));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn loopback_listen_addresses() {
        for listen in ["127.0.0.1:8787", "[::1]:9", "localhost:80", "127.9.9.9:1"] {
            assert!(is_loopback_listen(listen), "{listen}");
        }
        for listen in [
            "0.0.0.0:8787",
            "10.0.0.1:1",
            "example.com:80",
            "localhost",
            "",
        ] {
            assert!(!is_loopback_listen(listen), "{listen}");
        }
        assert_eq!(listen_port("127.0.0.1:8787"), Some(8787));
    }

    #[test]
    fn origin_parts_report_loopback_and_port() {
        assert_eq!(origin_parts("http://127.0.0.1:8787"), Some((true, 8787)));
        assert_eq!(origin_parts("http://localhost"), Some((true, 80)));
        assert_eq!(origin_parts("https://[::1]"), Some((true, 443)));
        assert_eq!(origin_parts("https://example.com"), Some((false, 443)));
    }

    fn vars<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).into())
        }
    }

    #[test]
    fn gate_honours_config_env_and_display() {
        let display = [("DISPLAY", ":0")];
        assert!(auto_open_allowed(true, true, vars(&display)));
        assert!(auto_open_allowed(
            true,
            true,
            vars(&[("WAYLAND_DISPLAY", "w0")])
        ));
        assert!(!auto_open_allowed(false, true, vars(&display)));
        assert!(!auto_open_allowed(true, true, vars(&[])));
        assert!(!auto_open_allowed(true, true, vars(&[("DISPLAY", "")])));
        assert!(auto_open_allowed(true, false, vars(&[])));
        for blocker in ["HYPERCOOP_NO_BROWSER", "CI"] {
            let env = [("DISPLAY", ":0"), (blocker, "1")];
            assert!(!auto_open_allowed(true, true, vars(&env)), "{blocker}");
            let env = [(blocker, "")];
            assert!(!auto_open_allowed(true, false, vars(&env)), "{blocker}");
        }
    }

    #[test]
    fn marker_names_are_per_session_and_opaque() {
        let a = marker_name("http://127.0.0.1:1", "team");
        assert_eq!(a, marker_name("http://127.0.0.1:1", "team"));
        assert_ne!(a, marker_name("http://127.0.0.1:1", "other"));
        assert_ne!(a, marker_name("http://127.0.0.1:2", "team"));
        assert!(a.starts_with("dashboard-opened-") && !a.contains("team"));
    }

    #[test]
    fn stamps_are_fresh_only_inside_the_interval() {
        assert!(fresh("1000", 1000, 100));
        assert!(fresh("1000\n", 1099, 100));
        assert!(!fresh("1000", 1100, 100));
        assert!(!fresh("1000", 999, 100));
        assert!(!fresh("", 1000, 100));
        assert!(!fresh("junk", 1000, 100));
    }

    #[test]
    fn marker_opens_once_per_interval_and_can_be_released() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("marker");
        // Read the stamp only after the claim is dropped: Windows locks are mandatory.
        drop(claim_marker(&path, 1000, 100).expect("first claim"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "1000");
        assert!(claim_marker(&path, 1050, 100).is_none(), "still fresh");
        drop(claim_marker(&path, 1100, 100).expect("stale after the interval"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "1100");
        assert!(claim_marker(&path, 1150, 100).is_none(), "fresh again");
        claim_marker(&path, 1200, 100)
            .expect("stale again")
            .release();
        assert!(
            claim_marker(&path, 1201, 100).is_some(),
            "a released claim can be taken again"
        );
    }

    #[cfg(unix)]
    #[test]
    fn marker_refuses_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::write(&target, "x").unwrap();
        let link = dir.path().join("marker");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(claim_marker(&link, 1000, 100).is_none());
        assert_eq!(fs::read_to_string(&target).unwrap(), "x");
    }

    #[test]
    fn opened_json_holds_no_secret_fields() {
        let result = Opened {
            session: Some("team".into()),
            server: Some("http://127.0.0.1:1".into()),
            opened: true,
            reason: None,
            hint: None,
        };
        assert_eq!(
            result.to_json(),
            json!({"dashboard_opened": true, "session": "team", "server": "http://127.0.0.1:1"})
        );
    }
}
