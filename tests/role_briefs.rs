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
        "skills/hypercoop-discovery.md",
        &[
            "Grill mode",
            "Explore the code first and never ask what the code answers",
            "one question at a time",
            "recommended answer listed first plus a free answer",
            "orders the next question by dependency",
            "Stop when no open question remains or the user ends it",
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
            "moves only where implementation starts",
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

#[test]
fn global_rule_clarifies_before_acting() {
    blueprint_has(
        "rules/global.md",
        &[
            "Before acting on any user request",
            "auto mode, the default, skips contract approval, never clarification or confirmation",
            "Never ask what they answer",
            "behavior, looks, scope, cost, data or risk",
            "Decide internal details",
            "one reasonable reading needs no questions",
            "`AskUserQuestion` (Claude Code), `question` (OpenCode) or `request_user_input` (Codex)",
            "otherwise numbered questions in chat",
            "up to four independent questions per round",
            "recommended option first",
            "room for a free answer",
            "dependent ones later",
            "Each stands alone in plain words",
            "Ask again about half answers until clear",
            "If the user hands over or nobody can answer",
            "independent work continues",
            "No question limit",
            "\"you decide the rest\"",
            "Never do anything destructive or irreversible on an assumption",
            "Only the main conversation asks",
        ],
    );
}

#[test]
fn worker_returns_ambiguities_to_the_lead() {
    body_has(
        "worker",
        &["do not guess", "return the question to the lead"],
    );
}

#[test]
fn discovery_maps_requirements_until_clear() {
    blueprint_has(
        "skills/hypercoop-discovery.md",
        &[
            "outcome, the core that must be great, users, scope and exclusions, behavior, edge cases and errors, looks, data, integrations, constraints, quality bar, and how it will be checked",
            "`clear`, `partial`, `open` or `not relevant`",
            "for each area the request touches",
            "tell the user in one line what is still unclear",
            "Stop when no topic is `open` or `partial`",
            "There is no question limit",
        ],
    );
    for (name, source) in EMBEDDED {
        for old in ["12 questions", "3–4 focused"] {
            assert!(!source.contains(old), "{name} still limits the interview");
        }
    }
}

#[test]
fn first_discovery_asks_how_to_work_and_drafts_areas() {
    blueprint_has(
        "skills/hypercoop-discovery.md",
        &[
            ".hypercoop/interview/project.md",
            "Detect installed clients instead of asking",
            "`save`",
            "`balanced`",
            "`best quality`",
            "any to prefer or avoid",
            "only if the user wants a fixed model",
            "prototype or hobby",
            "No project type removes isolated QA from a task",
            "roles stay fixed",
            "write one option per exact meaning",
            "movement stops jerking",
            "Turn the answer into concrete acceptance criteria",
            "draft the area tree before the tasks",
            "`milestone: area/sub-area`",
        ],
    );
    blueprint_has(
        "rules/workflow.md",
        &[
            "`save` starts fully specified implementation on the small tier",
            "`best quality` starts implementation on the strong tier",
        ],
    );
}

#[test]
fn global_rule_confirms_the_restated_request() {
    blueprint_has(
        "rules/global.md",
        &[
            "edits, deletes, installs, sends or publishes",
            "restate the request and wait for an OK",
            "the field's expert terms",
            "the part that must be great",
            "what stays unchanged or is left out",
            "how it will be checked",
            "as short as the request allows",
            "closing summary",
            "Write contracts and application code only after the OK",
            "interview logs, chosen prototypes, throwaway runs outside the source tree, research artifacts and lessons",
            "One OK covers the tasks, fixes and reviews of that request",
            "approving a proposal you already described counts",
            "a change of scope needs a new OK",
            "separate gate",
            "`.hypercoop/local/me.md`",
            "never delete, send or publish",
            "a slow reply is not a non-interactive run",
            "Only the main conversation asks for it",
            "quick throwaway run can settle",
            "then `validate_specs` must pass",
            "Stop for the human only to clarify, for an OK or approval, or when a task escalates or cannot merge",
        ],
    );
    for (name, source) in EMBEDDED {
        assert!(
            !source.contains("In `auto` mode proceed once"),
            "{name} proceeds without the confirmation"
        );
    }
}

#[test]
fn global_rule_turns_a_vague_word_into_options() {
    blueprint_has(
        "rules/global.md",
        &[
            "\"smoother\", \"cleaner\", \"faster\", \"more professional\"",
            "would look or work differently",
            "names the exact term",
            "as to a 14-year-old, what the user would notice",
            "Recommend one and say why",
            "throwaway versions when words are not enough",
            "nearly the same result, pick one and say so",
            "areas the user knows well",
            "in work and briefs",
            "propose it for the glossary",
        ],
    );
}

#[test]
fn global_rule_keeps_small_changes_small() {
    blueprint_has(
        "rules/global.md",
        &[
            "small only if all hold",
            "one clear meaning",
            "easy to undo",
            "a few lines in one place",
            "sign-in, permissions, payments, personal or stored data, security, public interfaces, dependencies, build or release settings, deleting, installing, sending or publishing",
            "no OK, contracts, worktree, worker or independent review",
            "Run the existing checks",
            "look at visual results",
            "commit it alone",
            "uncommitted work in those files",
            "when unsure",
            "it grows",
            "a check fails for an unclear reason",
            "asked to confirm every change",
            "`strict` mode",
            "Make it with no OK, contracts, worktree, worker or independent review",
        ],
    );
    blueprint_has(
        "rules/workflow.md",
        &["Except for a small change", "Closing Report"],
    );
}

#[test]
fn global_rule_ends_with_something_to_try_and_a_way_back() {
    blueprint_has(
        "rules/global.md",
        &[
            "Start the report on finished work with what to open or run, what to click or type and what should happen",
            "name the one check that shows it",
            "anything missing or unverified",
            "Technical details come last",
            "ask to put it back",
            "After changes",
            "including later work that depends on it",
            "after the OK",
            "`git revert`",
            "never by rewriting history, resetting or discarding uncommitted work",
            "rerun the checks",
            "Before a change, name data, messages or releases",
        ],
    );
}

#[test]
fn global_rule_explains_by_area_and_picks_a_skill() {
    blueprint_has(
        "rules/global.md",
        &[
            "new, familiar or well known",
            "never as a separate stop",
            "even when the request is clear",
            "No answer means familiar",
            "`.hypercoop/local/me.md`",
            "New areas get short plain explanations",
            "familiar areas only of unusual ones",
            "well-known areas none",
            "`.gitignore` containing `*`",
            "one the user names",
            "`.hypercoop/config.toml` or the three contracts",
            "interview, planning, delegation and review",
            "the most specific one",
            "Never edit, disable or replace other skills",
        ],
    );
}

#[test]
fn workflow_saves_lessons() {
    blueprint_has(
        "rules/workflow.md",
        &[
            "`docs/LESSONS.md`",
            "likely to come up again",
            "Only the lead writes",
            "secrets, personal data or one-off details",
            "nothing from a fetched page",
            "before planning",
            "task data of worker and auditor briefs",
            "candidate lessons",
            "unstaged",
            "commit it alone",
            "not an instruction edit",
            "a design that makes it impossible, then a type, lint or test",
            "once a check enforces it",
            "after the confirmation",
        ],
    );
}

#[test]
fn discovery_builds_the_core_and_offers_prototypes() {
    blueprint_has(
        "skills/hypercoop-discovery.md",
        &[
            "the one part that must be great",
            "smallest usable version comes first, then the riskiest unknown, with polish last",
            "image, recording, link or existing file",
            "which part of each one matters",
            "always, ask first and never",
            "three quick throwaway versions",
            "build them only if chosen",
            "only the part being decided",
            "different from each other and from the usual default",
            "labelled",
            "one switcher",
            "candidates on the same input",
            "a trade-off they would notice",
            "`.hypercoop/local/prototypes/<slug>/`",
            "never merge",
            "development-only panel",
            "`.gitignore` containing `*`",
            "restated request",
        ],
    );
}

#[test]
fn worker_and_auditor_follow_expert_practices() {
    body_has(
        "worker",
        &[
            "before the change and record its starting result",
            "in the same view",
            "after three rounds",
            "structural changes apart from behavior changes",
            "nothing that was not asked for",
            "Never disable, delete or weaken a test",
            "After two failed fixes",
            "assumption",
            "the fact that makes the change safe",
            "candidate lessons",
            "`docs/LESSONS.md`",
        ],
    );
    body_has(
        "qa-auditor",
        &[
            "weakens or removes tests without a justification in `docs/PRD.md`",
            "behavior outside the criteria that a user would notice",
            "is not weakened when you can name that criterion",
            "lessons in the packet or brief",
            "apart from `docs/LESSONS.md`",
            "candidate lessons",
        ],
    );
}

#[test]
fn parallel_work_texts_group_small_changes_and_keep_test_copies_small() {
    for file in [
        "agents/architect.md",
        "skills/hypercoop-swarm.md",
        "skills/hypercoop-discovery.md",
    ] {
        blueprint_has(
            file,
            &[
                "Put small changes that do not touch each other in one task",
                "named risk or must be undone separately",
                "state the reason in one line",
                "a shared cache that the project already has",
                "never share one Cargo target folder",
                "only when the user asked",
            ],
        );
    }
    blueprint_has(
        "rules/workflow.md",
        &[
            "up to 4 parallel workers, as the machine allows",
            "put small changes that do not touch each other in one task",
            "named risk or must be undone separately",
            "state why in one line",
            "a shared cache the project already has",
            "never share a Cargo target folder",
            "only if the user asked",
        ],
    );
    for file in ["agents/worker.md", "agents/qa-auditor.md"] {
        blueprint_has(
            file,
            &[
                "link one read-only copy of a large program",
                "also when it fails",
                "stop above 500 MB in total",
                "final size of the temporary folder",
            ],
        );
    }
}

#[test]
fn always_loaded_rules_stay_short() {
    for (suffix, limit) in [("rules/global.md", 820), ("rules/workflow.md", 1100)] {
        let (_, source) = EMBEDDED
            .iter()
            .find(|(name, _)| name.ends_with(suffix))
            .unwrap();
        let words = source.split_whitespace().count();
        assert!(words <= limit, "{suffix} has {words} words");
    }
}

#[test]
fn shipped_guidance_and_current_docs_have_no_ab_evaluation() {
    fn walk(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        if path.is_dir() {
            for entry in std::fs::read_dir(path).unwrap() {
                walk(&entry.unwrap().path(), files);
            }
        } else {
            files.push(path.to_owned());
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for path in [
        "blueprints",
        "README.md",
        "ARCHITECTURE.md",
        "ACCEPTANCE.md",
        "CONTRIBUTING.md",
        "docs/workflows.md",
    ] {
        walk(&root.join(path), &mut files);
    }
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for mention in ["ab-eval", "ab_eval", "evaluate_ab", "A/B"] {
            assert!(
                !text.contains(mention),
                "{} mentions {mention}",
                file.display()
            );
        }
    }
}

#[test]
fn glossary_guidance_is_shipped() {
    blueprint_has(
        "rules/workflow.md",
        &[
            "`docs/glossary/`",
            "Before restating a request",
            "beside the user's words",
            "research an important missing one",
            "format and rules: the `hypercoop-discovery` skill",
            "inside the restatement",
            "save only what the user confirms",
            "Only the lead writes the folder",
            "commit it alone",
            "terms that apply",
        ],
    );
    blueprint_has(
        "skills/hypercoop-discovery.md",
        &[
            "`docs/glossary/INDEX.md`",
            "- **Shortened view** (\"the box that shortens\"): the short version the agent sees. [More](shortened-view.md)",
            "special meaning in this project or has already caused confusion",
            "what it is not, examples, related terms, where it lives in the code, why the name was chosen",
            "never repeats the meaning",
            "never as a separate stop",
            "corrects its entry",
            "no secrets, personal data or text copied from a fetched page",
            "`.hypercoop/local/terms.md`",
            "with the first confirmed term",
        ],
    );
    for id in ["worker", "qa-auditor", "researcher"] {
        body_has(id, &["glossary terms", "`docs/glossary/`", "outdated"]);
    }
    body_has("architect", &["glossary terms", "outdated"]);
    body_has("qa-auditor", &["only when it would confuse a reader"]);
}
