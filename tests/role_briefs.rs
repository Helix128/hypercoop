use hypercoop::blueprints::{EMBEDDED, parse};

fn body_has(id: &str, phrases: &[&str]) {
    let (name, source) = EMBEDDED
        .iter()
        .find(|(name, _)| name.ends_with(&format!("agents/{id}.md")))
        .unwrap_or_else(|| panic!("missing {id}"));
    let blueprint = parse(name, source).expect("frontmatter parses");
    for phrase in phrases {
        assert!(blueprint.body.contains(phrase), "{id} lacks {phrase:?}");
    }
}

#[test]
fn qa_auditor_has_research_audit_rules() {
    body_has(
        "qa-auditor",
        &[
            "Research artifact audit",
            "audit a **sample**",
            "re-open the cited source",
            "match the quote and number",
            "check only the previous findings",
            "neutral prompt",
            "counter-case",
            "no repository file other than the artifact changed",
            "never rely on worker traces",
        ],
    );
}

#[test]
fn worker_has_task_type_briefs() {
    body_has(
        "worker",
        &[
            "Task-type briefs",
            "diff, file list, and AC IDs",
            "Cite file and line",
            "tokens file, type scale, and banned-pattern list",
            "report blocked",
            "one-liner, problem, demo path, proof, market, model, traction, ask",
            "timer per section",
            "fallback demo",
            "No invented metrics, customers, or valuation",
        ],
    );
}
