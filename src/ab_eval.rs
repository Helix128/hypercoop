//! Blind two-order A/B evaluation for complex architectural decisions.

use std::{
    fs::{self, Metadata},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

pub const DECISIONS_DIR: &str = ".hypercoop/decisions";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum AbWinner {
    #[serde(rename = "A")]
    A,
    #[serde(rename = "B")]
    B,
    #[serde(rename = "tie")]
    Tie,
}

impl AbWinner {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::Tie => "tie",
        }
    }
}

impl std::fmt::Display for AbWinner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AbScores {
    pub a: f64,
    pub b: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AbPosition {
    pub label: String,
    pub summary: String,
    pub isolated: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OrderJudgment {
    pub winner: AbWinner,
    pub rationale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scores: Option<AbScores>,
    #[serde(default)]
    pub material_error_a: bool,
    #[serde(default)]
    pub material_error_b: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AbJudging {
    pub order_ab: OrderJudgment,
    pub order_ba: OrderJudgment,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AbEvalRequest {
    pub id: String,
    pub topic: String,
    pub criteria: Vec<String>,
    pub evidence_packet: String,
    pub position_a: AbPosition,
    pub position_b: AbPosition,
    pub judging: AbJudging,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AbEvalOutcome {
    pub schema_version: u32,
    pub id: String,
    pub topic: String,
    pub criteria: Vec<String>,
    pub position_a_label: String,
    pub position_b_label: String,
    pub order_ab: OrderJudgment,
    pub order_ba: OrderJudgment,
    pub final_verdict: AbWinner,
    pub order_consistent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub averaged_scores: Option<AbScores>,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_path: Option<String>,
    pub evaluated_at: u64,
}

pub fn validate_decision_id(id: &str) -> Result<(), String> {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return Err(format!(
            "invalid decision ID '{id}'; expected 1..=64 chars matching [A-Za-z0-9][A-Za-z0-9_.-]*"
        ));
    }
    if !bytes[0].is_ascii_alphanumeric()
        || !bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return Err(format!(
            "invalid decision ID '{id}'; expected [A-Za-z0-9][A-Za-z0-9_.-]{{0,63}}"
        ));
    }
    Ok(())
}

pub fn validate_request(request: &AbEvalRequest) -> Result<(), String> {
    validate_decision_id(&request.id)?;
    if request.topic.trim().is_empty() {
        return Err("ab_eval topic must not be empty".into());
    }
    if request.criteria.is_empty() {
        return Err("ab_eval criteria must contain at least one criterion".into());
    }
    if request.criteria.iter().any(|item| item.trim().is_empty()) {
        return Err("ab_eval criteria entries must not be empty".into());
    }
    if request.evidence_packet.trim().is_empty() {
        return Err("ab_eval evidence_packet must not be empty".into());
    }

    validate_position("position_a", &request.position_a)?;
    validate_position("position_b", &request.position_b)?;
    if request.position_a.summary.trim() == request.position_b.summary.trim() {
        return Err("position_a and position_b summaries must be distinct".into());
    }

    validate_judgment("order_ab", &request.judging.order_ab)?;
    validate_judgment("order_ba", &request.judging.order_ba)?;
    Ok(())
}

fn validate_position(name: &str, pos: &AbPosition) -> Result<(), String> {
    if !pos.isolated {
        return Err(format!(
            "{name} must be produced in an isolated clean context (isolated = true)"
        ));
    }
    if pos.label.trim().is_empty() {
        return Err(format!("{name}.label must not be empty"));
    }
    if pos.summary.trim().is_empty() {
        return Err(format!("{name}.summary must not be empty"));
    }
    Ok(())
}

fn validate_judgment(name: &str, judgment: &OrderJudgment) -> Result<(), String> {
    if judgment.rationale.trim().is_empty() {
        return Err(format!("{name}.rationale must not be empty"));
    }
    if let Some(scores) = judgment.scores {
        validate_score(name, "a", scores.a)?;
        validate_score(name, "b", scores.b)?;
    }
    Ok(())
}

fn validate_score(order_name: &str, side: &str, value: f64) -> Result<(), String> {
    if !value.is_finite() || !(0.0..=10.0).contains(&value) {
        return Err(format!(
            "{order_name}.scores.{side} must be a finite number in 0.0..=10.0"
        ));
    }
    Ok(())
}

pub fn evaluate_in_memory(request: &AbEvalRequest) -> Result<AbEvalOutcome, String> {
    validate_request(request)?;

    let ab = &request.judging.order_ab;
    let ba = &request.judging.order_ba;
    let any_err_a = ab.material_error_a || ba.material_error_a;
    let any_err_b = ab.material_error_b || ba.material_error_b;

    let order_consistent = ab.winner == ba.winner && ab.winner != AbWinner::Tie;
    let (final_verdict, reason) = match (ab.winner, ba.winner) {
        (AbWinner::A, AbWinner::A) if !any_err_a => (
            AbWinner::A,
            "consistent winner A across both presentation orders without material errors".into(),
        ),
        (AbWinner::B, AbWinner::B) if !any_err_b => (
            AbWinner::B,
            "consistent winner B across both presentation orders without material errors".into(),
        ),
        (AbWinner::A, AbWinner::A) => (
            AbWinner::Tie,
            "position A won both orders but was disqualified by a material error".into(),
        ),
        (AbWinner::B, AbWinner::B) => (
            AbWinner::Tie,
            "position B won both orders but was disqualified by a material error".into(),
        ),
        (AbWinner::Tie, _) | (_, AbWinner::Tie) => (
            AbWinner::Tie,
            "at least one presentation order resulted in a tie".into(),
        ),
        _ => (
            AbWinner::Tie,
            format!(
                "order disagreement between (A,B)={} and (B,A)={}",
                ab.winner, ba.winner
            ),
        ),
    };

    let averaged_scores = match (ab.scores, ba.scores) {
        (Some(s_ab), Some(s_ba)) => Some(AbScores {
            a: (s_ab.a + s_ba.a) / 2.0,
            b: (s_ab.b + s_ba.b) / 2.0,
        }),
        _ => None,
    };

    Ok(AbEvalOutcome {
        schema_version: 1,
        id: request.id.clone(),
        topic: request.topic.trim().to_owned(),
        criteria: request
            .criteria
            .iter()
            .map(|c| c.trim().to_owned())
            .collect(),
        position_a_label: request.position_a.label.trim().to_owned(),
        position_b_label: request.position_b.label.trim().to_owned(),
        order_ab: ab.clone(),
        order_ba: ba.clone(),
        final_verdict,
        order_consistent,
        averaged_scores,
        reason,
        saved_path: None,
        evaluated_at: now_secs(),
    })
}

pub fn evaluate(root: &Path, request: &AbEvalRequest, save: bool) -> Result<AbEvalOutcome, String> {
    let mut outcome = evaluate_in_memory(request)?;
    if save {
        let rel = format!("{DECISIONS_DIR}/{}.json", outcome.id);
        let dir = ensure_decisions_dir(root)?;
        let path = dir.join(format!("{}.json", outcome.id));
        outcome.saved_path = Some(rel);
        let json = serde_json::to_string_pretty(&outcome)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        atomic_write_file(&path, json.as_bytes())?;
    }
    Ok(outcome)
}

pub fn load_decision(root: &Path, id: &str) -> Result<Option<AbEvalOutcome>, String> {
    validate_decision_id(id)?;
    check_decisions_dir_for_read(root)?;
    let path = root.join(DECISIONS_DIR).join(format!("{id}.json"));
    match fs::symlink_metadata(&path) {
        Ok(entry) => {
            if !entry.is_file() || is_link(&entry) {
                return Err(format!(
                    "{}: decision record must be a regular file",
                    path.display()
                ));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    }
    let raw = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let outcome: AbEvalOutcome =
        serde_json::from_str(&raw).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(Some(outcome))
}

fn check_decisions_dir_for_read(root: &Path) -> Result<(), String> {
    let rel = Path::new(DECISIONS_DIR);
    let mut current = root.to_path_buf();
    for component in rel.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(entry) if !entry.is_dir() || is_link(&entry) => {
                return Err(format!(
                    "{}: parent path must be a real directory",
                    current.display()
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(format!("{}: {err}", current.display())),
        }
    }
    Ok(())
}

fn ensure_decisions_dir(root: &Path) -> Result<PathBuf, String> {
    let rel = Path::new(DECISIONS_DIR);
    let mut current = root.to_path_buf();
    for component in rel.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(entry) if !entry.is_dir() || is_link(&entry) => {
                return Err(format!(
                    "{}: parent path must be a real directory",
                    current.display()
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("{}: {err}", current.display())),
        }
    }
    let dir = root.join(rel);
    fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    Ok(dir)
}

fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(entry) if !entry.is_file() || is_link(&entry) => {
            return Err(format!(
                "{}: destination must be a regular file",
                path.display()
            ));
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("{}: {err}", path.display())),
    }
    let parent = path.parent().expect("destination path has parent");
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    temp.write_all(bytes)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    temp.persist(path)
        .map_err(|err| format!("{}: {}", path.display(), err.error))?;
    Ok(())
}

fn is_link(entry: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        entry.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    entry.file_type().is_symlink()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
