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

fn blueprint_has(suffix: &str, phrases: &[&str]) {
    let (name, source) = EMBEDDED
        .iter()
        .find(|(name, _)| name.ends_with(suffix))
        .unwrap_or_else(|| panic!("missing {suffix}"));
    let blueprint = parse(name, source).expect("frontmatter parses");
    for phrase in phrases {
        assert!(blueprint.body.contains(phrase), "{suffix} lacks {phrase:?}");
    }
}

#[test]
fn qa_auditor_requires_literal_evidence() {
    body_has(
        "qa-auditor",
        &[
            "the exact test command and its real output",
            "skipped, ignored or mocked without a justification recorded in `docs/PRD.md`",
            "verdict FAIL",
            "the finding names the test",
        ],
    );
}

#[test]
fn discovery_has_grill_mode() {
    blueprint_has(
        "skills/discovery.md",
        &[
            "Grill mode",
            "Explore the code first and never ask what the code answers",
            "one question at a time",
            "recommended answer listed first plus a free answer",
            "orders the next question by dependency",
            "after 12 questions by default",
            ".hypercoop/interview/<slug>.md",
            "(question, options, recommended, chosen, evidence)",
            "trace to a logged decision or to code evidence",
        ],
    );
}

#[test]
fn workflow_has_wave_handoff() {
    blueprint_has(
        "rules/workflow.md",
        &[
            ".hypercoop/handoff/wave-N.md",
            "(done, decisions, open risks, next wave)",
            "starts from that file, not from the prior transcript",
        ],
    );
}

#[test]
fn background_subagent_delegation_described_in_workflow_skills() {
    for suffix in [
        "skills/hypercoop-swarm.md",
        "skills/hypercoop-teamwork.md",
        "rules/workflow.md",
    ] {
        blueprint_has(
            suffix,
            &[
                "one batch",
                "never sleep or poll",
                "same child session",
                "worktree path",
                "`step_up`",
                "completion notice",
                "QA findings",
            ],
        );
    }
}

#[test]
fn delegation_policy_lives_only_in_the_workflow_rule() {
    blueprint_has(
        "rules/workflow.md",
        &[
            "choose both explicitly at each spawn",
            "inherits the session's model",
            "small tier (`cheapest_viable` in `dispatch`; for example Haiku, Luna, Hydrogen) for search, extraction, mechanical edits, and research with its QA",
            "Standard tier (for example Sonnet, Terra) for implementation and its QA",
            "Strong tier (for example Opus, Sol, Neon) only for contract review and synthesis",
            "effort `low` for short, fully specified work and `medium` otherwise",
            "at most one step above the starting point",
            "in model or effort but not both",
            "`step_up: true`",
            "a verdict is disputed",
            "a named risk such as security, data migration or concurrency",
            "is not a reason",
            "put the reason in `reason`",
            "start the next task from the starting point again",
            "A user instruction or a role in `.hypercoop/config.toml` wins",
            "start a fresh `worker` there one step up",
        ],
    );
    for suffix in ["skills/hypercoop-swarm.md", "skills/hypercoop-teamwork.md"] {
        blueprint_has(suffix, &["by the delegation policy in the workflow rules"]);
    }
    for (name, source) in EMBEDDED {
        assert!(!source.contains("cheapest viable"), "{name}");
        assert!(
            name.ends_with("rules/workflow.md") || !source.contains("one step above"),
            "{name} repeats the delegation policy"
        );
    }
}

#[test]
fn delegation_is_prompt_cache_friendly() {
    for suffix in [
        "skills/hypercoop-swarm.md",
        "skills/hypercoop-teamwork.md",
        "rules/workflow.md",
    ] {
        blueprint_has(
            suffix,
            &[
                "task data last",
                "compact report",
                "mid-wave",
                "agent profile",
                "hypercomp show",
                "artifact_evidence",
            ],
        );
    }
}

#[test]
fn boost_loop_described_in_worker_and_qa_auditor() {
    for id in ["worker", "qa-auditor"] {
        body_has(
            id,
            &[
                "Boost challenge rounds",
                "no new failing evidence",
                "at N rounds",
                "strong tier",
                "disputed verdict",
            ],
        );
    }
}
