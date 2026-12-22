use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ureq::http::{HeaderValue, Method, Request, Uri, uri::Authority};

use crate::config::{self, WorkflowMode};
use crate::contracts;
use crate::session_store::{Credentials, Invitation, Reservation, SessionPlan, SessionView};

const REQUEST_LIMIT: usize = 256 * 1024;
const RESPONSE_LIMIT: u64 = 1024 * 1024;
const BINDING_LIMIT: u64 = 4096;

#[derive(Debug)]
pub struct ClientError {
    status: Option<u16>,
    message: String,
}

impl ClientError {
    pub(crate) fn local(message: &str) -> Self {
        Self {
            status: None,
            message: message.into(),
        }
    }

    pub fn status(&self) -> Option<u16> {
        self.status
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ClientError {}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    server: String,
    name: String,
    token: String,
    repository: String,
    /// Old bindings stored the contract hashes; they are ignored and never written.
    #[serde(default, skip_serializing)]
    #[allow(dead_code)]
    hashes: Option<serde::de::IgnoredAny>,
}

/// Outcome of a plan check or push as the server reports it.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PlanReport {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub released: Vec<String>,
    pub warnings: PlanWarnings,
    /// Only a push reports the new revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_revision: Option<u64>,
}

/// A plan push captured once: what was checked is what gets pushed.
#[derive(Debug, Clone)]
pub struct PlanProposal {
    pub plan: SessionPlan,
    pub base_revision: u64,
    pub release_claims: bool,
    pub report: PlanReport,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PlanWarnings {
    pub critical_path_before: usize,
    pub critical_path_after: usize,
    pub tasks_without_files: Vec<String>,
}

/// Server answer to a progress report: the task's derived progress.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProgressReport {
    pub task: String,
    pub subtasks: Vec<String>,
    pub subtasks_done: Vec<u32>,
    pub progress_percent: Option<u8>,
    pub progress_kind: Option<String>,
    pub progress_note: Option<String>,
}

#[derive(Deserialize)]
struct LiveState {
    plan_revision: u64,
}

struct Repository {
    worktree: PathBuf,
    common_dir: PathBuf,
}

pub struct SharedSession {
    repository: Repository,
    binding: Binding,
}

impl SharedSession {
    /// Whether this checkout has a session link file. Nothing is read and no permission is
    /// checked, so a damaged or exposed link still counts.
    pub fn is_linked(root: &Path) -> bool {
        let Ok(Some(repository)) = Repository::find(root) else {
            return false;
        };
        let Ok(Some(path)) = repository.binding_path() else {
            return false;
        };
        fs::symlink_metadata(path).map_or_else(
            |error| {
                !matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                )
            },
            |_| true,
        )
    }

    pub fn load(root: &Path) -> Result<Option<Self>, ClientError> {
        let Some(repository) = Repository::find(root)? else {
            return Ok(None);
        };
        let Some(path) = repository.binding_path()? else {
            return Ok(None);
        };
        let Some(binding) = read_binding(&path)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            repository,
            binding,
        }))
    }

    pub fn create(
        root: &Path,
        server: &str,
        name: &str,
        owner: &str,
        admin_token: &str,
    ) -> Result<Invitation, ClientError> {
        let (path, mut binding, plan) = prepare(root, server, name)?;
        validate_secret(admin_token)?;
        let response = request(
            &binding.server,
            Method::POST,
            "/api/v1/sessions",
            Some(admin_token),
            Some(json!({ "name": name, "owner": owner, "plan": plan })),
            201,
        )?;
        let mut credentials: Credentials = decode(&response)?;
        let invitation = credentials.invitation.take().ok_or_else(invalid_response)?;
        validate_secret(&invitation.key).map_err(|_| invalid_response())?;
        binding.token = credentials.token;
        save_binding(&path, &binding)?;
        Ok(invitation)
    }

    pub fn join(
        root: &Path,
        server: &str,
        name: &str,
        owner: &str,
        invitation: &str,
    ) -> Result<(), ClientError> {
        let (path, mut binding, plan) = prepare(root, server, name)?;
        validate_secret(invitation)?;
        let response = request(
            &binding.server,
            Method::POST,
            &binding.route("/join"),
            None,
            Some(json!({
                "invitation": invitation,
                "owner": owner,
                "repository": binding.repository,
                "hashes": plan.hashes
            })),
            201,
        )?;
        let credentials: Credentials = decode(&response)?;
        binding.token = credentials.token;
        save_binding(&path, &binding)
    }

    pub fn leave(root: &Path) -> Result<bool, ClientError> {
        let repository = Repository::find(root)?.ok_or_else(no_repo)?;
        let Some(path) = repository.binding_path()? else {
            return Ok(false);
        };
        match fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(storage_error()),
        }
    }

    /// Returns `(server, session name, member credential)` from the private
    /// binding without checking the contract version, for terminal display only.
    pub fn credentials(root: &Path) -> Result<Option<(String, String, String)>, ClientError> {
        let Some(repository) = Repository::find(root)? else {
            return Ok(None);
        };
        let Some(path) = repository.binding_path()? else {
            return Ok(None);
        };
        Ok(read_binding(&path)?.map(|b| (b.server, b.name, b.token)))
    }

    /// Mints a single-use sign-in ticket for the linked session and returns the dashboard URL
    /// that carries it in the fragment. The member credential never appears in the URL.
    pub fn dashboard_url(root: &Path) -> Result<String, ClientError> {
        let Some((server, name, token)) = Self::credentials(root)? else {
            return Err(ClientError::local("no shared session is linked"));
        };
        let body = request(
            &server,
            Method::POST,
            "/api/v1/dashboard/ticket",
            Some(&token),
            Some(json!({ "session": name })),
            200,
        )?;
        let ticket: Ticket = decode(&body)?;
        validate_secret(&ticket.ticket).map_err(|_| invalid_response())?;
        Ok(format!("{server}/#ticket={}", ticket.ticket))
    }

    pub fn name(&self) -> &str {
        &self.binding.name
    }

    pub fn server(&self) -> &str {
        &self.binding.server
    }

    pub fn view(&self) -> Result<SessionView, ClientError> {
        let body = request(
            &self.binding.server,
            Method::GET,
            &self.binding.route(""),
            Some(&self.binding.token),
            None,
            200,
        )?;
        let view: SessionView = decode(&body)?;
        if view.repository != self.binding.repository {
            return Err(ClientError::local(
                "the server returned a different repository",
            ));
        }
        Ok(view)
    }

    /// The live plan revision; the member view does not carry it, the dashboard state does.
    pub fn plan_revision(&self) -> Result<u64, ClientError> {
        let cookie = format!("hc_dash={}:{}", self.binding.name, self.binding.token);
        let body = send(
            &self.binding.server,
            Method::GET,
            "/api/v1/dashboard/state",
            Some(&self.binding.token),
            Some(&cookie),
            None,
            200,
        )?;
        Ok(decode::<LiveState>(&body)?.plan_revision)
    }

    /// Explains a checkout that differs from the live plan; `None` when they match.
    pub fn checkout_notice(&self, view: &SessionView) -> Option<String> {
        let local = self.repository.plan().ok()?;
        (local.hashes != view.hashes).then(|| self.mismatch_message())
    }

    fn mismatch_message(&self) -> String {
        let revision = self
            .plan_revision()
            .map_or_else(|_| "unknown".into(), |r| r.to_string());
        format!(
            "your checkout differs from the live plan (revision {revision}); run `hypercoop session plan check` or pull the matching contracts"
        )
    }

    /// Fails when the local contracts differ from the live plan; returns the view otherwise.
    fn guard(&self) -> Result<SessionView, ClientError> {
        let view = self.view()?;
        if self.repository.plan()?.hashes != view.hashes {
            return Err(ClientError::local(&self.mismatch_message()));
        }
        Ok(view)
    }

    pub fn plan_check(&self, release_claims: bool) -> Result<PlanReport, ClientError> {
        let plan = self.repository.plan()?;
        let body = self.post(
            "/plan-check",
            json!({ "plan": plan, "release_claims": release_claims }),
            200,
        )?;
        decode(&body)
    }

    /// Captures the plan and the live revision once and checks that exact plan, so a human can
    /// approve what `push_proposal` will send.
    pub fn prepare_plan_push(&self, release_claims: bool) -> Result<PlanProposal, ClientError> {
        let plan = self.repository.plan()?;
        let base_revision = self.plan_revision()?;
        let body = self.post(
            "/plan-check",
            json!({ "plan": plan, "release_claims": release_claims }),
            200,
        )?;
        Ok(PlanProposal {
            plan,
            base_revision,
            release_claims,
            report: decode(&body)?,
        })
    }

    /// Pushes exactly the prepared plan on the prepared base revision; a changed live revision
    /// is refused by the server (409).
    pub fn push_proposal(&self, proposal: &PlanProposal) -> Result<PlanReport, ClientError> {
        let body = self.post(
            "/plan",
            json!({ "plan": proposal.plan, "release_claims": proposal.release_claims, "base_revision": proposal.base_revision }),
            200,
        )?;
        decode(&body)
    }

    pub fn plan_push(&self, release_claims: bool) -> Result<PlanReport, ClientError> {
        self.push_proposal(&self.prepare_plan_push(release_claims)?)
    }

    /// Reports progress on a task the caller holds, using the live claim ID.
    pub fn report_progress(
        &self,
        task_id: &str,
        subtasks_done: Option<Vec<u32>>,
        percent: Option<u8>,
        note: Option<&str>,
    ) -> Result<ProgressReport, ClientError> {
        let view = self.guard()?;
        let claim = view
            .reservations
            .iter()
            .find(|r| r.task_id == task_id && r.member_id == view.member_id)
            .ok_or_else(|| ClientError::local("you hold no active claim on that task"))?;
        let mut body = json!({ "task": task_id, "claim": claim.id });
        if let Some(done) = subtasks_done {
            body["subtasks_done"] = json!(done);
        }
        if let Some(percent) = percent {
            body["percent"] = json!(percent);
        }
        if let Some(note) = note {
            body["note"] = json!(note);
        }
        decode(&self.post("/progress", body, 200)?)
    }

    pub fn claim(&self, task_id: &str, client: Option<&str>) -> Result<Reservation, ClientError> {
        self.guard()?;
        let mut body = json!({ "task_id": task_id });
        if let Some(client) = client {
            body["client"] = json!(client);
        }
        let body = self.post("/claim", body, 200)?;
        decode(&body)
    }

    pub fn release(&self, task_id: &str, reservation_id: &str) -> Result<(), ClientError> {
        self.guard()?;
        self.post(
            "/release",
            json!({ "task_id": task_id, "reservation_id": reservation_id }),
            204,
        )?;
        Ok(())
    }

    pub fn complete(
        &self,
        task_id: &str,
        commit: &str,
        integration_ref: &str,
    ) -> Result<(), ClientError> {
        self.guard()?;
        let commit = self.repository.integrated_commit(commit, integration_ref)?;
        self.post(
            "/complete",
            json!({ "task_id": task_id, "commit": commit }),
            204,
        )?;
        Ok(())
    }

    pub fn rotate_invitation(&self) -> Result<Invitation, ClientError> {
        let body = self.post("/rotate-invitation", json!({}), 200)?;
        let invitation: Invitation = decode(&body)?;
        validate_secret(&invitation.key).map_err(|_| invalid_response())?;
        Ok(invitation)
    }

    pub fn revoke(&self, member_id: &str) -> Result<(), ClientError> {
        self.post("/revoke", json!({ "member_id": member_id }), 204)?;
        Ok(())
    }

    fn post(&self, route: &str, body: Value, status: u16) -> Result<Vec<u8>, ClientError> {
        request(
            &self.binding.server,
            Method::POST,
            &self.binding.route(route),
            Some(&self.binding.token),
            Some(body),
            status,
        )
    }
}

fn prepare(
    root: &Path,
    server: &str,
    name: &str,
) -> Result<(PathBuf, Binding, SessionPlan), ClientError> {
    let server = server_origin(server)?;
    validate_name(name)?;
    let repository = Repository::find(root)?.ok_or_else(no_repo)?;
    let plan = repository.plan()?;
    let path = repository.binding_path()?.ok_or_else(storage_error)?;
    if read_binding(&path)?.is_some() {
        return Err(ClientError::local(
            "this clone already has a session; leave it before connecting to another",
        ));
    }
    let directory = path.parent().ok_or_else(storage_error)?;
    create_private_directory(directory)?;
    let binding = Binding {
        server,
        name: name.into(),
        token: String::new(),
        repository: plan.repository.clone(),
        hashes: None,
    };
    Ok((path, binding, plan))
}

impl Binding {
    fn route(&self, suffix: &str) -> String {
        format!("/api/v1/sessions/{}{suffix}", self.name)
    }
}

impl Repository {
    fn find(root: &Path) -> Result<Option<Self>, ClientError> {
        let output = match git(root, &["rev-parse", "--show-toplevel"]) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result.map_err(|_| no_repo())?,
        };
        if !output.status.success()
            && (output.stderr.starts_with(b"fatal: not a git repository")
                || output
                    .stderr
                    .starts_with(b"fatal: this operation must be run in a work tree"))
        {
            return Ok(None);
        }
        let worktree = git_path(output)?;
        let common_dir = git_path(
            git(
                &worktree,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )
            .map_err(|_| no_repo())?,
        )?;
        Ok(Some(Self {
            worktree,
            common_dir,
        }))
    }

    fn plan(&self) -> Result<SessionPlan, ClientError> {
        let config = config::load(&self.worktree).map_err(|_| {
            ClientError::local("could not read the repository workflow configuration")
        })?;
        if config.mode != WorkflowMode::Auto {
            return Err(ClientError::local(
                "shared sessions require the repository to use auto mode",
            ));
        }
        let inspection = contracts::inspect_project(&self.worktree);
        let hashes = inspection.hashes.ok_or_else(|| {
            ClientError::local("the repository must have valid Hypercoop contracts")
        })?;
        let remote = git(&self.worktree, &["remote", "get-url", "origin"])
            .ok()
            .filter(|output| output.status.success())
            .ok_or_else(invalid_origin)?;
        let raw = std::str::from_utf8(&remote.stdout).map_err(|_| invalid_origin())?;
        let accepted: std::collections::BTreeSet<&String> = inspection
            .tasks
            .iter()
            .flat_map(|task| task.acceptance.iter())
            .collect();
        let criteria = contracts::load_criteria(&self.worktree)
            .unwrap_or_default()
            .into_iter()
            .filter(|(id, text)| accepted.contains(id) && text.len() <= 4096)
            .collect();
        Ok(SessionPlan {
            repository: repository_identity(raw.trim_end_matches(['\r', '\n']))?,
            hashes,
            tasks: inspection.tasks.into_iter().map(Into::into).collect(),
            criteria,
        })
    }

    fn binding_path(&self) -> Result<Option<PathBuf>, ClientError> {
        let Some(config) = config_root()? else {
            return Ok(None);
        };
        let directory = resolved_path(&config.join("hypercoop/sessions"))?;
        if directory.starts_with(&self.worktree)
            || self
                .common_dir
                .parent()
                .is_some_and(|parent| directory.starts_with(parent))
        {
            return Err(ClientError::local(
                "session credentials must be stored outside the repository",
            ));
        }
        let key = Sha256::digest(self.common_dir.as_os_str().as_encoded_bytes());
        let name = key
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Ok(Some(directory.join(format!("{name}.json"))))
    }

    fn integrated_commit(
        &self,
        commit: &str,
        integration_ref: &str,
    ) -> Result<String, ClientError> {
        if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ClientError::local("expected a full Git commit hash"));
        }
        let commit = commit.to_ascii_lowercase();
        if !integration_ref.starts_with("refs/heads/")
            && !integration_ref.starts_with("refs/remotes/")
        {
            return Err(ClientError::local(
                "the integration ref must be a full local or remote-tracking branch ref",
            ));
        }
        let ref_valid = git(&self.worktree, &["check-ref-format", integration_ref])
            .is_ok_and(|output| output.status.success());
        if !ref_valid {
            return Err(ClientError::local("invalid integration branch ref"));
        }
        let is_commit = git(&self.worktree, &["cat-file", "-t", &commit])
            .is_ok_and(|output| output.status.success() && output.stdout == b"commit\n");
        let integrated = is_commit
            && git(
                &self.worktree,
                &["merge-base", "--is-ancestor", &commit, integration_ref],
            )
            .is_ok_and(|output| output.status.success());
        if !integrated {
            return Err(ClientError::local(
                "the commit is not on the designated integration branch",
            ));
        }
        Ok(commit)
    }
}

fn config_root() -> Result<Option<PathBuf>, ClientError> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|p| PathBuf::from(p).join(".config"))
        });
    match config {
        Some(config) if !config.is_absolute() => Err(storage_error()),
        config => Ok(config),
    }
}

/// `<config>/hypercoop`, the home of the default secret files and the trusted-server list.
fn hypercoop_dir() -> Result<PathBuf, ClientError> {
    Ok(config_root()?.ok_or_else(storage_error)?.join("hypercoop"))
}

fn git(root: &Path, args: &[&str]) -> io::Result<Output> {
    Command::new("git")
        .current_dir(root)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .args(args)
        .output()
}

fn git_path(output: Output) -> Result<PathBuf, ClientError> {
    if !output.status.success() {
        return Err(no_repo());
    }
    let raw = output.stdout.strip_suffix(b"\n").ok_or_else(no_repo)?;
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(raw))
    };
    #[cfg(not(unix))]
    let path = Path::new(
        std::str::from_utf8(raw)
            .map_err(|_| no_repo())?
            .trim_end_matches('\r'),
    );
    fs::canonicalize(path).map_err(|_| no_repo())
}

fn repository_identity(raw: &str) -> Result<String, ClientError> {
    if raw
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '?' | '#'))
    {
        return Err(invalid_origin());
    }
    let (host, path) = if raw.contains("://") {
        let uri: Uri = raw.parse().map_err(|_| invalid_origin())?;
        let default_port = match uri.scheme_str() {
            Some("http") => 80,
            Some("https") => 443,
            Some("ssh") => 22,
            Some("git") => 9418,
            _ => return Err(invalid_origin()),
        };
        let authority = uri.authority().ok_or_else(invalid_origin)?;
        let host = authority.host().to_ascii_lowercase();
        let host = match authority.port() {
            Some(port) if port.as_u16() != default_port => format!("{host}:{port}"),
            _ => host,
        };
        (host, uri.path().trim_start_matches('/').to_owned())
    } else {
        let (host, path) = raw.split_once(':').ok_or_else(invalid_origin)?;
        let host = host.rsplit('@').next().ok_or_else(invalid_origin)?;
        let authority: Authority = host.parse().map_err(|_| invalid_origin())?;
        (
            authority.host().to_ascii_lowercase(),
            path.trim_start_matches('/').to_owned(),
        )
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return Err(invalid_origin());
    }
    Ok(format!("{host}/{path}"))
}

fn resolved_path(path: &Path) -> Result<PathBuf, ClientError> {
    match fs::canonicalize(path) {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let name = path.file_name().ok_or_else(storage_error)?;
            let parent = path.parent().ok_or_else(storage_error)?;
            Ok(resolved_path(parent)?.join(name))
        }
        Err(_) => Err(storage_error()),
    }
}

fn create_private_directory(directory: &Path) -> Result<(), ClientError> {
    let parent = directory.parent().ok_or_else(storage_error)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(parent)
        .map_err(|_| storage_error())?;
    builder.recursive(false);
    match builder.create(directory) {
        Ok(()) =>
        {
            #[cfg(windows)]
            if let Err(error) = windows::restrict_directory(directory) {
                let _ = fs::remove_dir(directory);
                return Err(error);
            }
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(storage_error()),
    }
    check_directory(directory)?;
    Ok(())
}

fn check_directory(path: &Path) -> Result<bool, ClientError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(storage_error()),
    };
    if !metadata.is_dir() || !private(path, &metadata) {
        return Err(ClientError::local(&format!(
            "{} must be a directory only you can access ({PRIVATE_HINT})",
            path.display()
        )));
    }
    Ok(true)
}

#[cfg(unix)]
const PRIVATE_HINT: &str = "chmod 700";
#[cfg(windows)]
const PRIVATE_HINT: &str = "owner only, no Everyone, Users, or Authenticated Users access";

#[cfg(unix)]
fn private(_: &Path, metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o077 == 0
}

/// Windows: not a reparse point, and the ACL check on the path passes; any error refuses.
#[cfg(windows)]
fn private(path: &Path, metadata: &fs::Metadata) -> bool {
    !windows::is_reparse_point(metadata) && windows::check_private(path).is_ok()
}

// Platforms other than Unix and Windows are not supported; there is no fail-open fallback.
#[cfg(not(any(unix, windows)))]
fn private(_: &Path, _: &fs::Metadata) -> bool {
    false
}

fn read_binding(path: &Path) -> Result<Option<Binding>, ClientError> {
    let directory = path.parent().ok_or_else(storage_error)?;
    if !check_directory(directory)? {
        return Ok(None);
    }
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(storage_error()),
    };
    if !metadata.is_file() || !private(path, &metadata) || metadata.len() > BINDING_LIMIT {
        return Err(ClientError::local(
            "the session credential file must be a private regular file",
        ));
    }
    let file = File::open(path).map_err(|_| storage_error())?;
    let mut bytes = Vec::new();
    file.take(BINDING_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| storage_error())?;
    if bytes.len() as u64 > BINDING_LIMIT {
        return Err(storage_error());
    }
    let binding: Binding = serde_json::from_slice(&bytes).map_err(|_| storage_error())?;
    validate_secret(&binding.token)?;
    validate_name(&binding.name)?;
    if server_origin(&binding.server)? != binding.server {
        return Err(storage_error());
    }
    Ok(Some(binding))
}

fn save_binding(path: &Path, binding: &Binding) -> Result<(), ClientError> {
    validate_secret(&binding.token).map_err(|_| invalid_response())?;
    let directory = path.parent().ok_or_else(storage_error)?;
    if !check_directory(directory)? {
        return Err(storage_error());
    }
    let temporary = tempfile::NamedTempFile::new_in(directory).map_err(|_| storage_error())?;
    serde_json::to_writer(temporary.as_file(), binding).map_err(|_| storage_error())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|_| storage_error())?;
    temporary
        .persist_noclobber(path)
        .map_err(|_| storage_error())?;
    Ok(())
}

#[derive(Deserialize)]
struct Ticket {
    ticket: String,
}

const SECRET_FILE_LIMIT: u64 = 4096;
const TRUSTED_LIMIT: u64 = 64 * 1024;

/// Opens `url` with the first launcher that works: `HYPERCOOP_BROWSER` alone when set, else
/// `wslview`, `explorer.exe` (only under WSL), `xdg-open`, `open`. Each launcher is spawned with
/// null stdio and watched for up to 3 s: still running or exit 0 is success (exit 1 too for
/// `explorer.exe`), any other exit moves on. The URL is one argument and no shell is involved.
pub fn open_browser(url: &str) -> bool {
    let launchers: Vec<std::ffi::OsString> = match std::env::var_os("HYPERCOOP_BROWSER") {
        Some(program) if !program.is_empty() => vec![program],
        #[cfg(windows)]
        _ => return windows::open_browser(url),
        #[cfg(not(windows))]
        _ => {
            let wsl = fs::read_to_string("/proc/version")
                .is_ok_and(|v| v.to_ascii_lowercase().contains("microsoft"));
            ["wslview", "explorer.exe", "xdg-open", "open"]
                .into_iter()
                .filter(|p| wsl || *p != "explorer.exe")
                .map(Into::into)
                .collect()
        }
    };
    launchers.iter().any(|program| launch(program, &[], url))
}

fn launch(program: &std::ffi::OsStr, before: &[&str], url: &str) -> bool {
    use std::process::Stdio;
    let Ok(mut child) = Command::new(program)
        .args(before)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let explorer = Path::new(program)
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"));
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success() || (explorer && status.code() == Some(1)),
            Ok(None) if std::time::Instant::now() >= deadline => return true,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return false,
        }
    }
}

/// Opens the dashboard link; when no launcher works writes it to `/dev/tty` if that opens, else
/// to standard error. Returns whether a browser was opened. Never fails the caller.
pub fn open_or_print(url: &str) -> bool {
    if open_browser(url) {
        return true;
    }
    let line = format!("Open the dashboard: {url}\n");
    // Windows has no terminal device: the link goes to standard error.
    let wrote = cfg!(unix)
        && fs::OpenOptions::new()
            .write(true)
            .open("/dev/tty")
            .and_then(|mut tty| io::Write::write_all(&mut tty, line.as_bytes()))
            .is_ok();
    if !wrote {
        eprint!("{line}");
    }
    false
}

/// Default secret file `<config>/hypercoop/<name>`; `None` when no config directory is known.
pub fn default_secret_path(name: &str) -> Option<PathBuf> {
    hypercoop_dir().ok().map(|dir| dir.join(name))
}

/// Reads the secret in `path` for use against `server`. `Ok(None)` means the file does not
/// exist. Any failed file check, malformed content, or an origin the human has not trusted
/// is an error; the secret is never returned for an untrusted origin.
pub fn load_secret_file(server: &str, path: &Path) -> Result<Option<String>, ClientError> {
    match check_secret_file(server, path)? {
        SecretFile::Missing => Ok(None),
        SecretFile::Ready(secret) => Ok(Some(secret)),
        SecretFile::NeedsTrust(origin) => Err(untrusted(&origin)),
    }
}

/// Outcome of reading a secret file for a server.
pub enum SecretFile {
    Missing,
    Ready(String),
    /// The file passed every check, but its server is a normalized ASCII HTTPS origin that
    /// is not yet trusted. Only the human may trust it; the secret is not returned.
    NeedsTrust(String),
}

/// Like [`load_secret_file`], but separates an untrusted HTTPS origin the human could still
/// approve from every other failure. A corrupt `trusted-servers` file is an error.
pub fn check_secret_file(server: &str, path: &Path) -> Result<SecretFile, ClientError> {
    let origin = server_origin(server)?;
    let Some(text) = read_private_file(path, SECRET_FILE_LIMIT)? else {
        return Ok(SecretFile::Missing);
    };
    let secret = text.strip_suffix('\n').unwrap_or(&text);
    let secret = secret.strip_suffix('\r').unwrap_or(secret);
    validate_secret(secret)?;
    if is_trusted(&origin)? {
        return Ok(SecretFile::Ready(secret.to_owned()));
    }
    if origin.starts_with("https://") && origin.is_ascii() {
        return Ok(SecretFile::NeedsTrust(origin));
    }
    Err(untrusted(&origin))
}

#[cfg(unix)]
fn read_private_file(path: &Path, limit: u64) -> Result<Option<String>, ClientError> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    // O_NONBLOCK keeps a FIFO from blocking the open; fstat then rejects it.
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            return Err(ClientError::local(
                "the file could not be opened (symbolic links are refused)",
            ));
        }
    };
    let metadata = file.metadata().map_err(|_| storage_error())?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
        || metadata.len() > limit
    {
        return Err(ClientError::local(
            "the file must be a regular file owned by you, readable only by you (mode 600), and small",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| storage_error())?;
    if bytes.len() as u64 > limit {
        return Err(storage_error());
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| ClientError::local("the file is not valid UTF-8 text"))
}

#[cfg(windows)]
fn read_private_file(path: &Path, limit: u64) -> Result<Option<String>, ClientError> {
    use std::os::windows::fs::OpenOptionsExt;
    let path = std::path::absolute(path).map_err(|_| storage_error())?;
    // FILE_FLAG_OPEN_REPARSE_POINT: a link is opened itself, then refused below.
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(0x0020_0000)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            return Err(ClientError::local(
                "the file could not be opened (links are refused)",
            ));
        }
    };
    let metadata = file.metadata().map_err(|_| storage_error())?;
    if windows::is_reparse_point(&metadata)
        || !metadata.is_file()
        || metadata.len() > limit
        || windows::check_private(&path).is_err()
    {
        return Err(ClientError::local(
            "the file must be a regular file owned by you, accessible only by you (no Everyone, Users, or Authenticated Users access), and small",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| storage_error())?;
    if bytes.len() as u64 > limit {
        return Err(storage_error());
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| ClientError::local("the file is not valid UTF-8 text"))
}

#[cfg(not(any(unix, windows)))]
fn read_private_file(_: &Path, _: u64) -> Result<Option<String>, ClientError> {
    Err(ClientError::local(
        "secret files are not supported on this platform",
    ))
}

fn loopback_literal(origin: &str) -> bool {
    let host = origin.split_once("://").map_or("", |(_, rest)| rest);
    let host = match host.rfind(':') {
        Some(i) if !host.ends_with(']') => &host[..i],
        _ => host,
    };
    matches!(host, "127.0.0.1" | "[::1]" | "localhost")
}

fn trusted_servers_path() -> Result<PathBuf, ClientError> {
    Ok(hypercoop_dir()?.join("trusted-servers"))
}

/// Returns the raw text and parsed origins of `trusted-servers`; a bad line rejects the file.
fn read_trusted() -> Result<(String, Vec<String>), ClientError> {
    let Some(text) = read_private_file(&trusted_servers_path()?, TRUSTED_LIMIT)? else {
        return Ok((String::new(), Vec::new()));
    };
    let mut origins = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !line.starts_with("https://") || server_origin(line).ok().as_deref() != Some(line) {
            return Err(ClientError::local(
                "the trusted-servers file has a malformed line; fix or remove it",
            ));
        }
        origins.push(line.to_owned());
    }
    Ok((text, origins))
}

fn is_trusted(origin: &str) -> Result<bool, ClientError> {
    if loopback_literal(origin) {
        return Ok(true);
    }
    if !origin.starts_with("https://") {
        return Ok(false);
    }
    let origins = read_trusted().map_err(|error| {
        ClientError::local(&format!(
            "{error}; {origin} cannot be checked until then, after which the human can run `hypercoop session trust {origin}`"
        ))
    })?;
    Ok(origins.1.iter().any(|o| o == origin))
}

fn untrusted(origin: &str) -> ClientError {
    ClientError::local(&format!(
        "{origin} is not a trusted server for secret files; ask the human to run `hypercoop session trust {origin}`"
    ))
}

/// Adds the normalized HTTPS origin to `<config>/hypercoop/trusted-servers` and returns it.
pub fn trust_server(raw: &str) -> Result<String, ClientError> {
    let origin = server_origin(raw)?;
    if !origin.starts_with("https://") {
        return Err(ClientError::local(
            "only HTTPS origins can be trusted; loopback origins are always trusted",
        ));
    }
    let directory = hypercoop_dir()?;
    create_private_directory(&directory)?;
    let (mut text, origins) = read_trusted()?;
    if !origins.contains(&origin) {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&origin);
        text.push('\n');
        write_private_file(&directory, "trusted-servers", &text)?;
    }
    Ok(origin)
}

/// `<config>/hypercoop`, created private (0700) when missing and checked when present.
pub(crate) fn private_config_dir() -> Result<PathBuf, ClientError> {
    let directory = hypercoop_dir()?;
    create_private_directory(&directory)?;
    Ok(directory)
}

/// Writes `<config>/hypercoop/<name>` through a fresh 0600 temporary file renamed over the
/// target, so a planted symlink is replaced, not followed.
pub(crate) fn write_private_config_file(name: &str, text: &str) -> Result<PathBuf, ClientError> {
    write_private_file(&private_config_dir()?, name, text)
}

/// Reads `<config>/hypercoop/<name>` when it is a private regular file of at most `limit` bytes;
/// `Ok(None)` when it does not exist.
pub(crate) fn read_private_config_file(
    name: &str,
    limit: u64,
) -> Result<Option<String>, ClientError> {
    read_private_file(&hypercoop_dir()?.join(name), limit)
}

/// Whether the server answers `GET /api/health` with 200 within two seconds.
pub fn server_healthy(server: &str) -> bool {
    let config = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(2)))
        .build();
    ureq::Agent::new_with_config(config)
        .get(format!("{server}/api/health"))
        .call()
        .is_ok_and(|response| response.status().as_u16() == 200)
}

/// Writes the invitation to `<config>/hypercoop/last-invitation` through a fresh 0600 temporary
/// file renamed over the target, so a planted symlink is replaced, not followed.
pub fn write_invitation(
    server: &str,
    name: &str,
    invitation: &Invitation,
) -> Result<PathBuf, ClientError> {
    let directory = hypercoop_dir()?;
    create_private_directory(&directory)?;
    let text = format!(
        "server: {server}\nname: {name}\nkey: {}\nexpires: {}\n",
        invitation.key, invitation.expires_at
    );
    write_private_file(&directory, "last-invitation", &text)
}

fn write_private_file(directory: &Path, name: &str, text: &str) -> Result<PathBuf, ClientError> {
    // NamedTempFile creates with O_EXCL and mode 0600.
    let temporary = tempfile::NamedTempFile::new_in(directory).map_err(|_| storage_error())?;
    io::Write::write_all(&mut temporary.as_file(), text.as_bytes())
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|_| storage_error())?;
    let path = directory.join(name);
    temporary.persist(&path).map_err(|_| storage_error())?;
    Ok(path)
}

fn request(
    server: &str,
    method: Method,
    route: &str,
    token: Option<&str>,
    body: Option<Value>,
    expected: u16,
) -> Result<Vec<u8>, ClientError> {
    send(server, method, route, token, None, body, expected)
}

fn send(
    server: &str,
    method: Method,
    route: &str,
    token: Option<&str>,
    cookie: Option<&str>,
    body: Option<Value>,
    expected: u16,
) -> Result<Vec<u8>, ClientError> {
    exchange(server, method, route, token, cookie, &[], body, expected).map(|(bytes, _)| bytes)
}

/// Like `send`, with extra headers (all sensitive) and the response `Set-Cookie`, if any.
#[allow(clippy::too_many_arguments)]
fn exchange(
    server: &str,
    method: Method,
    route: &str,
    token: Option<&str>,
    cookie: Option<&str>,
    headers: &[(&str, &str)],
    body: Option<Value>,
    expected: u16,
) -> Result<(Vec<u8>, Option<String>), ClientError> {
    let config = ureq::Agent::config_builder()
        .max_redirects(0)
        .max_response_header_size(16 * 1024)
        .http_status_as_error(false)
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(15)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut request = Request::builder()
        .method(method)
        .uri(format!("{server}{route}"))
        .header("Accept", "application/json");
    if let Some(token) = token {
        let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| ClientError::local("invalid session key format"))?;
        value.set_sensitive(true);
        request = request.header("Authorization", value);
    }
    if let Some(cookie) = cookie {
        let mut value = HeaderValue::from_str(cookie)
            .map_err(|_| ClientError::local("invalid session key format"))?;
        value.set_sensitive(true);
        request = request.header("Cookie", value);
    }
    for (name, value) in headers {
        let mut value = HeaderValue::from_str(value)
            .map_err(|_| ClientError::local("invalid session key format"))?;
        value.set_sensitive(true);
        request = request.header(*name, value);
    }
    let mut bytes = Vec::new();
    if let Some(body) = body {
        request = request.header("Content-Type", "application/json");
        bytes = serde_json::to_vec(&body)
            .map_err(|_| ClientError::local("could not encode the session request"))?;
        if bytes.len() > REQUEST_LIMIT {
            return Err(ClientError::local("session request exceeds the size limit"));
        }
    }
    let request = request.body(bytes).map_err(|_| invalid_server())?;
    let mut response = agent.run(request).map_err(|_| {
        ClientError::local(
            "could not reach the shared session server; no local operation was performed",
        )
    })?;
    let status = response.status().as_u16();
    let set_cookie = response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let plan_route = ["/plan-check", "/plan", "/progress"]
        .iter()
        .any(|suffix| route.ends_with(suffix))
        || route.starts_with("/api/v1/admin/");
    if status != expected && !(status == 409 && route.ends_with("/claim")) && !plan_route {
        return Err(http_error(status, None));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(RESPONSE_LIMIT)
        .read_to_vec();
    if status != expected {
        let details = bytes.ok().and_then(|body| {
            if plan_route {
                server_message(&body, token)
            } else {
                claim_conflict(&body, token)
            }
        });
        return Err(http_error(status, details));
    }
    bytes
        .map(|bytes| (bytes, set_cookie))
        .map_err(|_| invalid_response())
}

/// The server's error text for plan and progress calls. It carries only validated task IDs and
/// numbers, but is still dropped when it is long, has control characters, or echoes the token.
fn server_message(body: &[u8], token: Option<&str>) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let message = value.get("error")?.as_str()?;
    (!message.is_empty()
        && message.len() <= 512
        && !message.chars().any(char::is_control)
        && !token.is_some_and(|token| message.contains(token)))
    .then(|| message.to_owned())
}

fn claim_conflict(body: &[u8], token: Option<&str>) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let message = value.get("error")?.as_str()?;
    let (task, owner) = message
        .strip_prefix("task ")?
        .split_once(" is claimed by ")?;
    if !crate::specs::numbered_id(task, "T")
        || owner.is_empty()
        || owner.len() > 64
        || owner.chars().any(char::is_control)
        || token.is_some_and(|token| message.contains(token))
    {
        return None;
    }
    Some(message.into())
}

fn http_error(status: u16, details: Option<String>) -> ClientError {
    let message = details.unwrap_or_else(|| {
        match status {
            301..=308 => "the session server redirected the request",
            400 => "the session server rejected the request",
            401 => "the session credentials were rejected or expired",
            403 => "the operation requires a different session role",
            404 => "the session resource was not found",
            409 => "the request conflicts with the session state, repository or contract version",
            429 => "the session server is limiting requests; retry later",
            _ => "the session server returned an unexpected status",
        }
        .into()
    });
    ClientError {
        status: Some(status),
        message,
    }
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, ClientError> {
    serde_json::from_slice(bytes).map_err(|_| invalid_response())
}

pub fn server_origin(raw: &str) -> Result<String, ClientError> {
    if raw.len() > 512 || raw.contains(['#', '?']) {
        return Err(invalid_server());
    }
    let uri: Uri = raw.parse().map_err(|_| invalid_server())?;
    let authority = uri.authority().ok_or_else(invalid_server)?;
    if authority.as_str().contains('@')
        || authority.host().is_empty()
        || !matches!(uri.path(), "" | "/")
    {
        return Err(invalid_server());
    }
    let host = authority.host().to_ascii_lowercase();
    let loopback = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    let scheme = match uri.scheme_str() {
        Some("https") => "https",
        Some("http") if loopback => "http",
        _ => return Err(invalid_server()),
    };
    let port = match (scheme, authority.port_u16()) {
        (_, None) | ("https", Some(443)) | ("http", Some(80)) => String::new(),
        (_, Some(port)) => format!(":{port}"),
    };
    Ok(format!("{scheme}://{host}{port}"))
}

pub fn validate_name(name: &str) -> Result<(), ClientError> {
    if name.is_empty()
        || name.len() > 48
        || name.split('-').any(|part| {
            part.is_empty()
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return Err(ClientError::local(
            "use a lowercase session name with letters, digits or hyphens",
        ));
    }
    Ok(())
}

fn validate_secret(secret: &str) -> Result<(), ClientError> {
    if secret.len() != 64
        || !secret
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(ClientError::local("invalid session key format"));
    }
    Ok(())
}

/// Normalizes a client name to `[a-z0-9._-]{1,32}`; empty input yields `None`.
pub fn normalize_client(raw: &str) -> Option<String> {
    let client: String = raw
        .trim()
        .chars()
        .take(32)
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9' | '.' | '_' | '-') => c,
            _ => '-',
        })
        .collect();
    (!client.is_empty()).then_some(client)
}

fn storage_error() -> ClientError {
    ClientError::local("could not access the private session configuration")
}

fn invalid_server() -> ClientError {
    ClientError::local("expected an HTTPS session server or a loopback HTTP origin")
}

fn invalid_origin() -> ClientError {
    ClientError::local("the repository needs an SSH or HTTP(S) remote named origin")
}

fn no_repo() -> ClientError {
    ClientError::local("could not resolve a local Git worktree")
}

fn invalid_response() -> ClientError {
    ClientError::local("the shared session server returned an invalid or incomplete response")
}

/// An admin sign-in held in memory: the cookie jar and CSRF token never leave this struct and
/// are never printed. Dropping it signs out (best effort).
pub struct AdminSession {
    server: String,
    cookie: String,
    csrf: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AdminSessionRow {
    pub name: String,
    pub repository: String,
    pub members: usize,
    pub tasks_total: usize,
    pub tasks_integrated: usize,
    pub plan_revision: u64,
    #[serde(default)]
    pub version: u64,
    pub last_activity_at: Option<u64>,
    pub status: String,
    pub state_bytes: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AdminOverview {
    pub sessions: Vec<AdminSessionRow>,
    pub session_count: usize,
    pub database_bytes: u64,
}

/// Replaces the generic text with an admin-specific hint; other statuses keep the server text.
fn admin_error(error: ClientError, deleting: bool) -> ClientError {
    let hint = match (error.status, deleting) {
        (Some(401), _) => "the admin secret was rejected or the admin sign-in expired",
        (Some(403), _) => "the server refused the admin request (CSRF or origin check)",
        (Some(404), true) => "the server has no session with that name",
        (Some(404), false) => "server does not support admin; upgrade it",
        (Some(429), _) => "the server is limiting admin requests; retry later",
        _ => return error,
    };
    ClientError {
        status: error.status,
        message: hint.into(),
    }
}

/// Reads the admin secret through the secret-file checks and mints a ticket for `server`.
fn admin_ticket(server: &str, file: &Path) -> Result<(String, String), ClientError> {
    let secret = load_secret_file(server, file)?
        .ok_or_else(|| ClientError::local("the admin secret file does not exist"))?;
    let origin = server_origin(server)?;
    let body = request(
        &origin,
        Method::POST,
        "/api/v1/admin/ticket",
        Some(&secret),
        Some(json!({})),
        200,
    )
    .map_err(|e| admin_error(e, false))?;
    let ticket: Ticket = decode(&body)?;
    validate_secret(&ticket.ticket).map_err(|_| invalid_response())?;
    Ok((origin, ticket.ticket))
}

/// The admin dashboard URL; the ticket is only in the fragment.
pub fn admin_dashboard_url(server: &str, file: &Path) -> Result<String, ClientError> {
    let (origin, ticket) = admin_ticket(server, file)?;
    Ok(format!("{origin}/admin#ticket={ticket}"))
}

impl AdminSession {
    pub fn open(server: &str, file: &Path) -> Result<Self, ClientError> {
        let (origin, ticket) = admin_ticket(server, file)?;
        let (body, set_cookie) = exchange(
            &origin,
            Method::POST,
            "/api/v1/admin/login",
            None,
            None,
            &[],
            Some(json!({ "ticket": ticket })),
            200,
        )
        .map_err(|e| admin_error(e, false))?;
        #[derive(Deserialize)]
        struct Login {
            csrf: String,
        }
        let csrf = decode::<Login>(&body)?.csrf;
        validate_secret(&csrf).map_err(|_| invalid_response())?;
        let cookie = set_cookie
            .and_then(|c| c.split(';').next().map(str::to_owned))
            .filter(|c| {
                c.strip_prefix("hc_admin=").is_some_and(|id| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
                })
            })
            .ok_or_else(invalid_response)?;
        Ok(Self {
            server: origin,
            cookie,
            csrf,
        })
    }

    pub fn overview(&self) -> Result<AdminOverview, ClientError> {
        let body = send(
            &self.server,
            Method::GET,
            "/api/v1/admin/sessions",
            None,
            Some(&self.cookie),
            None,
            200,
        )
        .map_err(|e| admin_error(e, false))?;
        decode(&body)
    }

    /// Deletes `name`; the caller has already had the human type the name.
    pub fn delete(&self, name: &str) -> Result<(), ClientError> {
        validate_name(name)?;
        exchange(
            &self.server,
            Method::POST,
            &format!("/api/v1/admin/sessions/{name}/delete"),
            None,
            Some(&self.cookie),
            &[("X-HC-CSRF", &self.csrf), ("Origin", &self.server)],
            Some(json!({ "confirm": name })),
            204,
        )
        .map(|_| ())
        .map_err(|e| admin_error(e, true))
    }
}

impl Drop for AdminSession {
    fn drop(&mut self) {
        let _ = send(
            &self.server,
            Method::POST,
            "/api/v1/admin/logout",
            None,
            Some(&self.cookie),
            None,
            204,
        );
    }
}

/// Windows privacy check. The ACL rule is a pure function over SDDL text so it is tested on
/// every platform; only the system-tool calls are Windows-only. Every failure is a refusal, and
/// no message carries a path, token, SID, or file content.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
mod acl {
    /// Accepted principals besides the current user: SYSTEM and Administrators, as SDDL
    /// aliases or SIDs. Everything else (Everyone, Users, Authenticated Users, ...) is refused.
    const ALLOWED: [&str; 4] = ["SY", "BA", "S-1-5-18", "S-1-5-32-544"];

    pub const REFUSED: &str = "the access control list is not private to the current user";

    pub fn valid_sid(sid: &str) -> bool {
        let mut parts = sid.split('-');
        parts.next() == Some("S")
            && parts.next() == Some("1")
            && parts.clone().count() >= 2
            && parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    }

    /// `sddl` holds `O:<owner>` followed by `D:<dacl>`. The owner must be `user` or
    /// Administrators (S-1-5-32-544); the DACL must be non-empty and every entry an allow entry for `user`, SYSTEM or Administrators.
    pub fn check_sddl(sddl: &str, user: &str) -> Result<(), &'static str> {
        if !valid_sid(user) {
            return Err(REFUSED);
        }
        let rest = sddl.trim().strip_prefix("O:").ok_or(REFUSED)?;
        let d = rest.find("D:").ok_or(REFUSED)?;
        let (owner, dacl) = (&rest[..d], &rest[d + 2..]);
        // An optional group "G:..." may sit between owner and DACL only before "D:".
        let owner = owner.split("G:").next().unwrap_or("");
        // An elevated shell creates files owned by Administrators (S-1-5-32-544); the alias
        // `BA` and other owners stay refused.
        if !owner.eq_ignore_ascii_case(user) && owner != "S-1-5-32-544" {
            return Err(REFUSED);
        }
        let dacl = dacl.split("S:").next().unwrap_or("");
        let open = dacl.find('(').ok_or(REFUSED)?;
        if !dacl[..open].bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(REFUSED);
        }
        let aces = dacl[open..]
            .strip_prefix('(')
            .and_then(|a| a.strip_suffix(')'))
            .ok_or(REFUSED)?;
        for ace in aces.split(")(") {
            let fields: Vec<&str> = ace.split(';').collect();
            if fields.len() != 6 || fields[0] != "A" {
                return Err(REFUSED);
            }
            let sid = fields[5];
            // Windows writes the built-in local Administrator (RID 500) as "LA".
            let local_admin = sid == "LA" && user.ends_with("-500");
            if !sid.eq_ignore_ascii_case(user)
                && !local_admin
                && !ALLOWED.iter().any(|a| a.eq_ignore_ascii_case(sid))
            {
                return Err(REFUSED);
            }
        }
        Ok(())
    }

    /// Extracts the DACL line from the text of `icacls /save` (a name line, then the SDDL).
    pub fn saved_dacl(text: &str) -> Result<&str, &'static str> {
        let lines: Vec<&str> = text
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        match lines.as_slice() {
            [_, dacl] if dacl.starts_with("D:") => Ok(dacl),
            _ => Err(REFUSED),
        }
    }

    pub fn decode_utf16le(bytes: &[u8]) -> Result<String, &'static str> {
        let (pairs, rest) = bytes.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(REFUSED);
        }
        let units: Vec<u16> = pairs.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16(&units).map_err(|_| REFUSED)
    }
}

#[cfg(windows)]
mod windows {
    use super::{ClientError, acl, storage_error};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    pub fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }

    fn system_root() -> Result<PathBuf, ClientError> {
        let root = PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(storage_error)?);
        if root.is_absolute() {
            Ok(root)
        } else {
            Err(storage_error())
        }
    }

    fn refusal() -> ClientError {
        ClientError::local(acl::REFUSED)
    }

    fn run(mut command: Command) -> Result<String, ClientError> {
        let output = command
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| refusal())?;
        if !output.status.success() {
            return Err(refusal());
        }
        String::from_utf8(output.stdout).map_err(|_| refusal())
    }

    /// Returns `(owner SID, current user SID)` through PowerShell (absolute path); the path
    /// travels in an environment variable, never in the command text.
    fn owner_and_user(path: &Path) -> Result<(String, String), ClientError> {
        let mut command =
            Command::new(system_root()?.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
        command
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(
                "$p=$env:HYPERCOOP_ACL_PATH; if ([System.IO.Directory]::Exists($p)) { $a=[System.IO.Directory]::GetAccessControl($p) } else { $a=[System.IO.File]::GetAccessControl($p) }; $a.GetOwner([System.Security.Principal.SecurityIdentifier]).Value; [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value",
            )
            .env("HYPERCOOP_ACL_PATH", path)
            // A pwsh parent leaves a PSModulePath that breaks module loading in 5.1.
            .env_remove("PSModulePath");
        let text = run(command)?;
        let mut lines = text.lines().map(str::trim);
        match (lines.next(), lines.next(), lines.next()) {
            (Some(owner), Some(user), None) if acl::valid_sid(owner) && acl::valid_sid(user) => {
                Ok((owner.to_owned(), user.to_owned()))
            }
            _ => Err(refusal()),
        }
    }

    fn icacls() -> Result<PathBuf, ClientError> {
        Ok(system_root()?.join(r"System32\icacls.exe"))
    }

    /// Checks that `path` (file or directory) is private to the current user. Any error,
    /// including a failed spawn, unparsable output, or a volume without ACLs, is a refusal.
    pub fn check_private(path: &Path) -> Result<(), ClientError> {
        let path = std::path::absolute(path).map_err(|_| storage_error())?;
        let (owner, user) = owner_and_user(&path)?;
        let scratch = tempfile::tempdir().map_err(|_| storage_error())?;
        let saved = scratch.path().join("acl.txt");
        let mut command = Command::new(icacls()?);
        command.arg(&path).arg("/save").arg(&saved);
        run(command)?;
        let bytes = std::fs::read(&saved).map_err(|_| refusal())?;
        let text = acl::decode_utf16le(&bytes).map_err(|_| refusal())?;
        let dacl = acl::saved_dacl(&text).map_err(|_| refusal())?;
        acl::check_sddl(&format!("O:{owner}{dacl}"), &user).map_err(|_| refusal())
    }

    /// Removes inheritance from a new directory and grants the current user alone full control.
    pub fn restrict_directory(directory: &Path) -> Result<(), ClientError> {
        let directory = std::path::absolute(directory).map_err(|_| storage_error())?;
        let (_, user) = owner_and_user(&directory)?;
        let mut command = Command::new(icacls()?);
        command
            .arg(&directory)
            .args(["/inheritance:r", "/grant:r"])
            .arg(format!("*{user}:(OI)(CI)F"));
        run(command)?;
        check_private(&directory)
    }

    pub fn open_browser(url: &str) -> bool {
        let Ok(root) = system_root() else {
            return false;
        };
        let explorer = root.join("explorer.exe");
        let rundll = root.join(r"System32\rundll32.exe");
        super::launch(explorer.as_os_str(), &[], url)
            || super::launch(rundll.as_os_str(), &["url.dll,FileProtocolHandler"], url)
    }
}

#[cfg(test)]
mod tests {
    use super::{acl, loopback_literal, normalize_client, server_origin};

    const ME: &str = "S-1-5-21-1-2-3-1001";

    fn sddl(owner: &str, aces: &str) -> String {
        format!("O:{owner}D:PAI{aces}")
    }

    #[test]
    fn acl_rule_accepts_only_owner_system_and_administrators() {
        let ok = |s: &str| acl::check_sddl(s, ME);
        assert!(ok(&sddl(ME, &format!("(A;OICI;FA;;;{ME})"))).is_ok());
        assert!(
            ok(&sddl(
                ME,
                &format!("(A;ID;FA;;;BA)(A;ID;FA;;;{ME})(A;ID;FA;;;SY)")
            ))
            .is_ok()
        );
        assert!(
            ok(&sddl(
                ME,
                "(A;;FA;;;S-1-5-18)(A;;FA;;;S-1-5-32-544)(A;;FA;;;S-1-5-21-1-2-3-1001)"
            ))
            .is_ok()
        );
        // inherited entries are judged like any other
        assert!(ok(&sddl(ME, "(A;ID;FA;;;BA)(A;ID;0x1301ff;;;IU)")).is_err());
        // "LA" is the current user only for the built-in Administrator (RID 500)
        let admin = "S-1-5-21-1-2-3-500";
        let la =
            |owner: &str| acl::check_sddl(&sddl(owner, "(A;OICI;FA;;;SY)(A;OICI;FA;;;LA)"), admin);
        assert!(la(admin).is_ok());
        assert!(ok(&sddl(ME, "(A;OICI;FA;;;LA)")).is_err());
        // owner mismatch, including a trusted alias
        assert!(ok(&sddl("S-1-5-21-9-9-9-500", &format!("(A;;FA;;;{ME})"))).is_err());
        assert!(ok(&sddl("BA", &format!("(A;;FA;;;{ME})"))).is_err());
        for owner in ["s-1-5-32-544", "S-1-5-32-544x", ""] {
            assert!(ok(&sddl(owner, &format!("(A;;FA;;;{ME})"))).is_err());
        }
        assert!(ok(&sddl("S-1-3-0", &format!("(A;;FA;;;{ME})"))).is_err());
        // the Administrators SID as owner is accepted
        assert!(ok(&sddl("S-1-5-32-544", &format!("(A;;FA;;;{ME})"))).is_ok());
        for who in [
            "WD",
            "S-1-1-0",
            "BU",
            "S-1-5-32-545",
            "AU",
            "S-1-5-11",
            "S-1-5-21-9-9-9-1",
        ] {
            let s = sddl(ME, &format!("(A;;FA;;;{ME})(A;;FR;;;{who})"));
            assert!(ok(&s).is_err(), "{who}");
        }
        // deny, conditional, malformed, empty and missing DACLs are refused
        assert!(ok(&sddl(ME, &format!("(D;;FA;;;WD)(A;;FA;;;{ME})"))).is_err());
        assert!(ok(&sddl(ME, &format!("(A;;FA;;;{ME};(Member_of{{SID(WD)}}))"))).is_err());
        assert!(ok(&sddl(ME, "(A;;FA;;;")).is_err());
        assert!(ok(&format!("O:{ME}D:P")).is_err());
        assert!(ok(&format!("O:{ME}")).is_err());
        assert!(ok("").is_err() && ok("garbage").is_err() && ok("D:(A;;FA;;;SY)").is_err());
        assert!(acl::check_sddl(&sddl(ME, "(A;;FA;;;SY)"), "not-a-sid").is_err());
    }

    #[test]
    fn acl_saved_output_parsing_is_strict() {
        let dacl = format!("D:PAI(A;;FA;;;{ME})");
        let text = format!("\u{feff}f.txt\r\n{dacl}\r\n\r\n");
        assert_eq!(acl::saved_dacl(&text), Ok(dacl.as_str()));
        assert!(acl::saved_dacl("").is_err());
        assert!(acl::saved_dacl("f.txt\n").is_err());
        assert!(acl::saved_dacl("f.txt\nnot sddl\n").is_err());
        assert!(acl::saved_dacl(&format!("a\nb\n{dacl}\n")).is_err());
        let wide: Vec<u8> = "ab".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(acl::decode_utf16le(&wide).as_deref(), Ok("ab"));
        assert!(acl::decode_utf16le(&[0x61]).is_err());
        assert!(acl::decode_utf16le(&[0x00, 0xd8]).is_err());
    }

    #[cfg(windows)]
    fn icacls(args: &[&std::ffi::OsStr]) {
        let root = std::env::var_os("SystemRoot").unwrap();
        let status =
            std::process::Command::new(std::path::Path::new(&root).join(r"System32\icacls.exe"))
                .args(args)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
        assert!(status.success());
    }

    #[cfg(windows)]
    #[test]
    fn windows_directory_and_secret_file_refuse_everyone_access() {
        use super::{
            check_directory, create_private_directory, read_private_file, write_private_file,
        };
        use std::ffi::OsStr;
        let scratch = tempfile::tempdir().unwrap();
        let directory = scratch.path().join("private");
        create_private_directory(&directory).unwrap();
        assert!(check_directory(&directory).unwrap());
        create_private_directory(&directory).unwrap();
        let file = write_private_file(&directory, "secret", "hunter2-key\n").unwrap();
        assert_eq!(
            read_private_file(&file, 4096).unwrap().as_deref(),
            Some("hunter2-key\n")
        );
        assert!(
            read_private_file(&directory.join("missing"), 4096)
                .unwrap()
                .is_none()
        );
        assert!(read_private_file(&file, 4).is_err());
        for who in ["*S-1-1-0", "*S-1-5-32-545", "*S-1-5-11"] {
            icacls(&[
                file.as_os_str(),
                OsStr::new("/grant"),
                OsStr::new(&format!("{who}:R")),
            ]);
            let error = read_private_file(&file, 4096).unwrap_err().to_string();
            assert!(!error.contains("hunter2"), "{error}");
            icacls(&[file.as_os_str(), OsStr::new("/remove:g"), OsStr::new(who)]);
            assert!(read_private_file(&file, 4096).is_ok(), "{who}");
            icacls(&[
                directory.as_os_str(),
                OsStr::new("/grant"),
                OsStr::new(&format!("{who}:(OI)(CI)R")),
            ]);
            assert!(check_directory(&directory).is_err(), "{who}");
            assert!(create_private_directory(&directory).is_err(), "{who}");
            icacls(&[
                directory.as_os_str(),
                OsStr::new("/remove:g"),
                OsStr::new(who),
            ]);
            assert!(check_directory(&directory).is_ok(), "{who}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_reparse_points_are_refused() {
        use super::{
            check_directory, create_private_directory, read_private_file, write_private_file,
        };
        let scratch = tempfile::tempdir().unwrap();
        let directory = scratch.path().join("private");
        create_private_directory(&directory).unwrap();
        let file = write_private_file(&directory, "secret", "hunter2-key\n").unwrap();
        assert!(check_directory(&directory).unwrap());
        // Directory junction needs no privilege.
        let junction = scratch.path().join("junction");
        let status = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&directory)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(check_directory(&junction).is_err());
        assert!(read_private_file(&junction.join("secret"), 4096).is_ok());
        // File symlink: skipped quietly when not permitted.
        let link = scratch.path().join("link");
        if std::os::windows::fs::symlink_file(&file, &link).is_ok() {
            let error = read_private_file(&link, 4096).unwrap_err().to_string();
            assert!(!error.contains("hunter2"), "{error}");
        }
        let dir_link = scratch.path().join("dirlink");
        if std::os::windows::fs::symlink_dir(&directory, &dir_link).is_ok() {
            assert!(check_directory(&dir_link).is_err());
        }
    }

    #[test]
    fn acl_refusals_carry_no_input() {
        let secret = "S-1-5-21-SECRETSID TOKENVALUE";
        let message = acl::check_sddl(&format!("O:{secret}D:(A;;FA;;;{secret})"), ME).unwrap_err();
        assert!(!message.contains("TOKENVALUE") && !message.contains("SECRETSID"));
    }

    #[test]
    fn origins_are_normalized_and_loopback_is_literal() {
        let ok = |raw: &str| server_origin(raw).unwrap();
        assert_eq!(ok("HTTPS://Host.Example:443/"), "https://host.example");
        assert_eq!(ok("https://host.example:8443"), "https://host.example:8443");
        assert_eq!(ok("http://LOCALHOST:80"), "http://localhost");
        assert!(server_origin("http://host.example").is_err());
        assert!(server_origin("https://u@host.example").is_err());
        assert!(server_origin("https://host.example/path").is_err());
        for origin in [
            "http://127.0.0.1:8787",
            "http://[::1]:1",
            "https://localhost",
        ] {
            assert!(loopback_literal(&ok(origin)), "{origin}");
        }
        for origin in [
            "http://127.0.0.2",
            "https://localhost.example",
            "https://host.example",
        ] {
            let normalized = server_origin(origin).unwrap_or_else(|_| origin.into());
            assert!(!loopback_literal(&normalized), "{origin}");
        }
    }

    #[test]
    fn normalize_client_bounds_names() {
        assert_eq!(
            normalize_client("Claude Code").as_deref(),
            Some("claude-code")
        );
        assert_eq!(
            normalize_client("codex_cli-1.0").as_deref(),
            Some("codex_cli-1.0")
        );
        assert_eq!(normalize_client(""), None);
        assert_eq!(normalize_client("   "), None);
        assert_eq!(normalize_client("Zed\u{e9}!").as_deref(), Some("zed--"));
        assert_eq!(normalize_client(&"A".repeat(40)), Some("a".repeat(32)));
    }
}
