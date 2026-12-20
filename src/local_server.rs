//! Opening the signed-in shared-session dashboard on explicit request.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::{
    ffi::OsString,
    fs::OpenOptions,
    time::{Duration, Instant},
};

use crate::session_client::{self, ClientError, SharedSession};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const RECORD_FILE: &str = "local-server.json";
const RECORD_LIMIT: u64 = 4096;
#[cfg(unix)]
const HEALTH_WAIT: Duration = Duration::from_secs(5);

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

/// Opens the standalone project board. It has no session credential and only binds loopback.
pub fn open_local_dashboard(root: &Path) -> Result<Value, ClientError> {
    let url = crate::local_board::open_in_background(root)
        .map_err(|_| ClientError::local("could not start the local dashboard"))?;
    let opened = session_client::open_browser(&url);
    Ok(json!({
        "dashboard_opened": opened,
        "url": url,
        "local": true,
        "hint": if opened { "The local project dashboard is open." } else { "Open the local dashboard URL in a browser." }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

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
