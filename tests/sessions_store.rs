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
