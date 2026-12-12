use hypercoop::specs::parse_task;

fn row(extra: &str) -> String {
    format!("- [ ] T001: d | depends: - | accepts: AC-001{extra}")
}

#[test]
fn present_fields() {
    let t = parse_task(
        "f",
        1,
        &row(" | milestone: m1 beta | boost: 2 | files: a.rs"),
    )
    .unwrap();
    assert_eq!(t.milestone.as_deref(), Some("m1 beta"));
    assert_eq!(t.boost, Some(2));
}

#[test]
fn absent_fields() {
    let t = parse_task("f", 1, &row("")).unwrap();
    assert_eq!((t.milestone, t.boost), (None, None));
}

#[test]
fn boost_range() {
    for ok in ["1", "2", "3"] {
        assert!(parse_task("f", 1, &row(&format!(" | boost: {ok}"))).is_ok());
    }
    for bad in ["0", "4", "-1", "x", "1.5", "", "256"] {
        let line = row(&format!(" | boost: {bad}"));
        let e = parse_task("f", 1, &line).unwrap_err();
        assert!(e.message.contains("boost"), "{bad}: {}", e.message);
    }
    assert!(parse_task("f", 1, &row(" | boost: 1 | boost: 2")).is_err());
}

#[test]
fn boost_rejected_on_research() {
    for c in ["research", "read-only"] {
        let line = row(&format!(" | class: {c} | boost: 1"));
        let e = parse_task("f", 1, &line).unwrap_err();
        assert!(e.message.contains("boost"));
        let line = row(&format!(" | boost: 1 | class: {c}"));
        let e = parse_task("f", 1, &line).unwrap_err();
        assert!(e.message.contains("boost"));
    }
    assert!(parse_task("f", 1, &row(" | class: research | milestone: m")).is_ok());
}

#[test]
fn unknown_field_rejected() {
    let line = row(" | priority: 1");
    let e = parse_task("f", 1, &line).unwrap_err();
    assert!(e.message.contains("milestone:") && e.message.contains("boost:"));
}
