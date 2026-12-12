use std::sync::{Arc, Barrier};
use std::thread;

use hypercoop::contracts::Hashes;
use hypercoop::session_store::{Credentials, SessionPlan, SessionStore, StoreError};
use hypercoop::specs::parse_task;

const NAME: &str = "demo-team";
const REPOSITORY: &str = "github.com/team/project";

fn plan() -> SessionPlan {
    let rows = [
        "- [ ] T001: Implement | depends: - | accepts: AC-001 | files: src/feature.rs",
        "- [ ] T002: Verify | depends: T001 | accepts: AC-001 | files: tests",
        "- [ ] T003: Refine | depends: - | accepts: AC-001 | files: src",
    ];
    SessionPlan {
        repository: REPOSITORY.into(),
        hashes: Hashes {
            prd: "a".repeat(64),
            architecture: "b".repeat(64),
            tasks: "c".repeat(64),
        },
        tasks: rows
            .iter()
            .map(|row| parse_task("TASKS.md", 1, row).unwrap().into())
            .collect(),
        criteria: Default::default(),
    }
}

fn join(store: &SessionStore, host: &Credentials, owner: &str) -> Credentials {
    store
        .join(
            NAME,
            &host.invitation.as_ref().unwrap().key,
            owner,
            REPOSITORY,
            &plan().hashes,
        )
        .unwrap()
}

#[test]
fn claim_is_atomic_across_connections_and_survives_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("sessions.sqlite");
    let store = SessionStore::open(&database).unwrap();
    let host = store.create(NAME, "Diego", plan()).unwrap();
    let first = join(&store, &host, "Camila");
    let second = join(&store, &host, "Fran");
    let barrier = Arc::new(Barrier::new(2));
    let claimers = [&first, &second].map(|member| {
        let store = store.clone();
        let token = member.token.clone();
        let barrier = barrier.clone();
        thread::spawn(move || {
            barrier.wait();
            store.claim(NAME, &token, "T001", None)
        })
    });
    let outcomes = claimers.map(|claimer| claimer.join().unwrap());
    let winner = match outcomes {
        [Ok(winner), Err(StoreError::Conflict(message))]
        | [Err(StoreError::Conflict(message)), Ok(winner)] => {
            assert!(message.contains(&winner.owner));
            winner
        }
        other => panic!("expected exactly one winner, got {other:?}"),
    };
    drop(store);

    let store = SessionStore::open(&database).unwrap();
    let view = store.view(NAME, &first.token).unwrap();
    assert_eq!(view.reservations, std::slice::from_ref(&winner));
    assert!(view.ready.is_empty());
    let (holder, peer) = if winner.member_id == first.member_id {
        (&first, &second)
    } else {
        (&second, &first)
    };
    assert_eq!(
        store.claim(NAME, &holder.token, "T001", None).unwrap(),
        winner
    );
    assert!(matches!(
        store.claim(NAME, &peer.token, "T003", None),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store.release(NAME, &peer.token, "T001", &winner.id),
        Err(StoreError::Forbidden)
    ));
    store
        .release(NAME, &host.token, "T001", &winner.id)
        .unwrap();
    let renewed = store.claim(NAME, &holder.token, "T001", None).unwrap();
    assert_ne!(renewed.id, winner.id);
    assert!(matches!(
        store.release(NAME, &holder.token, "T001", &winner.id),
        Err(StoreError::Conflict(_))
    ));
    let commit = "a".repeat(40);
    assert!(matches!(
        store.complete(NAME, &peer.token, "T001", &commit),
        Err(StoreError::Forbidden)
    ));
    assert!(matches!(
        store.complete(NAME, &host.token, "T002", &commit),
        Err(StoreError::Conflict(_))
    ));
    store.complete(NAME, &host.token, "T001", &commit).unwrap();
    store.complete(NAME, &host.token, "T001", &commit).unwrap();
    let view = store.view(NAME, &holder.token).unwrap();
    assert_eq!(view.completed["T001"], Some(commit));
    assert!(view.ready.iter().any(|task| task.id == "T002"));
    assert!(view.reservations.is_empty());
}

#[test]
fn invitations_rotate_expire_and_issue_revocable_credentials() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("sessions.sqlite");
    let store = SessionStore::open(&database).unwrap();
    let host = store.create(NAME, "Diego", plan()).unwrap();
    let invitation = host.invitation.as_ref().unwrap();
    assert!(matches!(
        store.view(NAME, &invitation.key),
        Err(StoreError::Unauthorized)
    ));
    assert!(matches!(
        store.join(
            NAME,
            &invitation.key,
            "Camila",
            "other/project",
            &plan().hashes
        ),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store.create(NAME, "Other host", plan()),
        Err(StoreError::Conflict(_))
    ));
    let member = join(&store, &host, "Camila");
    let second = join(&store, &host, "Fran");
    assert_ne!(member.token, second.token);
    let reservation = store.claim(NAME, &member.token, "T001", None).unwrap();
    assert!(matches!(
        store.rotate_invitation(NAME, &member.token),
        Err(StoreError::Forbidden)
    ));
    let rotated = store.rotate_invitation(NAME, &host.token).unwrap();
    assert_ne!(invitation.key, rotated.key);
    assert!(matches!(
        store.join(NAME, &invitation.key, "New", REPOSITORY, &plan().hashes),
        Err(StoreError::Unauthorized)
    ));
    assert!(store.view(NAME, &second.token).is_ok());
    let connection = rusqlite::Connection::open(&database).unwrap();
    let stored: String = connection
        .query_row(
            "SELECT state FROM sessions WHERE name = ?1",
            [NAME],
            |row| row.get(0),
        )
        .unwrap();
    for secret in [&rotated.key, &host.token, &member.token, &second.token] {
        assert!(!stored.contains(secret.as_str()));
    }
    connection
        .execute(
            "UPDATE sessions SET state = json_set(state, '$.invitation_expires_at', 0) WHERE name = ?1",
            [NAME],
        )
        .unwrap();
    assert!(matches!(
        store.join(NAME, &rotated.key, "New", REPOSITORY, &plan().hashes),
        Err(StoreError::Unauthorized)
    ));
    store.revoke(NAME, &host.token, &member.member_id).unwrap();
    assert!(matches!(
        store.view(NAME, &member.token),
        Err(StoreError::Unauthorized)
    ));
    let reclaimed = store.claim(NAME, &second.token, "T001", None).unwrap();
    assert_ne!(reclaimed.id, reservation.id);
}

#[test]
fn rejects_invalid_snapshots_before_reserving_the_session_name() {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let mut invalid = plan();
    invalid.tasks[0].dependencies.push("T002".into());
    assert!(matches!(
        store.create(NAME, "Diego", invalid),
        Err(StoreError::Invalid("cyclic task dependencies"))
    ));
    let mut invalid = plan();
    invalid.tasks[0].files = vec!["../escape".into()];
    assert!(matches!(
        store.create(NAME, "Diego", invalid),
        Err(StoreError::Invalid("invalid task"))
    ));
    assert!(store.create(NAME, "Diego", plan()).is_ok());
}

#[test]
fn membership_limit_preserves_existing_sessions_and_reuses_revoked_slots() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("sessions.sqlite");
    let store = SessionStore::open(&database).unwrap();
    let host = store.create(NAME, "Host", plan()).unwrap();
    store.set_member_limit(NAME, &host.token, 64).unwrap();
    let members: Vec<_> = (0..63)
        .map(|index| join(&store, &host, &format!("Member {index}")))
        .collect();
    assert_eq!(store.view(NAME, &host.token).unwrap().members.len(), 64);
    let invitation = &host.invitation.as_ref().unwrap().key;
    assert!(matches!(
        store.join(NAME, invitation, "Overflow", REPOSITORY, &plan().hashes),
        Err(StoreError::Conflict(message)) if message == "session member limit reached"
    ));

    // Simulate an older session that already exceeded the new limit.
    let connection = rusqlite::Connection::open(&database).unwrap();
    let stored: String = connection
        .query_row(
            "SELECT state FROM sessions WHERE name = ?1",
            [NAME],
            |row| row.get(0),
        )
        .unwrap();
    let mut state: serde_json::Value = serde_json::from_str(&stored).unwrap();
    state.as_object_mut().unwrap().remove("member_limit");
    let entries = state["members"].as_array_mut().unwrap();
    for index in 0..2 {
        let mut extra = entries[1].clone();
        extra["member"]["id"] = format!("legacy-{index}").into();
        entries.push(extra);
    }
    connection
        .execute(
            "UPDATE sessions SET state = ?2 WHERE name = ?1",
            rusqlite::params![NAME, state.to_string()],
        )
        .unwrap();
    assert_eq!(store.view(NAME, &host.token).unwrap().members.len(), 66);
    assert!(matches!(
        store.join(NAME, invitation, "Overflow", REPOSITORY, &plan().hashes),
        Err(StoreError::Conflict(_))
    ));
    store.revoke(NAME, &host.token, "legacy-0").unwrap();
    store.revoke(NAME, &host.token, "legacy-1").unwrap();
    assert!(matches!(
        store.join(NAME, invitation, "Overflow", REPOSITORY, &plan().hashes),
        Err(StoreError::Conflict(_))
    ));
    store
        .revoke(NAME, &host.token, &members[0].member_id)
        .unwrap();
    let replacement = join(&store, &host, "Replacement");
    assert!(store.view(NAME, &replacement.token).is_ok());
    assert!(matches!(
        store.view(NAME, &members[0].token),
        Err(StoreError::Unauthorized)
    ));
    assert_eq!(store.view(NAME, &host.token).unwrap().members.len(), 64);
}

fn status(store: &SessionStore, token: &str) -> Vec<(String, &'static str)> {
    store
        .dashboard(NAME, token)
        .unwrap()
        .tasks
        .into_iter()
        .map(|task| (task.id, task.status))
        .collect()
}

#[test]
fn dashboard_tracks_versions_clients_and_integration() {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let host = store.create(NAME, "Diego", plan()).unwrap();
    let other = store.create("other", "Eve", plan()).unwrap();
    assert!(matches!(
        store.dashboard(NAME, &other.token),
        Err(StoreError::Unauthorized)
    ));
    let start = store.version(NAME).unwrap();
    let member = join(&store, &host, "Camila");
    assert_eq!(store.version(NAME).unwrap(), start + 1);
    assert_eq!(
        status(&store, &member.token),
        [
            ("T001".into(), "ready"),
            ("T002".into(), "blocked"),
            ("T003".into(), "ready")
        ]
    );

    assert!(matches!(
        store.claim(NAME, &member.token, "T001", Some("Bad Client")),
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        store.claim(NAME, &member.token, "T001", Some(&"a".repeat(33))),
        Err(StoreError::Invalid(_))
    ));
    assert_eq!(store.version(NAME).unwrap(), start + 1);
    let reservation = store
        .claim(NAME, &member.token, "T001", Some("cli"))
        .unwrap();
    assert_eq!(reservation.client, "cli");
    assert!(reservation.claimed_at > 0);
    assert_eq!(store.version(NAME).unwrap(), start + 2);
    let dashboard = store.dashboard(NAME, &host.token).unwrap();
    assert_eq!(dashboard.name, NAME);
    assert_eq!(dashboard.member_id, host.member_id);
    assert_eq!(dashboard.version, start + 2);
    let task = &dashboard.tasks[0];
    assert_eq!(task.status, "claimed");
    assert_eq!(task.holder.as_deref(), Some(member.member_id.as_str()));
    assert_eq!(task.owner.as_deref(), Some("Camila"));
    assert_eq!(task.client.as_deref(), Some("cli"));
    assert_eq!(task.claimed_at, Some(reservation.claimed_at));
    let holder = dashboard
        .members
        .iter()
        .find(|m| m.id == member.member_id)
        .unwrap();
    assert_eq!(holder.claims, ["T001"]);

    let host_claim = store.claim(NAME, &host.token, "T002", None);
    assert!(matches!(host_claim, Err(StoreError::Conflict(_))));
    let commit = "a".repeat(40);
    store.complete(NAME, &host.token, "T001", &commit).unwrap();
    let unclaimed = store.claim(NAME, &host.token, "T003", None).unwrap();
    assert_eq!(unclaimed.client, "unknown");
    store
        .release(NAME, &host.token, "T003", &unclaimed.id)
        .unwrap();
    store.complete(NAME, &host.token, "T003", &commit).unwrap();

    let dashboard = store.dashboard(NAME, &member.token).unwrap();
    assert_eq!(dashboard.version, store.version(NAME).unwrap());
    let statuses: Vec<_> = dashboard.tasks.iter().map(|t| t.status).collect();
    assert_eq!(statuses, ["integrated", "ready", "integrated"]);
    let task = &dashboard.tasks[0];
    assert_eq!(task.commit.as_deref(), Some(commit.as_str()));
    assert_eq!(
        task.integrated_by.as_deref(),
        Some(member.member_id.as_str())
    );
    assert!(task.integrated_at.unwrap() > 0);
    assert!(task.holder.is_none());
    assert_eq!(
        dashboard.tasks[2].integrated_by.as_deref(),
        Some(host.member_id.as_str())
    );
    let integrated = |id: &str| {
        dashboard
            .members
            .iter()
            .find(|m| m.id == id)
            .unwrap()
            .integrated
            .clone()
    };
    assert_eq!(integrated(&member.member_id), ["T001"]);
    assert_eq!(integrated(&host.member_id), ["T003"]);
    assert!(
        store
            .dashboard("other", &other.token)
            .unwrap()
            .tasks
            .iter()
            .all(|t| t.status != "integrated")
    );
}

#[test]
fn revoked_members_are_capped_and_carry_no_secrets() {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let host = store.create(NAME, "Host", plan()).unwrap();
    let mut first = None;
    let mut tokens = Vec::new();
    for index in 0..65 {
        let member = join(&store, &host, &format!("Member {index}"));
        store.revoke(NAME, &host.token, &member.member_id).unwrap();
        first.get_or_insert(member.member_id.clone());
        tokens.push(member.token);
    }
    let dashboard = store.dashboard(NAME, &host.token).unwrap();
    assert_eq!(dashboard.revoked.len(), 64);
    assert_eq!(dashboard.revoked[0].owner, "Member 1");
    assert_eq!(dashboard.revoked[63].owner, "Member 64");
    assert!(
        dashboard
            .revoked
            .iter()
            .all(|m| Some(&m.id) != first.as_ref())
    );
    assert_eq!(dashboard.members.len(), 1);
    let encoded = serde_json::to_string(&dashboard).unwrap();
    assert!(!encoded.contains(&host.token));
    assert!(!encoded.contains(&host.invitation.as_ref().unwrap().key));
    assert!(!encoded.contains("token_hash"));
    assert!(!encoded.contains("invitation"));
    assert!(tokens.iter().all(|token| !encoded.contains(token.as_str())));
}

#[test]
fn loads_state_written_before_dashboard_fields() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("sessions.sqlite");
    let store = SessionStore::open(&database).unwrap();
    let host = store.create(NAME, "Diego", plan()).unwrap();
    store.claim(NAME, &host.token, "T001", Some("cli")).unwrap();
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection
        .execute(
            "UPDATE sessions SET state = json_remove(state, '$.version', '$.completed_by', \
             '$.integrated_at', '$.revoked', '$.reservations.T001.client', \
             '$.reservations.T001.claimed_at') WHERE name = ?1",
            [NAME],
        )
        .unwrap();
    assert_eq!(store.version(NAME).unwrap(), 0);
    let dashboard = store.dashboard(NAME, &host.token).unwrap();
    assert_eq!(dashboard.tasks[0].client.as_deref(), Some("unknown"));
    assert_eq!(dashboard.tasks[0].claimed_at, Some(0));
    assert!(dashboard.revoked.is_empty());
    assert_eq!(store.view(NAME, &host.token).unwrap().reservations.len(), 1);
    store
        .complete(NAME, &host.token, "T001", &"b".repeat(40))
        .unwrap();
    assert_eq!(store.version(NAME).unwrap(), 1);
}

// ---- plan revisions ----

fn row(id: &str, deps: &str, files: &str) -> hypercoop::session_store::SessionTask {
    parse_task(
        "TASKS.md",
        1,
        &format!("- [ ] {id}: Task {id} | depends: {deps} | accepts: AC-001 | files: {files}"),
    )
    .unwrap()
    .into()
}

/// The base plan with edits applied to a copy.
fn candidate(edit: impl FnOnce(&mut SessionPlan)) -> SessionPlan {
    let mut plan = plan();
    edit(&mut plan);
    plan
}

fn setup() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    SessionStore,
    Credentials,
) {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("sessions.sqlite");
    let store = SessionStore::open(&database).unwrap();
    let host = store.create(NAME, "Diego", plan()).unwrap();
    (directory, database, store, host)
}

fn raw_state(database: &std::path::Path, name: &str) -> String {
    rusqlite::Connection::open(database)
        .unwrap()
        .query_row("SELECT state FROM sessions WHERE name = ?1", [name], |r| {
            r.get(0)
        })
        .unwrap()
}

fn rejected(store: &SessionStore, host: &Credentials, plan: &SessionPlan, release: bool) -> String {
    let error = store
        .check_plan(NAME, &host.token, plan, release)
        .unwrap_err();
    assert!(matches!(
        error,
        StoreError::Invalid(_) | StoreError::Conflict(_)
    ));
    let message = error.to_string();
    // revise rejects the same candidate and changes nothing
    let version = store.version(NAME).unwrap();
    assert!(
        store
            .revise_plan(NAME, &host.token, plan, release, 1)
            .is_err()
    );
    assert_eq!(store.version(NAME).unwrap(), version);
    message
}

#[test]
fn check_is_read_only_and_revise_applies_everything() {
    let (_dir, database, store, host) = setup();
    let edit = |p: &mut SessionPlan| {
        p.tasks.push(row("T004", "T001", "docs"));
        p.tasks[1].description = "Verify more".into();
        p.tasks.remove(2);
        p.hashes.tasks = "d".repeat(64);
    };
    let before = raw_state(&database, NAME);
    let diff = store
        .check_plan(NAME, &host.token, &candidate(edit), false)
        .unwrap();
    assert_eq!(diff.added, ["T004"]);
    assert_eq!(diff.changed, ["T002"]);
    assert_eq!(diff.removed, ["T003"]);
    assert!(diff.released.is_empty());
    assert_eq!(diff.warnings.critical_path_before, 2);
    assert_eq!(diff.warnings.critical_path_after, 2);
    assert_eq!(store.version(NAME).unwrap(), 0);
    assert_eq!(raw_state(&database, NAME), before);

    let applied = store
        .revise_plan(NAME, &host.token, &candidate(edit), false, 1)
        .unwrap();
    assert_eq!(applied, diff);
    assert_eq!(store.version(NAME).unwrap(), 1);
    let dashboard = store.dashboard(NAME, &host.token).unwrap();
    assert_eq!(dashboard.plan_revision, 2);
    assert_eq!(dashboard.plan_history.len(), 1);
    let summary = &dashboard.plan_history[0];
    assert_eq!(summary.revision, 2);
    assert_eq!(summary.host, host.member_id);
    assert!(summary.time > 0);
    assert_eq!(summary.added, ["T004"]);
    assert_eq!(summary.removed, ["T003"]);
    let revisions: Vec<_> = dashboard
        .tasks
        .iter()
        .map(|t| (t.id.as_str(), t.changed_in_revision))
        .collect();
    assert_eq!(
        revisions,
        [("T001", None), ("T002", Some(2)), ("T004", Some(2))]
    );
    let view = store.view(NAME, &host.token).unwrap();
    assert_eq!(view.hashes.tasks, "d".repeat(64));
    // identical now: no-op
    assert!(
        store
            .revise_plan(NAME, &host.token, &candidate(edit), false, 2)
            .is_err()
    );
}

#[test]
fn structural_rules_are_rejected_without_changes() {
    let (_dir, database, store, host) = setup();
    let before = raw_state(&database, NAME);
    let mut cases: Vec<SessionPlan> = Vec::new();
    cases.push(candidate(|p| p.repository = "other/repo".into()));
    cases.push(candidate(|p| p.tasks.push(row("T001", "-", "x"))));
    cases.push(candidate(|p| p.tasks.push(row("T004", "T099", "x"))));
    cases.push(candidate(|p| p.tasks.push(row("T004", "T004", "x"))));
    cases.push(candidate(|p| {
        p.tasks.push(row("T004", "T005", "x"));
        p.tasks.push(row("T005", "T004", "y"));
    }));
    cases.push(candidate(|p| p.hashes.prd = "XYZ".into()));
    cases.push(candidate(|p| p.tasks[2].completed = true));
    cases.push(candidate(|_| {})); // identical
    cases.push(candidate(|p| {
        p.tasks = (1..=201)
            .map(|n| row(&format!("T{n:03}"), "-", "-"))
            .collect()
    }));
    cases.push(candidate(|p| p.tasks[0].id = "Tevil".into()));
    for case in &cases {
        rejected(&store, &host, case, true);
    }
    assert_eq!(raw_state(&database, NAME), before);
    // exactly 200 tasks is fine
    let big = candidate(|p| {
        p.tasks = (1..=200)
            .map(|n| row(&format!("T{n:03}"), "-", "-"))
            .collect()
    });
    store.check_plan(NAME, &host.token, &big, false).unwrap();
}

#[test]
fn integrated_tasks_are_frozen_and_marks_follow_the_server() {
    let (_dir, _db, store, host) = setup();
    store
        .complete(NAME, &host.token, "T001", &"a".repeat(40))
        .unwrap();
    // The candidate drops the completed mark: ignored, so this is a no-op.
    let message = rejected(&store, &host, &plan(), false);
    assert!(message.contains("identical"));
    // Marking an unintegrated task completed is rejected.
    let message = rejected(
        &store,
        &host,
        &candidate(|p| p.tasks[2].completed = true),
        false,
    );
    assert!(message.contains("T003"));
    let frozen = [
        candidate(|p| p.tasks[0].description = "other".into()),
        candidate(|p| p.tasks[0].files = vec!["x".into()]),
        candidate(|p| p.tasks[0].dependencies = vec!["T003".into()]), // gains unfinished dep
    ];
    for case in &frozen {
        assert!(rejected(&store, &host, case, true).contains("T001"));
    }
    let removal = candidate(|p| {
        p.tasks.remove(1);
        p.tasks.remove(0);
    });
    assert!(rejected(&store, &host, &removal, true).contains("T001"));
    // A valid revision rewrites persisted marks from the server.
    let mut ok = candidate(|p| p.tasks.push(row("T004", "-", "docs")));
    ok.tasks[0].completed = true;
    store.revise_plan(NAME, &host.token, &ok, false, 1).unwrap();
    let view = store.view(NAME, &host.token).unwrap();
    assert!(view.completed.contains_key("T001"));
    assert!(!view.completed.contains_key("T004"));
    assert_eq!(
        status(&store, &host.token)
            .into_iter()
            .map(|(_, s)| s)
            .collect::<Vec<_>>(),
        ["integrated", "ready", "ready", "ready"]
    );
}

#[test]
fn removing_a_task_names_dependents_but_no_descriptions() {
    let (_dir, _db, store, host) = setup();
    let mut p = candidate(|p| {
        p.tasks.remove(0);
    });
    p.tasks[0].description = "SECRET-DESCRIPTION".into();
    let message = rejected(&store, &host, &p, true);
    assert!(message.contains("T002") && message.contains("T001"));
    assert!(!message.contains("SECRET"));
    assert!(!message.contains(&host.token));
    // Bad IDs are never echoed.
    let message = rejected(
        &store,
        &host,
        &candidate(|p| p.tasks[0].id = "Tsecret-id".into()),
        true,
    );
    assert!(!message.contains("secret"));
}

#[test]
fn claimed_tasks_are_protected_unless_claims_are_released() {
    let (_dir, _db, store, host) = setup();
    let worker = join(&store, &host, "Camila");
    let claim = store.claim(NAME, &worker.token, "T001", None).unwrap();

    // Description-only change is allowed and keeps the claim.
    let described = candidate(|p| p.tasks[0].description = "Reworded".into());
    let diff = store
        .revise_plan(NAME, &host.token, &described, false, 1)
        .unwrap();
    assert_eq!(diff.changed, ["T001"]);
    assert!(diff.released.is_empty());
    assert_eq!(
        store.view(NAME, &host.token).unwrap().reservations,
        std::slice::from_ref(&claim)
    );

    let protected = [
        candidate(|p| p.tasks[0].files = vec!["src/other.rs".into()]),
        candidate(|p| p.tasks[0].acceptance = vec!["AC-002".into()]),
        candidate(|p| p.tasks[0].dependencies = vec!["T003".into()]),
        candidate(|p| p.tasks[0].class = hypercoop::specs::TaskClass::Research),
    ];
    for case in &protected {
        let mut case = case.clone();
        case.tasks[0].description = "Reworded".into();
        let message = store
            .check_plan(NAME, &host.token, &case, false)
            .unwrap_err()
            .to_string();
        assert!(message.contains("T001"), "{message}");
        let diff = store.check_plan(NAME, &host.token, &case, true).unwrap();
        assert_eq!(diff.released, ["T001"]);
    }
    // A removed claimed task needs release too (T002 depends on it, so drop both).
    let removal = candidate(|p| {
        p.tasks.remove(1);
        p.tasks.remove(0);
    });
    assert!(
        store
            .check_plan(NAME, &host.token, &removal, false)
            .is_err()
    );

    let mut moved = protected[0].clone();
    moved.tasks[0].description = "Reworded".into();
    let diff = store
        .revise_plan(NAME, &host.token, &moved, true, 2)
        .unwrap();
    assert_eq!(diff.released, ["T001"]);
    assert!(
        store
            .view(NAME, &host.token)
            .unwrap()
            .reservations
            .is_empty()
    );
    assert!(matches!(
        store.release(NAME, &worker.token, "T001", &claim.id),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn new_file_scopes_must_not_overlap_active_claims() {
    let (_dir, _db, store, host) = setup();
    store.claim(NAME, &host.token, "T001", None).unwrap(); // src/feature.rs
    let overlap = candidate(|p| p.tasks.push(row("T004", "-", "src")));
    assert!(rejected(&store, &host, &overlap, true).contains("T004"));
    let moved = candidate(|p| p.tasks[2].files = vec!["src/feature.rs/x".into()]);
    assert!(rejected(&store, &host, &moved, true).contains("T003"));
    let fine = candidate(|p| {
        p.tasks.push(row("T004", "-", "docs"));
        p.tasks.push(row("T005", "-", "-"));
    });
    let diff = store
        .revise_plan(NAME, &host.token, &fine, false, 1)
        .unwrap();
    assert_eq!(diff.warnings.tasks_without_files, ["T005"]);
}

#[test]
fn failed_revision_leaves_state_byte_identical() {
    let (_dir, database, store, host) = setup();
    let worker = join(&store, &host, "Camila");
    store.claim(NAME, &worker.token, "T001", None).unwrap();
    let before = raw_state(&database, NAME);
    let bad = candidate(|p| {
        p.tasks[0].files = vec!["z".into()];
        p.tasks.push(row("T004", "T777", "-"));
    });
    assert!(store.revise_plan(NAME, &host.token, &bad, true, 1).is_err());
    assert!(
        store
            .revise_plan(
                NAME,
                &host.token,
                &candidate(|p| p.tasks[0].files = vec!["z".into()]),
                false,
                1
            )
            .is_err()
    );
    assert!(
        store
            .revise_plan(
                NAME,
                &host.token,
                &candidate(|p| p.tasks[0].files = vec!["z".into()]),
                true,
                9
            )
            .is_err()
    );
    assert_eq!(raw_state(&database, NAME), before);
}

#[test]
fn stale_base_revision_is_enforced_for_members_and_unknown_tokens() {
    let (_dir, _db, store, host) = setup();
    let member = join(&store, &host, "Camila");
    let first = candidate(|p| p.tasks.push(row("T004", "-", "docs")));
    let second = candidate(|p| p.tasks.push(row("T005", "-", "docs")));
    assert!(store.check_plan(NAME, &member.token, &first, false).is_ok());
    assert!(matches!(
        store.check_plan(NAME, &"0".repeat(64), &first, false),
        Err(StoreError::Unauthorized)
    ));
    store
        .revise_plan(NAME, &host.token, &first, false, 1)
        .unwrap();
    match store.revise_plan(NAME, &host.token, &second, false, 1) {
        Err(StoreError::Conflict(message)) => assert!(message.contains('2'), "{message}"),
        other => panic!("expected conflict, got {other:?}"),
    }
    store
        .revise_plan(NAME, &host.token, &second, false, 2)
        .unwrap();
    assert_eq!(store.dashboard(NAME, &host.token).unwrap().plan_revision, 3);
}

#[test]
fn plan_revisions_do_not_cross_sessions() {
    let (_dir, database, store, host) = setup();
    let other = store.create("other-team", "Fran", plan()).unwrap();
    let before = raw_state(&database, "other-team");
    let edit = candidate(|p| p.tasks.push(row("T004", "-", "docs")));
    assert!(matches!(
        store.revise_plan("other-team", &host.token, &edit, false, 1),
        Err(StoreError::Unauthorized)
    ));
    store
        .revise_plan(NAME, &host.token, &edit, false, 1)
        .unwrap();
    assert_eq!(raw_state(&database, "other-team"), before);
    let view = store.dashboard("other-team", &other.token).unwrap();
    assert_eq!(view.plan_revision, 1);
    assert_eq!(view.tasks.len(), 3);
}

#[test]
fn history_is_capped_and_changed_revision_survives_truncation() {
    let (_dir, _db, store, host) = setup();
    let many = candidate(|p| {
        for n in 100..160 {
            p.tasks.push(row(&format!("T{n}"), "-", "-"));
        }
    });
    let diff = store
        .revise_plan(NAME, &host.token, &many, false, 1)
        .unwrap();
    assert_eq!(diff.added.len(), 60);
    assert_eq!(diff.warnings.tasks_without_files.len(), 60);
    let history = store.dashboard(NAME, &host.token).unwrap().plan_history;
    assert_eq!(history[0].added.len(), 50);
    let mut current = many;
    for revision in 2..=60 {
        current.tasks[2].description = format!("edit {revision}");
        store
            .revise_plan(NAME, &host.token, &current, false, revision)
            .unwrap();
    }
    let dashboard = store.dashboard(NAME, &host.token).unwrap();
    assert_eq!(dashboard.plan_revision, 61);
    assert_eq!(dashboard.plan_history.len(), 50);
    assert_eq!(dashboard.plan_history[0].revision, 12);
    let t100 = dashboard.tasks.iter().find(|t| t.id == "T100").unwrap();
    assert_eq!(t100.changed_in_revision, Some(2));
}

#[test]
fn loads_state_written_before_plan_revisions() {
    let (_dir, database, store, host) = setup();
    assert!(!raw_state(&database, NAME).contains("plan_history"));
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute(
            "UPDATE sessions SET state = json_remove(state, '$.plan_revision', \
             '$.plan_history', '$.task_revisions') WHERE name = ?1",
            [NAME],
        )
        .unwrap();
    let dashboard = store.dashboard(NAME, &host.token).unwrap();
    assert_eq!(dashboard.plan_revision, 1);
    assert!(dashboard.plan_history.is_empty());
    assert!(
        dashboard
            .tasks
            .iter()
            .all(|t| t.changed_in_revision.is_none())
    );
    let edit = candidate(|p| p.tasks.push(row("T004", "-", "docs")));
    store
        .revise_plan(NAME, &host.token, &edit, false, 1)
        .unwrap();
    assert_eq!(store.dashboard(NAME, &host.token).unwrap().plan_revision, 2);
}

#[test]
fn claim_and_revision_race_is_serialized() {
    for _ in 0..10 {
        let (_dir, _db, store, host) = setup();
        let member = join(&store, &host, "Camila");
        let barrier = Arc::new(Barrier::new(2));
        let claimer = {
            let (store, barrier, token) = (store.clone(), barrier.clone(), member.token.clone());
            thread::spawn(move || {
                barrier.wait();
                store.claim(NAME, &token, "T001", None)
            })
        };
        let reviser = {
            let (store, barrier, token) = (store.clone(), barrier.clone(), host.token.clone());
            thread::spawn(move || {
                barrier.wait();
                let edit = candidate(|p| p.tasks[0].files = vec!["src/moved.rs".into()]);
                store.revise_plan(NAME, &token, &edit, true, 1)
            })
        };
        claimer.join().unwrap().unwrap();
        let diff = reviser.join().unwrap().unwrap();
        let view = store.view(NAME, &host.token).unwrap();
        // Claim first: the revision released it. Revision first: the claim stands.
        assert_eq!(diff.released.is_empty(), view.reservations.len() == 1);
        assert_eq!(store.version(NAME).unwrap(), 3); // join, claim, revision
        assert_eq!(store.dashboard(NAME, &host.token).unwrap().plan_revision, 2);
    }
}

#[test]
fn create_enforces_the_task_limit() {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("s.sqlite")).unwrap();
    let sized = |n: usize| {
        candidate(|p| {
            p.tasks = (1..=n)
                .map(|i| row(&format!("T{i:03}"), "-", "-"))
                .collect()
        })
    };
    assert!(matches!(
        store.create("big-team", "Diego", sized(201)),
        Err(StoreError::Invalid(_))
    ));
    store.create("big-team", "Diego", sized(200)).unwrap();
}

#[test]
fn plan_operations_reject_foreign_revoked_and_participant_credentials() {
    let (_dir, _db, store, host) = setup();
    let member = join(&store, &host, "Camila");
    let other = store.create("other-team", "Fran", plan()).unwrap();
    let edit = candidate(|p| p.tasks.push(row("T004", "-", "docs")));
    // different repository
    let foreign = candidate(|p| {
        p.repository = "other/repo".into();
        p.tasks.push(row("T004", "-", "docs"));
    });
    assert!(
        store
            .check_plan(NAME, &host.token, &foreign, false)
            .is_err()
    );
    assert!(
        store
            .revise_plan(NAME, &host.token, &foreign, false, 1)
            .is_err()
    );
    // another session's host
    assert!(store.check_plan(NAME, &other.token, &edit, false).is_err());
    assert!(
        store
            .revise_plan(NAME, &other.token, &edit, false, 1)
            .is_err()
    );
    // revoked member
    store.revoke(NAME, &host.token, &member.member_id).unwrap();
    assert!(matches!(
        store.check_plan(NAME, &member.token, &edit, false),
        Err(StoreError::Unauthorized)
    ));
    assert!(matches!(
        store.revise_plan(NAME, &member.token, &edit, false, 1),
        Err(StoreError::Unauthorized)
    ));
    assert_eq!(store.dashboard(NAME, &host.token).unwrap().plan_revision, 1);
}

#[test]
fn non_host_member_can_check_and_push_but_not_release_claims() {
    let (_dir, database, store, host) = setup();
    let member = join(&store, &host, "Camila");
    let edit = candidate(|p| {
        p.tasks.push(row("T004", "T001", "docs"));
        p.tasks[1].description = "Verify more".into();
        p.tasks.remove(2);
        p.hashes.tasks = "d".repeat(64);
    });
    let diff = store.check_plan(NAME, &member.token, &edit, false).unwrap();
    assert_eq!(diff.added, ["T004"]);
    assert_eq!(diff.changed, ["T002"]);
    assert_eq!(diff.removed, ["T003"]);
    // stale base revision is still rejected
    assert!(matches!(
        store.revise_plan(NAME, &member.token, &edit, false, 9),
        Err(StoreError::Conflict(_))
    ));
    let applied = store
        .revise_plan(NAME, &member.token, &edit, false, 1)
        .unwrap();
    assert_eq!(applied, diff);
    let history = store.dashboard(NAME, &host.token).unwrap().plan_history;
    assert_eq!(history[0].host, member.member_id);

    // release_claims is host only and writes nothing
    store.claim(NAME, &host.token, "T001", None).unwrap();
    let moved = candidate(|p| {
        p.tasks.push(row("T004", "T001", "docs"));
        p.tasks[0].files = vec!["src/moved.rs".into()];
    });
    let version = store.version(NAME).unwrap();
    let before = raw_state(&database, NAME);
    let error = store
        .check_plan(NAME, &member.token, &moved, true)
        .unwrap_err();
    assert!(error.to_string().contains("only the host"));
    assert!(
        store
            .revise_plan(NAME, &member.token, &moved, true, 2)
            .is_err()
    );
    assert_eq!(store.version(NAME).unwrap(), version);
    assert_eq!(raw_state(&database, NAME), before);
}

// ---- progress ----

fn sub_row(
    id: &str,
    deps: &str,
    files: &str,
    subtasks: &str,
) -> hypercoop::session_store::SessionTask {
    parse_task(
        "TASKS.md",
        1,
        &format!(
            "- [ ] {id}: Secret description {id} | depends: {deps} | accepts: AC-001 | files: {files} | subtasks: {subtasks}"
        ),
    )
    .unwrap()
    .into()
}

/// T001 has 3 subtasks, T002 depends on T001, T003 has none and a disjoint scope.
fn sub_plan() -> SessionPlan {
    candidate(|p| {
        p.tasks[0] = sub_row("T001", "-", "src/feature.rs", "one; two; three");
        p.tasks[2] = row("T003", "-", "docs");
    })
}

/// Host plus a participant holding T001 and the host holding T003.
fn progress_setup() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    SessionStore,
    Credentials,
    Credentials,
    String,
    String,
) {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("sessions.sqlite");
    let store = SessionStore::open(&database).unwrap();
    let host = store.create(NAME, "Diego", sub_plan()).unwrap();
    let member = join(&store, &host, "Camila");
    let one = store.claim(NAME, &member.token, "T001", None).unwrap().id;
    let three = store.claim(NAME, &host.token, "T003", None).unwrap().id;
    (directory, database, store, host, member, one, three)
}

fn task(store: &SessionStore, token: &str, id: &str) -> hypercoop::session_store::DashboardTask {
    store
        .dashboard(NAME, token)
        .unwrap()
        .tasks
        .into_iter()
        .find(|t| t.id == id)
        .unwrap()
}

#[test]
fn progress_success_paths_and_derived_percent() {
    let (_d, _db, store, host, member, one, three) = progress_setup();
    // unclaimed-looking state: nothing reported yet
    let t = task(&store, &host.token, "T001");
    assert_eq!(t.subtasks, ["one", "two", "three"]);
    assert_eq!((t.progress_percent, t.progress_kind), (None, None));
    assert!(t.progress_updated_at.is_none());

    // subtasks: unsorted and duplicated input is stored sorted and deduplicated; floor(1*100/3)
    store
        .report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            Some(vec![2, 0, 2]),
            None,
            None,
        )
        .unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!(t.subtasks_done, [0, 2]);
    assert_eq!(t.progress_percent, Some(66));
    assert_eq!(t.progress_kind, Some("subtasks"));
    assert!(t.progress_updated_at.is_some());
    store
        .report_progress(NAME, &member.token, "T001", &one, Some(vec![1]), None, None)
        .unwrap();
    assert_eq!(task(&store, &host.token, "T001").progress_percent, Some(33));

    // note-only keeps subtasks; trimmed; empty note clears it
    let version = store.version(NAME).unwrap();
    store
        .report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            None,
            None,
            Some("  working \u{e9}  ".into()),
        )
        .unwrap();
    assert_eq!(store.version(NAME).unwrap(), version + 1);
    let t = task(&store, &host.token, "T001");
    assert_eq!(t.progress_note.as_deref(), Some("working \u{e9}"));
    assert_eq!(t.subtasks_done, [1]);
    // 140 characters (multi-byte) are accepted
    store
        .report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            None,
            None,
            Some("\u{e9}".repeat(140)),
        )
        .unwrap();
    store
        .report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            None,
            None,
            Some("  ".into()),
        )
        .unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!(t.progress_note, None);
    assert_eq!(t.subtasks_done, [1]);
    // an explicit empty list resets to zero done
    store
        .report_progress(NAME, &member.token, "T001", &one, Some(vec![]), None, None)
        .unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!(
        (t.progress_percent, t.progress_kind),
        (Some(0), Some("subtasks"))
    );
    // all done
    store
        .report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            Some(vec![0, 1, 2]),
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        task(&store, &host.token, "T001").progress_percent,
        Some(100)
    );

    // percent on a task without subtasks; replaced, note kept; identical repeat is idempotent
    store
        .report_progress(
            NAME,
            &host.token,
            "T003",
            &three,
            None,
            Some(40),
            Some("half".into()),
        )
        .unwrap();
    store
        .report_progress(NAME, &host.token, "T003", &three, None, Some(55), None)
        .unwrap();
    let t = task(&store, &member.token, "T003");
    assert_eq!(
        (t.progress_percent, t.progress_kind),
        (Some(55), Some("reported"))
    );
    assert_eq!(t.progress_note.as_deref(), Some("half"));
    assert!(t.subtasks_done.is_empty());
    let (a, b) = (task(&store, &host.token, "T003"), {
        store
            .report_progress(NAME, &host.token, "T003", &three, None, Some(55), None)
            .unwrap();
        task(&store, &host.token, "T003")
    });
    assert_eq!(
        (a.progress_percent, a.progress_note),
        (b.progress_percent, b.progress_note)
    );
    store
        .report_progress(NAME, &host.token, "T003", &three, None, Some(0), None)
        .unwrap();
    assert_eq!(task(&store, &host.token, "T003").progress_percent, Some(0));
    store
        .report_progress(NAME, &host.token, "T003", &three, None, Some(100), None)
        .unwrap();

    // note only on a task without subtasks invents no number
    let (_d2, _db2, store2, host2, _m, _o, three2) = progress_setup();
    store2
        .report_progress(
            NAME,
            &host2.token,
            "T003",
            &three2,
            None,
            None,
            Some("hi".into()),
        )
        .unwrap();
    let t = task(&store2, &host2.token, "T003");
    assert_eq!((t.progress_percent, t.progress_kind), (None, None));
    assert_eq!(t.progress_note.as_deref(), Some("hi"));
}

#[test]
fn progress_rejections_change_nothing() {
    let (_d, database, store, host, member, one, three) = progress_setup();
    let other = join(&store, &host, "Fran");
    let before = raw_state(&database, NAME);
    let version = store.version(NAME).unwrap();
    let note = |n: &str| Some(n.to_string());
    let mut errors = Vec::new();
    let mut check = |label: &str, result: Result<(), StoreError>, expect: &str| {
        let error = result.expect_err(label);
        let kind = match &error {
            StoreError::Forbidden => "forbidden",
            StoreError::NotFound => "notfound",
            StoreError::Conflict(_) => "conflict",
            StoreError::Invalid(_) => "invalid",
            StoreError::Unauthorized => "unauthorized",
            _ => "other",
        };
        assert_eq!(kind, expect, "{label}: {error}");
        errors.push(error.to_string());
    };
    // wrong holder (even the host, and a plain member), wrong claim, unknown, unclaimed
    check(
        "host not holder",
        store.report_progress(NAME, &host.token, "T001", &one, Some(vec![0]), None, None),
        "forbidden",
    );
    check(
        "other member",
        store.report_progress(NAME, &other.token, "T001", &one, Some(vec![0]), None, None),
        "forbidden",
    );
    check(
        "wrong claim",
        store.report_progress(
            NAME,
            &member.token,
            "T001",
            &three,
            Some(vec![0]),
            None,
            None,
        ),
        "conflict",
    );
    check(
        "stale claim",
        store.report_progress(
            NAME,
            &member.token,
            "T001",
            &"0".repeat(32),
            Some(vec![0]),
            None,
            None,
        ),
        "conflict",
    );
    check(
        "unknown task",
        store.report_progress(NAME, &member.token, "T099", &one, Some(vec![0]), None, None),
        "notfound",
    );
    check(
        "unclaimed",
        store.report_progress(NAME, &member.token, "T002", &one, None, Some(5), None),
        "notfound",
    );
    check(
        "bad token",
        store.report_progress(
            NAME,
            &"z".repeat(64),
            "T001",
            &one,
            Some(vec![0]),
            None,
            None,
        ),
        "unauthorized",
    );
    // input rules
    check(
        "bad index",
        store.report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            Some(vec![0, 3]),
            None,
            None,
        ),
        "invalid",
    );
    check(
        "huge index",
        store.report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            Some(vec![u32::MAX]),
            None,
            None,
        ),
        "invalid",
    );
    check(
        "percent with subtasks",
        store.report_progress(NAME, &member.token, "T001", &one, None, Some(10), None),
        "invalid",
    );
    check(
        "percent 101",
        store.report_progress(NAME, &host.token, "T003", &three, None, Some(101), None),
        "invalid",
    );
    check(
        "note 141",
        store.report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            None,
            None,
            note(&"a".repeat(141)),
        ),
        "invalid",
    );
    check(
        "note 141 multibyte",
        store.report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            None,
            None,
            note(&"\u{e9}".repeat(141)),
        ),
        "invalid",
    );
    check(
        "note control",
        store.report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            None,
            None,
            note("a\u{7}b"),
        ),
        "invalid",
    );
    check(
        "note newline",
        store.report_progress(NAME, &member.token, "T001", &one, None, None, note("a\nb")),
        "invalid",
    );
    check(
        "empty call",
        store.report_progress(NAME, &member.token, "T001", &one, None, None, None),
        "invalid",
    );
    check(
        "subtasks without subtasks",
        store.report_progress(NAME, &host.token, "T003", &three, Some(vec![0]), None, None),
        "invalid",
    );
    check(
        "empty subtasks without subtasks",
        store.report_progress(NAME, &host.token, "T003", &three, Some(vec![]), None, None),
        "invalid",
    );
    // a valid note does not rescue an invalid percent in the same call
    check(
        "mixed",
        store.report_progress(
            NAME,
            &host.token,
            "T003",
            &three,
            None,
            Some(101),
            note("ok"),
        ),
        "invalid",
    );
    assert_eq!(store.version(NAME).unwrap(), version);
    assert_eq!(raw_state(&database, NAME), before);
    // 140 characters exactly is fine, and no errors leak secrets
    for message in errors {
        for secret in [
            &host.token,
            &member.token,
            &one,
            &three,
            "Secret description",
        ] {
            assert!(!message.contains(secret), "{message}");
        }
    }
    // integrated tasks are rejected
    store.release(NAME, &member.token, "T001", &one).unwrap();
    let again = store.claim(NAME, &member.token, "T001", None).unwrap().id;
    store
        .complete(NAME, &host.token, "T001", &"a".repeat(40))
        .unwrap();
    assert!(matches!(
        store.report_progress(
            NAME,
            &member.token,
            "T001",
            &again,
            Some(vec![0]),
            None,
            None
        ),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn progress_is_cleared_with_the_claim() {
    // release
    let (_d, _db, store, host, member, one, three) = progress_setup();
    store
        .report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            Some(vec![0]),
            None,
            Some("n".into()),
        )
        .unwrap();
    store
        .report_progress(NAME, &host.token, "T003", &three, None, Some(9), None)
        .unwrap();
    store.release(NAME, &member.token, "T001", &one).unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!(
        (t.progress_percent, t.progress_kind, t.progress_note),
        (None, None, None)
    );
    assert!(t.subtasks_done.is_empty() && t.progress_updated_at.is_none());
    // a new claim starts from nothing, and the other task is untouched
    let again = store.claim(NAME, &member.token, "T001", None).unwrap().id;
    assert!(
        task(&store, &host.token, "T001")
            .progress_updated_at
            .is_none()
    );
    assert_eq!(task(&store, &host.token, "T003").progress_percent, Some(9));
    // revoke of the holder
    store
        .report_progress(
            NAME,
            &member.token,
            "T001",
            &again,
            Some(vec![1]),
            None,
            None,
        )
        .unwrap();
    store.revoke(NAME, &host.token, &member.member_id).unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!((t.progress_percent, t.progress_updated_at), (None, None));
    assert_eq!(task(&store, &host.token, "T003").progress_percent, Some(9));
    // revoking someone else keeps it
    let (_d, _db, store, host, member, one, three) = progress_setup();
    let other = join(&store, &host, "Fran");
    store
        .report_progress(NAME, &member.token, "T001", &one, Some(vec![0]), None, None)
        .unwrap();
    store.revoke(NAME, &host.token, &other.member_id).unwrap();
    assert_eq!(task(&store, &host.token, "T001").progress_percent, Some(33));
    // complete: integrated shows 100 and drops the entry
    store
        .report_progress(
            NAME,
            &host.token,
            "T003",
            &three,
            None,
            Some(20),
            Some("x".into()),
        )
        .unwrap();
    store
        .complete(NAME, &host.token, "T003", &"a".repeat(40))
        .unwrap();
    let t = task(&store, &host.token, "T003");
    assert_eq!(
        (t.progress_percent, t.progress_kind),
        (Some(100), Some("integrated"))
    );
    assert_eq!(t.progress_note, None);
    assert!(t.progress_updated_at.is_none());
    store
        .complete(NAME, &host.token, "T001", &"b".repeat(40))
        .unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!(
        (t.progress_percent, t.progress_kind),
        (Some(100), Some("integrated"))
    );
    assert!(t.subtasks_done.is_empty());
    // integrated with no progress ever reported is still 100
    assert!(
        task(&store, &host.token, "T001")
            .progress_updated_at
            .is_none()
    );
}

#[test]
fn revision_clears_only_progress_whose_subtasks_changed() {
    let (_d, _db, store, host, member, one, three) = progress_setup();
    store
        .report_progress(NAME, &member.token, "T001", &one, Some(vec![0]), None, None)
        .unwrap();
    store
        .report_progress(NAME, &host.token, "T003", &three, None, Some(30), None)
        .unwrap();
    // unrelated change (new task, description edit on T002): nothing cleared
    let edit = candidate(|p| {
        *p = sub_plan();
        p.tasks[1].description = "Verify more".into();
        p.tasks.push(row("T004", "-", "other"));
    });
    store
        .revise_plan(NAME, &host.token, &edit, false, 1)
        .unwrap();
    assert_eq!(task(&store, &host.token, "T001").subtasks_done, [0]);
    assert_eq!(task(&store, &host.token, "T003").progress_percent, Some(30));
    // a description change on the claimed T001 with the same subtasks keeps progress
    let mut same = edit.clone();
    same.tasks[0].description = "Renamed".into();
    store
        .revise_plan(NAME, &host.token, &same, false, 2)
        .unwrap();
    assert_eq!(task(&store, &host.token, "T001").subtasks_done, [0]);
    // changed subtasks on T001 clear only T001 (claim stays, subtasks differ)
    let mut changed = same.clone();
    changed.tasks[0].subtasks = vec!["one".into(), "two".into()];
    store
        .revise_plan(NAME, &host.token, &changed, false, 3)
        .unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!(t.status, "claimed");
    assert_eq!(t.subtasks.len(), 2);
    assert!(t.subtasks_done.is_empty() && t.progress_updated_at.is_none());
    assert_eq!(task(&store, &host.token, "T003").progress_percent, Some(30));
    // subtasks removed entirely: T001 now takes a percent
    store
        .report_progress(NAME, &member.token, "T001", &one, Some(vec![1]), None, None)
        .unwrap();
    let mut none = changed.clone();
    none.tasks[0].subtasks.clear();
    store
        .revise_plan(NAME, &host.token, &none, false, 4)
        .unwrap();
    assert!(
        task(&store, &host.token, "T001")
            .progress_updated_at
            .is_none()
    );
    store
        .report_progress(NAME, &member.token, "T001", &one, None, Some(5), None)
        .unwrap();
    // releasing a claim through a revision (scope change) clears it; removal likewise
    let mut moved = none.clone();
    moved.tasks[2].files = vec!["docs2".into()];
    store
        .revise_plan(NAME, &host.token, &moved, true, 5)
        .unwrap();
    assert!(
        task(&store, &host.token, "T003")
            .progress_updated_at
            .is_none()
    );
    assert_eq!(task(&store, &host.token, "T001").progress_percent, Some(5));
    let mut removed = moved.clone();
    removed.tasks.retain(|t| t.id != "T001" && t.id != "T002");
    store
        .revise_plan(NAME, &host.token, &removed, true, 6)
        .unwrap();
    let mut readded = removed.clone();
    readded.tasks.insert(0, row("T001", "-", "src/feature.rs"));
    store
        .revise_plan(NAME, &host.token, &readded, false, 7)
        .unwrap();
    assert!(
        task(&store, &host.token, "T001")
            .progress_updated_at
            .is_none()
    );
}

#[test]
fn progress_does_not_cross_sessions_and_old_state_loads() {
    let (_d, database, store, host, member, one, _three) = progress_setup();
    // a second session with the same task ids
    let other_host = store.create("other-team", "Eve", sub_plan()).unwrap();
    let theirs = store
        .claim("other-team", &other_host.token, "T001", None)
        .unwrap()
        .id;
    store
        .report_progress(
            NAME,
            &member.token,
            "T001",
            &one,
            Some(vec![0, 1]),
            None,
            Some("mine".into()),
        )
        .unwrap();
    let view = store.dashboard("other-team", &other_host.token).unwrap();
    assert!(view.tasks.iter().all(|t| t.progress_updated_at.is_none()));
    // credentials and claims do not work across sessions
    assert!(
        store
            .report_progress(
                "other-team",
                &member.token,
                "T001",
                &one,
                Some(vec![0]),
                None,
                None
            )
            .is_err()
    );
    assert!(
        store
            .report_progress(
                NAME,
                &other_host.token,
                "T001",
                &theirs,
                Some(vec![0]),
                None,
                None
            )
            .is_err()
    );
    assert_eq!(task(&store, &host.token, "T001").subtasks_done, [0, 1]);

    // old state without a progress key, and a partial progress blob, both load
    assert!(raw_state(&database, NAME).contains("\"progress\""));
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection
        .execute(
            "UPDATE sessions SET state = json_remove(state, '$.progress') WHERE name = ?1",
            [NAME],
        )
        .unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!((t.progress_percent, t.progress_kind), (None, None));
    connection
        .execute(
            "UPDATE sessions SET state = json_set(state, '$.progress', json('{\"T001\":{\"note\":\"old\"}}')) WHERE name = ?1",
            [NAME],
        )
        .unwrap();
    let t = task(&store, &host.token, "T001");
    assert_eq!(t.progress_note.as_deref(), Some("old"));
    assert_eq!(t.progress_updated_at, Some(0));
    assert_eq!(t.progress_kind, Some("subtasks"));
    // a fresh session without progress serializes no progress key
    assert!(!raw_state(&database, "other-team").contains("progress"));
}

// ---- admin queries ----

fn sql(database: &std::path::Path, statement: &str, name: &str) {
    rusqlite::Connection::open(database)
        .unwrap()
        .execute(statement, [name])
        .unwrap();
}

fn set_activity(database: &std::path::Path, name: &str, value: u64) {
    sql(
        database,
        &format!(
            "UPDATE sessions SET state = json_set(state, '$.last_activity_at', {value}) WHERE name = ?1"
        ),
        name,
    );
}

fn activity(database: &std::path::Path, name: &str) -> u64 {
    let value: i64 = rusqlite::Connection::open(database)
        .unwrap()
        .query_row(
            "SELECT json_extract(state, '$.last_activity_at') FROM sessions WHERE name = ?1",
            [name],
            |r| r.get(0),
        )
        .unwrap();
    value as u64
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn only(store: &SessionStore, at: u64) -> hypercoop::session_store::AdminSession {
    let mut overview = store.list_sessions_at(at).unwrap();
    assert_eq!(overview.session_count, 1);
    overview.sessions.remove(0)
}

fn edited() -> SessionPlan {
    candidate(|p| p.tasks[2].description = "Refined".into())
}

#[test]
fn last_activity_is_set_by_mutations_and_not_by_reads_or_failures() {
    let (_directory, database, store, host) = setup();
    let created = activity(&database, NAME);
    assert!(created >= now() - 5 && created > 1);
    // Each step first resets the stamp to 1, so any change shows as a jump to now.
    let touched = |step: &mut dyn FnMut()| {
        set_activity(&database, NAME, 1);
        step();
        activity(&database, NAME)
    };
    let reads_and_failures = touched(&mut || {
        store.view(NAME, &host.token).unwrap();
        store.dashboard(NAME, &host.token).unwrap();
        store.version(NAME).unwrap();
        store
            .check_plan(NAME, &host.token, &edited(), false)
            .unwrap();
        assert!(store.claim(NAME, "wrong", "T001", None).is_err());
        assert!(store.claim(NAME, &host.token, "T999", None).is_err());
        assert!(store.release(NAME, &host.token, "T001", "none").is_err());
    });
    assert_eq!(reads_and_failures, 1);

    let mut reservation = None;
    let claimed = touched(&mut || {
        reservation = Some(store.claim(NAME, &host.token, "T001", None).unwrap());
    });
    assert!(claimed >= now() - 5);
    let reservation = reservation.unwrap();
    let progress = touched(&mut || {
        store
            .report_progress(
                NAME,
                &host.token,
                "T001",
                &reservation.id,
                None,
                Some(10),
                None,
            )
            .unwrap();
    });
    assert!(progress >= now() - 5);
    let released = touched(&mut || {
        store
            .release(NAME, &host.token, "T001", &reservation.id)
            .unwrap();
    });
    assert!(released >= now() - 5);
    let revised = touched(&mut || {
        store
            .revise_plan(NAME, &host.token, &edited(), false, 1)
            .unwrap();
    });
    assert!(revised >= now() - 5);
}

#[test]
fn old_state_falls_back_to_claims_and_integrations_and_zero_is_unknown() {
    let (_directory, database, store, host) = setup();
    store.claim(NAME, &host.token, "T001", None).unwrap();
    store
        .complete(NAME, &host.token, "T001", &"b".repeat(40))
        .unwrap();
    store.claim(NAME, &host.token, "T002", None).unwrap();
    sql(
        &database,
        "UPDATE sessions SET state = json_remove(json_set(state, '$.reservations.T002.claimed_at', 500, \
         '$.integrated_at.T001', 900), '$.last_activity_at') WHERE name = ?1",
        NAME,
    );
    assert_eq!(only(&store, 1000).last_activity_at, Some(900));
    sql(
        &database,
        "UPDATE sessions SET state = json_set(state, '$.integrated_at.T001', 100) WHERE name = ?1",
        NAME,
    );
    assert_eq!(only(&store, 1000).last_activity_at, Some(500));
    // Nothing to derive from: unknown and dormant.
    sql(
        &database,
        "UPDATE sessions SET state = json_set(state, '$.integrated_at', json('{}'), '$.reservations', json('{}')) WHERE name = ?1",
        NAME,
    );
    let unknown = only(&store, 1000);
    assert_eq!(
        (unknown.last_activity_at, unknown.status),
        (None, "dormant")
    );
    // Old state still loads and operates.
    store.view(NAME, &host.token).unwrap();
    store.claim(NAME, &host.token, "T003", None).unwrap();
    assert!(activity(&database, NAME) >= now() - 5);
}

#[test]
fn status_thresholds_are_inclusive() {
    let (_directory, database, store, _host) = setup();
    let t = 10_000_000;
    set_activity(&database, NAME, t);
    let day = 24 * 60 * 60;
    for (age, status) in [
        (0, "active"),
        (day, "active"),
        (day + 1, "idle"),
        (7 * day, "idle"),
        (7 * day + 1, "dormant"),
    ] {
        assert_eq!(only(&store, t + age).status, status, "age {age}");
    }
}

#[test]
fn state_bytes_count_bytes_not_characters() {
    let (_directory, database, store, _host) = setup();
    let mut multibyte = plan();
    multibyte.tasks[0].description = "ñandú 日本語 🦀".repeat(5);
    store.create("bytes", "Diego", multibyte).unwrap();
    let state = raw_state(&database, "bytes");
    assert!(state.len() > state.chars().count());
    let overview = store.list_sessions().unwrap();
    let listed = overview
        .sessions
        .iter()
        .find(|s| s.name == "bytes")
        .unwrap();
    assert_eq!(listed.state_bytes, state.len() as u64);
}

#[test]
fn database_size_grows_and_includes_sidecar_files() {
    let (_directory, database, store, host) = setup();
    let size = |path: &std::path::Path| std::fs::metadata(path).map_or(0, |m| m.len());
    let before = store.list_sessions().unwrap().database_bytes;
    assert!(before >= size(&database));
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection
        .query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
        .unwrap();
    // An open read transaction keeps the WAL and shared memory files alive.
    connection
        .execute_batch("BEGIN; SELECT count(*) FROM sessions;")
        .unwrap();
    for i in 0..20 {
        let mut p = plan();
        p.tasks[0].description = "x".repeat(2000 + i);
        store.create(&format!("grow-{i}"), "Diego", p).unwrap();
    }
    store.claim(NAME, &host.token, "T001", None).unwrap();
    let mut wal = database.clone().into_os_string();
    wal.push("-wal");
    let wal = std::path::PathBuf::from(wal);
    let after = store.list_sessions().unwrap().database_bytes;
    assert!(after > before);
    assert!(
        size(&wal) > 0,
        "WAL file should exist while connection is open"
    );
    assert_eq!(
        after,
        size(&database) + size(&wal) + {
            let mut shm = database.clone().into_os_string();
            shm.push("-shm");
            size(std::path::Path::new(&shm))
        }
    );
}

#[test]
fn overview_exposes_names_and_counts_only() {
    let (_directory, _database, store, host) = setup();
    let guest = join(&store, &host, "Camila");
    let mut secret = plan();
    secret.tasks[0].description = "TOPSECRETDESCRIPTION".into();
    let other = store.create("other", "Eve", secret).unwrap();
    store.claim(NAME, &host.token, "T001", Some("cli")).unwrap();
    let overview = store.list_sessions().unwrap();
    let json = serde_json::to_string(&overview).unwrap();
    for hidden in [
        host.token.as_str(),
        guest.token.as_str(),
        other.token.as_str(),
        host.invitation.as_ref().unwrap().key.as_str(),
        other.invitation.as_ref().unwrap().key.as_str(),
        host.member_id.as_str(),
        "TOPSECRETDESCRIPTION",
        "Implement",
        "Camila",
        "Diego",
        "token",
        "invitation",
        "digest",
        "note",
        "description",
    ] {
        assert!(!json.contains(hidden), "overview leaks {hidden}");
    }
    let team = overview.sessions.iter().find(|s| s.name == NAME).unwrap();
    assert_eq!(
        (
            team.repository.as_str(),
            team.members,
            team.tasks_total,
            team.tasks_integrated
        ),
        (REPOSITORY, 2, 3, 0)
    );
    assert_eq!((team.plan_revision, team.version), (1, 2));
}

#[test]
fn overview_is_sorted_by_activity_then_name() {
    let (_directory, database, store, _host) = setup();
    for name in ["bravo", "alpha", "charlie", "unknown"] {
        store.create(name, "Diego", plan()).unwrap();
    }
    set_activity(&database, NAME, 300);
    set_activity(&database, "alpha", 200);
    set_activity(&database, "bravo", 200);
    set_activity(&database, "charlie", 400);
    set_activity(&database, "unknown", 0);
    let names: Vec<_> = store
        .list_sessions_at(500)
        .unwrap()
        .sessions
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["charlie", NAME, "alpha", "bravo", "unknown"]);
}

#[test]
fn delete_removes_only_the_named_session() {
    let (_directory, _database, store, host) = setup();
    let other = store.create("other", "Eve", plan()).unwrap();
    let guest = join(&store, &host, "Camila");
    assert!(matches!(
        store.delete_session("missing"),
        Err(StoreError::NotFound)
    ));
    assert_eq!(store.list_sessions().unwrap().session_count, 2);
    store.delete_session(NAME).unwrap();
    for token in [&host.token, &guest.token] {
        assert!(matches!(
            store.view(NAME, token),
            Err(StoreError::Unauthorized)
        ));
    }
    assert!(
        store
            .join(
                NAME,
                &host.invitation.as_ref().unwrap().key,
                "Fran",
                REPOSITORY,
                &plan().hashes
            )
            .is_err()
    );
    store.view("other", &other.token).unwrap();
    let overview = store.list_sessions().unwrap();
    assert_eq!(overview.session_count, 1);
    assert_eq!(overview.sessions[0].name, "other");
    // second delete: NotFound, nothing else changes
    assert!(matches!(
        store.delete_session(NAME),
        Err(StoreError::NotFound)
    ));
    assert_eq!(store.list_sessions().unwrap().session_count, 1);
    // the name is free again
    store.create(NAME, "Diego", plan()).unwrap();
}

#[test]
fn capacity_is_atomic_persistent_and_host_controlled() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("sessions.sqlite");
    let store = SessionStore::open(&database).unwrap();
    let host = store.create(NAME, "Host", plan()).unwrap();
    let member = join(&store, &host, "Member");
    assert_eq!(store.dashboard(NAME, &host.token).unwrap().member_limit, 5);
    assert!(matches!(
        store.set_member_limit(NAME, &member.token, 6),
        Err(StoreError::Forbidden)
    ));
    assert!(matches!(
        store.set_member_limit(NAME, &host.token, 1),
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        store.set_member_limit(NAME, &host.token, 65),
        Err(StoreError::Invalid(_))
    ));
    store.set_member_limit(NAME, &host.token, 3).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let workers = ["One", "Two"].map(|owner| {
        let store = store.clone();
        let key = host.invitation.as_ref().unwrap().key.clone();
        let barrier = barrier.clone();
        thread::spawn(move || {
            barrier.wait();
            store.join(NAME, &key, owner, REPOSITORY, &plan().hashes)
        })
    });
    let results = workers.map(|worker| worker.join().unwrap());
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    let reopened = SessionStore::open(&database).unwrap();
    assert_eq!(
        reopened.dashboard(NAME, &host.token).unwrap().member_limit,
        3
    );
    reopened
        .revoke(NAME, &host.token, &member.member_id)
        .unwrap();
    join(&reopened, &host, "Replacement");
}
