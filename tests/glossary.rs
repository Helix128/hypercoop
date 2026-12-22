use std::{fs, path::Path, process::Command};

use hypercoop::glossary::{check, resolve};

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, body) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    dir
}

fn warnings(root: &Path) -> Vec<String> {
    check(root).iter().map(ToString::to_string).collect()
}

#[test]
fn no_glossary_and_clean_glossary_have_no_warnings() {
    assert!(warnings(project(&[]).path()).is_empty());
    let empty = project(&[]);
    fs::create_dir_all(empty.path().join("docs/glossary")).unwrap();
    assert!(warnings(empty.path()).is_empty());

    let clean = project(&[
        ("src/a file.rs", ""),
        (
            "docs/glossary/INDEX.md",
            "\u{feff}# Glossary\r\n\r\n- **Wave**: a batch. [More](wave.md#why \"Why\")\r\n- **Gate**: a check. [More](<./gate page.md>)\r\n- **Lane**: one worker. [More][lane]\r\n\r\n[lane]: ../glossary/lane%20page.md\r\n",
        ),
        (
            "docs/glossary/wave.md",
            "[code](../../src/a%20file.rs) [root](/src) [web](https://x.invalid/a.md) [mail](mailto:a@b.c) [net](//x.invalid/a) [here](#top) [out](../../../nope.md) `[span](no.md)`\n``[two ` ticks](no.md)\nnext](no.md)`` and [not a link](no such.md)\n\n```md\n[fence](no.md)\n```\n\n~~~~\n~~~\n[long fence](no.md)\n~~~~\n\n    [indented](no.md)\n\n- item\n  ```\n  [nested fence](no.md)\n  ```\n> ```\n> [quoted fence](no.md)\n> ```\n",
        ),
        ("docs/glossary/gate page.md", "![up](INDEX.md (title))\n"),
        ("docs/glossary/lane page.md", "text\n"),
    ]);
    assert_eq!(warnings(clean.path()), Vec::<String>::new());
}

#[test]
fn code_html_and_unusual_forms_give_no_warning() {
    let dir = project(&[
        (
            "docs/glossary/INDEX.md",
            "- **A**: x.\n    [More](deep.md)\n- **B**: y. [More][ref]\n- **C**: z. [More](titled.md \"Why\")\n\n[ref]: ref.md\n",
        ),
        (
            "docs/glossary/deep.md",
            "- item\n\n  ```\n  [a](no.md)\n  ```\n\n      [b](no.md)\n\n# Head\n    [c](no.md)\n<!-- [d](no.md) -->\n<!--\n[e](no.md)\n-->\n<pre>\n[f](no.md)\n</pre>\n<PRE>[g](no.md)</PRE>\n`one\n[h](no.md)`\n\\[i](no.md) [j](no(1).md) [k](<no.md> x) ](no.md)\n> ```\n> [l](no.md)\n\n\t[m](no.md)\n",
        ),
        ("docs/glossary/ref.md", ""),
        ("docs/glossary/titled.md", ""),
    ]);
    assert_eq!(warnings(dir.path()), Vec::<String>::new());
}

#[test]
fn targets_that_leave_the_project_are_decided_from_the_text() {
    for dest in [
        r"\\host\share",
        r"\\\\host\share",
        "%5C%5Chost%5Cshare",
        "//host/share",
        "%2F%2Fhost/share",
        "C:/x",
        "C%3A/x",
        "%43:%5Cx",
        "https://x.invalid",
        "../../../x",
        "#top",
    ] {
        assert_eq!(resolve(dest), None, "{dest}");
    }
    assert_eq!(resolve("../a%20b.md#c").unwrap(), ["docs", "a b.md"]);
}

#[test]
fn large_odd_pages_are_checked_quickly() {
    let odd = [
        "\\".repeat(60_000),
        "[a](x.md) ".repeat(8_000),
        "](<".repeat(10_000),
        "[](".repeat(10_000),
        "` `` ".repeat(8_000),
    ]
    .join("\n\n");
    let many: String = (0..8_000).map(|n| format!("[a]({n}.md)\n")).collect();
    let dir = project(&[
        ("docs/glossary/INDEX.md", &format!("{odd}\n[p](page.md)\n")),
        ("docs/glossary/page.md", &many),
    ]);
    let start = std::time::Instant::now();
    assert_eq!(warnings(dir.path()).len(), 16_000);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn each_problem_is_reported_with_file_and_line() {
    let dir = project(&[
        (
            "docs/glossary/INDEX.md",
            "- **Wave**: a batch.\n- **Gate**: a check. [More](gate.md)\n- **wave:** (\"round\") again.\n\n`stray\n\n- [bad](Gate.md)\n- tick` [ref][r]\n",
        ),
        (
            "docs/glossary/gate.md",
            "line one\n\ntwo [a](missing.md)\nand [b](<no file.md>)\n- [c](../../nope/x.rs#L1)\n",
        ),
        ("docs/glossary/lonely.md", "alone\n"),
    ]);
    assert_eq!(
        warnings(dir.path()),
        [
            "docs/glossary/INDEX.md:3: term \"wave\" is already listed on line 1",
            "docs/glossary/INDEX.md:7: link target does not exist: Gate.md",
            "docs/glossary/gate.md:3: link target does not exist: missing.md",
            "docs/glossary/gate.md:4: link target does not exist: no file.md",
            "docs/glossary/gate.md:5: link target does not exist: ../../nope/x.rs#L1",
            "docs/glossary/lonely.md:1: INDEX.md does not link this page",
        ]
    );
}

#[test]
fn similar_page_names_and_sub_items_are_told_apart() {
    let dir = project(&[
        (
            "docs/glossary/INDEX.md",
            "- **Merge gate**: a. [More](merge-gate.md)\n  - **Example**: one\n- **Lane**: b. [More](./lane.md)\n  - **Example**: two\n",
        ),
        ("docs/glossary/merge-gate.md", "text\n"),
        ("docs/glossary/gate.md", "text\n"),
        ("docs/glossary/lane.md", "text\n"),
    ]);
    assert_eq!(
        warnings(dir.path()),
        ["docs/glossary/gate.md:1: INDEX.md does not link this page"]
    );
}

#[test]
fn pages_without_an_index_and_unreadable_pages_are_reported() {
    let dir = project(&[("docs/glossary/wave.md", "text\n")]);
    assert_eq!(
        warnings(dir.path()),
        ["docs/glossary/INDEX.md:1: the glossary has pages but no INDEX.md"]
    );

    let dir = project(&[("docs/glossary/INDEX.md", "- [a](big.md) [b](bytes.md)\n")]);
    let glossary = dir.path().join("docs/glossary");
    fs::write(glossary.join("big.md"), "[x](no.md)\n".repeat(100_000)).unwrap();
    fs::write(glossary.join("bytes.md"), [0xff, 0xfe, b'a']).unwrap();
    assert_eq!(
        warnings(dir.path()),
        [
            "docs/glossary/big.md:1: not checked: larger than 256 KiB",
            "docs/glossary/bytes.md:1: not checked: not valid UTF-8",
        ]
    );
}

#[cfg(unix)]
#[test]
fn nothing_outside_the_project_is_read() {
    use std::os::unix::fs::symlink;
    let outside = project(&[("secret.md", "[x](secret-target.md)\n")]);
    let dir = project(&[(
        "docs/glossary/INDEX.md",
        "- [a](page.md) [b](../../away/nothing.md)\n",
    )]);
    let root = dir.path();
    symlink(outside.path(), root.join("away")).unwrap();
    symlink(
        outside.path().join("secret.md"),
        root.join("docs/glossary/page.md"),
    )
    .unwrap();
    assert_eq!(
        warnings(root),
        ["docs/glossary/page.md:1: not checked: resolves outside the project"]
    );

    let linked = project(&[]);
    fs::create_dir_all(linked.path().join("docs")).unwrap();
    symlink(outside.path(), linked.path().join("docs/glossary")).unwrap();
    assert_eq!(
        warnings(linked.path()),
        ["docs/glossary:1: not checked: resolves outside the project"]
    );
}

#[test]
fn validate_warns_on_stderr_without_changing_the_exit_code() {
    let dir = project(&[
        (
            "docs/PRD.md",
            "## Objective\nx.\n## Scope\nx.\n## Out of Scope\nx.\n## User Stories\nAs a dev, I want x.\n## Edge Cases\nNot applicable: x.\n## Acceptance Criteria\n- AC-001: X.\n",
        ),
        (
            "docs/ARCHITECTURE.md",
            "## Stack\nRust.\n## Directory Structure\nsrc/\n## Data Model\nNot applicable: x.\n## API/CLI Contracts\nx\n",
        ),
        (
            "docs/TASKS.md",
            "## Tasks\n- [ ] T001: One | depends: - | accepts: AC-001\n",
        ),
    ]);
    let validate = || {
        let out = Command::new(env!("CARGO_BIN_EXE_hypercoop"))
            .current_dir(dir.path())
            .arg("validate")
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let before = validate();
    assert_eq!((before.0, before.2.as_str()), (Some(0), ""));
    fs::create_dir_all(dir.path().join("docs/glossary")).unwrap();
    fs::write(dir.path().join("docs/glossary/wave.md"), "text\n").unwrap();
    let after = validate();
    assert_eq!((after.0, &after.1), (before.0, &before.1));
    assert_eq!(
        after.2,
        "docs/glossary/INDEX.md:1: warning: the glossary has pages but no INDEX.md\n"
    );
}
