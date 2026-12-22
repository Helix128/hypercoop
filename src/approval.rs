use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    process::Command,
};

use hypercoop::config::{self, WorkflowMode};
pub(crate) use hypercoop::contracts::{
    APPROVAL_PATH, ApprovalRecord, ApprovalState, Inspection, approval_state,
    inspect_project as inspect,
};

pub enum Mode<'a> {
    Validate { strict: bool },
    Approve(Option<&'a str>),
}

pub fn run(mode: Mode<'_>) -> u8 {
    let root = Path::new(".");
    let inspection = inspect(root);
    if let Mode::Validate { .. } = mode {
        for warning in hypercoop::glossary::check(root) {
            let (file, line) = (warning.file, warning.line);
            eprintln!("{file}:{line}: warning: {}", warning.message);
        }
    }
    let Some(hashes) = inspection.hashes else {
        for error in &inspection.errors {
            eprintln!("{error}");
        }
        return if inspection.io_error { 2 } else { 1 };
    };
    match mode {
        Mode::Validate { strict } => validate(root, &hashes, strict),
        Mode::Approve(by) => {
            let Some(name) = by.map(str::to_owned).or_else(approver) else {
                eprintln!("{APPROVAL_PATH}:1: could not identify the approver. Use --by <name>");
                return 2;
            };
            let approval = ApprovalRecord {
                schema_version: 1,
                approved_by: name,
                hashes,
            };
            match save(&approval) {
                Ok(()) => {
                    println!("Contracts approved by {}.", approval.approved_by);
                    0
                }
                Err(error) => {
                    eprintln!("{APPROVAL_PATH}:1: {error}");
                    2
                }
            }
        }
    }
}

fn validate(root: &Path, hashes: &hypercoop::contracts::Hashes, strict: bool) -> u8 {
    let cfg = match config::load(root) {
        Ok(cfg) => cfg,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    let state = match approval_state(root, hashes) {
        Ok(state) => state,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };

    if !strict && cfg.mode == WorkflowMode::Auto {
        match state {
            ApprovalState::Approved => println!("Contracts are valid and approved."),
            ApprovalState::Missing | ApprovalState::Stale | ApprovalState::Invalid => {
                println!("Contracts are valid (auto mode).")
            }
        }
        return 0;
    }

    let reason = match state {
        ApprovalState::Approved => {
            println!("Contracts are valid and approved.");
            return 0;
        }
        ApprovalState::Missing => "approval is missing",
        ApprovalState::Stale => "approval is outdated",
        ApprovalState::Invalid => "invalid approval record",
    };
    eprintln!("{APPROVAL_PATH}:1: {reason}; request human approval with hypercoop approve");
    1
}

fn approver() -> Option<String> {
    let git = Command::new("git")
        .args(["config", "user.name"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    git.into_iter()
        .chain(
            ["USERNAME", "USER"]
                .into_iter()
                .filter_map(|key| env::var(key).ok()),
        )
        .map(|name| name.trim().to_owned())
        .find(|name| !name.is_empty())
}

fn save(approval: &ApprovalRecord) -> Result<(), Box<dyn std::error::Error>> {
    let path = Path::new(APPROVAL_PATH);
    crate::init::checked_parents(path)?;
    match fs::symlink_metadata(path) {
        Ok(entry) if !entry.is_file() || crate::init::is_link(&entry) => {
            return Err("the approval record must be a regular file".into());
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let body = toml::to_string(approval)?;
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(body.as_bytes())?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use hypercoop::contracts::hash_contract;

    #[test]
    fn hash_is_sha256_and_changes_only_eligible_checkboxes() {
        assert_eq!(
            hash_contract("abc", &[]),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hash_contract("  - [X] T001\r\ntexto - [x]\r\n", &[1]),
            hash_contract("  - [ ] T001\ntexto - [x]\n", &[1])
        );
        assert_ne!(
            hash_contract("- [x] example\n", &[]),
            hash_contract("- [ ] example\n", &[])
        );
        assert_ne!(
            hash_contract("- [ ] T001 - [x]\n", &[1]),
            hash_contract("- [ ] T001 - [ ]\n", &[1])
        );
    }
}
