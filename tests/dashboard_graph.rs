use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread;

use hypercoop::session_server::serve;
use hypercoop::session_store::SessionStore;

fn get(address: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8(raw).unwrap();
    assert!(text.starts_with("HTTP/1.1 200"), "{path}: {text:.80}");
    text.split_once("\r\n\r\n").unwrap().1.to_string()
}

fn assets() -> (String, String, String) {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&directory.path().join("sessions.sqlite")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let admin = "a".repeat(64);
    thread::spawn(move || serve(listener, store, &admin).unwrap());
    let out = (
        get(address, "/"),
        get(address, "/app.js"),
        get(address, "/app.css"),
    );
    drop(directory);
    out
}

#[test]
fn edge_toggles_default_to_depends_only() {
    let (html, js, css) = assets();
    for kind in ["depends", "files", "ac"] {
        let id = format!("edge-toggle-{kind}");
        assert!(html.contains(&format!("id=\"{id}\"")), "html lacks {id}");
        assert!(js.contains(&format!("edge-{kind}")) || js.contains("`edge-${kind}`"));
        assert!(css.contains(&format!(".edge-{kind}")) || kind == "depends");
    }
    assert!(html.contains("id=\"edge-toggle-depends\" checked"));
    assert!(!html.contains("id=\"edge-toggle-files\" checked"));
    assert!(!html.contains("id=\"edge-toggle-ac\" checked"));
    assert!(html.contains("<label><input type=\"checkbox\" id=\"edge-toggle-files\""));
    assert!(js.contains("new Set(['depends'])"));
    assert!(js.contains("EDGE_KINDS"));
}

#[test]
fn map_groups_tasks_into_lanes_and_highlights_links() {
    let (_, js, css) = assets();
    for needle in [
        "lane-band",
        "lane-label",
        "dataset.lane",
        "first_wave",
        "view.lanes",
        "pointerenter",
        "ui.hover",
    ] {
        assert!(js.contains(needle), "app.js lacks {needle}");
    }
    assert!(css.contains(".lane-band") && css.contains(".lane-label"));
    assert!(css.contains(".map.is-focused .edge:not(.is-lit)"));
}

#[test]
fn overlay_and_card_report_untracked_values_as_nd() {
    let (_, js, css) = assets();
    assert!(js.contains("'n/d'"));
    assert!(js.contains("value === undefined || value === null"));
    for needle in [
        "node-owner",
        "node-qa",
        "'Milestone'",
        "'Boost rounds'",
        "'Owner'",
        "'QA attempts'",
        "'Usage cost'",
        "'Escalated'",
        "task.criteria",
        "task.qa_attempts",
        "task.usage_cost",
        "c.text",
    ] {
        assert!(js.contains(needle), "app.js lacks {needle}");
    }
    // Untracked values are never coerced to 0 or false.
    assert!(!js.contains("task.qa_attempts || 0") && !js.contains("task.usage_cost || 0"));
    assert!(css.contains(".node-owner") && css.contains(".criterion"));
}

#[test]
fn criterion_without_text_falls_back_to_nd() {
    let (_, js, _) = assets();
    assert!(js.contains("'criterion-text nd'"));
    assert!(js.contains("function criterionText(c)"));
    // Evaluate the real helpers against stub criteria when node is available.
    let pick = |name: &str| {
        let start = js.find(name).unwrap_or_else(|| panic!("no {name}"));
        js[start..].lines().next().unwrap().to_string()
    };
    let script = format!(
        "{}\n{}\n{}\nconst a=criterionText({{id:'AC-1',text:null}}),b=criterionText({{id:'AC-2'}}),c=criterionText({{id:'AC-3',text:'Full text'}});\nif(a!=='n/d'||b!=='n/d'||c!=='Full text')process.exit(1);",
        pick("const missing ="),
        pick("const nd ="),
        pick("function criterionText(c)"),
    );
    match std::process::Command::new("node")
        .args(["-e", &script])
        .status()
    {
        Ok(status) => assert!(status.success(), "criterionText stub check failed"),
        Err(_) => eprintln!("node missing: skipped vm check"),
    }
}

#[test]
fn local_board_keeps_review_distinct_and_filters_the_same_cards() {
    let (_, js, _) = assets();
    let column = js
        .lines()
        .find(|line| line.starts_with("const columnFor = "))
        .unwrap();
    let start = js.find("function matchesTask(").unwrap();
    let end = start + js[start..].find("\n}").unwrap() + 2;
    let script = format!(
        r#"{column}
{}
const task = {{ id: 'T007', description: 'Verify the preview', status: 'claimed',
  phase: 'review', class: 'impl', milestone: 'Demo', files: ['src/Preview.js'] }};
if (columnFor(task) !== 'review' ||
    columnFor({{ ...task, status: 'integrated' }}) !== 'integrated' ||
    !matchesTask(task, ['t007', 'src/preview'], 'impl', 'Demo') ||
    matchesTask(task, ['preview'], 'research', '') ||
    matchesTask(task, ['preview'], '', 'Release')) process.exit(1);
"#,
        &js[start..end]
    );
    match std::process::Command::new("node")
        .args(["-e", &script])
        .status()
    {
        Ok(status) => assert!(status.success()),
        Err(_) => eprintln!("node missing: skipped local-board JS check"),
    }
}

#[test]
fn area_tree_paths_counts_and_order_behave_under_node() {
    let (html, js, _) = assets();
    assert!(html.contains("id=\"view-tree\"") && html.contains("id=\"tree\""));
    for needle in [
        "'tree'",
        "'treeitem'",
        "'group'",
        "aria-level",
        "aria-expanded",
    ] {
        assert!(js.contains(needle), "app.js lacks {needle}");
    }
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node missing: skipped area tree check");
        return;
    }
    let begin = js.find("// pure helpers begin").unwrap();
    let end = js.find("// pure helpers end").unwrap();
    let script = format!(
        r#"{}
const assert = require('node:assert');
assert.deepEqual(areaPath(' app / auth//login/ '), ['app', 'auth', 'login']);
for (const empty of [undefined, null, '', ' / / ']) assert.deepEqual(areaPath(empty), []);
const task = (id, milestone, status) => ({{ id, milestone, status }});
const tasks = [
  task('T001', 'zeta', 'integrated'), task('T002', null, 'ready'), task('T003', 'app/auth', 'claimed'),
  task('T004', 'app', 'ready'), task('T005', 'beta', 'blocked'), task('T006', ' app / auth ', 'integrated'),
  task('T007', '/', 'blocked'), task('T008', 'No area', 'ready'),
];
const wave = new Map(tasks.map((t) => [t.id, 1]));
wave.set('T001', 0);
wave.set('T002', 0);
wave.set('T006', 2);
const root = areaTree(tasks, wave);
assert.deepEqual(root.areas.map((a) => a.name), ['zeta', 'No area', 'app', 'beta', 'No area']);
assert.deepEqual(root.areas.map((a) => a.path), ['zeta', 'No area', 'app', 'beta', '']);
assert.deepEqual(root.areas.at(-1).tasks.map((t) => t.id), ['T002', 'T007']);
const app = root.areas[2];
assert.equal(areaCounts(app), '1/3 done · 1 in progress · 1 ready');
assert.deepEqual(app.tasks.map((t) => t.id), ['T004']);
assert.equal(app.areas[0].path, 'app/auth');
assert.deepEqual(app.areas[0].tasks.map((t) => t.id), ['T003', 'T006']);
assert.equal(areaCounts(root.areas[3]), '0/1 done');
assert.equal(root.total, 8);
assert.equal(root.done, 2);
assert.deepEqual(parsePrefs('{{oops'), {{ view: null, folded: [] }});
assert.deepEqual(parsePrefs(null), {{ view: null, folded: [] }});
assert.deepEqual(parsePrefs('{{"view":"x","folded":["a",1]}}'), {{ view: null, folded: ['a'] }});
assert.equal(parsePrefs('{{"view":"map"}}').view, 'map');
"#,
        &js[begin..end]
    );
    let out = std::process::Command::new("node")
        .args(["-e", &script])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
