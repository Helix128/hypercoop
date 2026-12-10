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
            store.claim(NAME, &token, "T001")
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
    assert_eq!(view.reservations, [winner.clone()]);
    assert!(view.ready.is_empty());
    let (holder, peer) = if winner.member_id == first.member_id {
        (&first, &second)
    } else {
        (&second, &first)
    };
    assert_eq!(store.claim(NAME, &holder.token, "T001").unwrap(), winner);
    assert!(matches!(
        store.claim(NAME, &peer.token, "T003"),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store.release(NAME, &peer.token, "T001", &winner.id),
        Err(StoreError::Forbidden)
    ));
    store
        .release(NAME, &host.token, "T001", &winner.id)
        .unwrap();
    let renewed = store.claim(NAME, &holder.token, "T001").unwrap();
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
    let reservation = store.claim(NAME, &member.token, "T001").unwrap();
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
    let reclaimed = store.claim(NAME, &second.token, "T001").unwrap();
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
