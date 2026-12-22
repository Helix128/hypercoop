//! Warnings about the project glossary in `docs/glossary/`. Nothing here blocks work.

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const DIR: &str = "docs/glossary";
const INDEX: &str = "INDEX.md";
const MAX_BYTES: u64 = 256 * 1024;
const OUTSIDE: &str = "not checked: resolves outside the project";

#[derive(Debug)]
pub struct Warning {
    pub file: String,
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for Warning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.file, self.line, self.message)
    }
}

/// Names and link texts come from files, so keep control characters off the terminal.
fn warning(file: &str, line: usize, message: impl AsRef<str>) -> Warning {
    let clean = |text: &str| text.chars().filter(|c| !c.is_control()).collect();
    Warning {
        file: clean(file),
        line,
        message: clean(message.as_ref()),
    }
}

/// Checks the glossary of the project at `root`; empty when there is no glossary folder.
pub fn check(root: &Path) -> Vec<Warning> {
    let mut out = Vec::new();
    let Ok(root) = root.canonicalize() else {
        return out;
    };
    let dir = root.join(DIR);
    let Ok(real) = dir.canonicalize() else {
        return out;
    };
    if !real.starts_with(&root) {
        out.push(warning(DIR, 1, OUTSIDE));
        return out;
    }
    if !real.is_dir() {
        return out;
    }
    let entries = match fs::read_dir(&real) {
        Ok(entries) => entries,
        Err(err) => {
            out.push(warning(
                DIR,
                1,
                format!("not checked: cannot be read ({err})"),
            ));
            return out;
        }
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| {
            !name.starts_with('.')
                && Path::new(name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                && !dir.join(name).is_dir()
        })
        .collect();
    names.sort();

    let mut listed = HashMap::new();
    // `None` until the index has been read, so a skipped index reports no unlinked page.
    let mut index = None;
    for name in &names {
        let file = format!("{DIR}/{name}");
        let text = match read_page(&root, &dir.join(name)) {
            Ok(text) => text,
            Err(message) => {
                out.push(warning(&file, 1, message));
                continue;
            }
        };
        let lines = lines(&text);
        for (line, _, visible) in &lines {
            for dest in links(visible) {
                if resolve(dest).is_some_and(|parts| !exists(&root, &parts, &mut listed)) {
                    let message = format!("link target does not exist: {dest}");
                    out.push(warning(&file, *line, message));
                }
            }
        }
        if name == INDEX {
            duplicate_terms(&file, &lines, &mut out);
            index = Some(decode(&text));
        }
    }

    let has_index = names.iter().any(|name| name == INDEX);
    if !has_index && !names.is_empty() {
        let file = format!("{DIR}/{INDEX}");
        out.push(warning(&file, 1, "the glossary has pages but no INDEX.md"));
    }
    // Any mention counts, so a form of link that is not read here never looks missing.
    if let Some(index) = index {
        for name in names.iter().filter(|name| *name != INDEX) {
            if !mentions(&index, name) {
                let file = format!("{DIR}/{name}");
                out.push(warning(&file, 1, "INDEX.md does not link this page"));
            }
        }
    }
    out.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
    out
}

fn read_page(root: &Path, path: &Path) -> Result<String, String> {
    let unreadable = |err: std::io::Error| format!("not checked: cannot be read ({err})");
    let real = path.canonicalize().map_err(unreadable)?;
    if !real.starts_with(root) {
        return Err(OUTSIDE.into());
    }
    // A pipe or device would block or never end.
    if !real.is_file() {
        return Err("not checked: not a regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(real)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("not checked: larger than 256 KiB".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "not checked: not valid UTF-8")?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
}

/// A run of three or more backticks or tildes, and what follows it.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let count = line.chars().take_while(|c| *c == mark).count();
    (count >= 3).then(|| (mark, count, &line[count..]))
}

fn list_item(line: &str) -> Option<&str> {
    let digits = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if digits.len() < line.len() {
        return digits
            .strip_prefix(". ")
            .or_else(|| digits.strip_prefix(") "));
    }
    ["- ", "* ", "+ "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark))
}

fn indented(line: &str) -> bool {
    line.starts_with("    ") || line.starts_with('\t')
}

/// What carries over from one line to the next.
#[derive(Default)]
struct Open {
    /// Length of the backtick run that opened a code span.
    span: Option<usize>,
    /// The text that ends a comment or a `<pre>` block.
    html: Option<&'static str>,
}

/// The line with code, comments, `<pre>` blocks and escaped brackets blanked.
fn visible(line: &str, open: &mut Open) -> String {
    let bytes = line.as_bytes();
    let mut out = bytes.to_vec();
    let starts = |at: usize, what: &str| {
        bytes[at..]
            .get(..what.len())
            .is_some_and(|b| b.eq_ignore_ascii_case(what.as_bytes()))
    };
    let mut i = 0;
    while i < bytes.len() {
        let from = i;
        let run = bytes[i..].iter().take_while(|b| **b == b'`').count();
        if let Some(end) = open.html {
            if starts(i, end) {
                open.html = None;
                i += end.len();
            } else {
                i += 1;
            }
        } else if let Some(length) = open.span {
            if run == length {
                open.span = None;
            }
            i += run.max(1);
        } else if run > 0 {
            open.span = Some(run);
            i += run;
        } else if starts(i, "<!--") {
            open.html = Some("-->");
            i += 2;
        } else if starts(i, "<pre") {
            open.html = Some("</pre>");
            i += 4;
        } else if bytes[i] == b'\\' && bytes.get(i + 1).is_some_and(|b| b"\\`[]<".contains(b)) {
            i += 2;
        } else {
            i += 1;
            continue;
        }
        let to = i.min(out.len());
        out[from..to].fill(b' ');
    }
    // Only whole characters or ASCII are blanked, so this never replaces anything.
    String::from_utf8_lossy(&out).into_owned()
}

/// Lines outside code blocks: number, the line as written and what of it is prose.
fn lines(text: &str) -> Vec<(usize, &str, String)> {
    let mut out = Vec::new();
    let mut open = Open::default();
    let mut block: Option<(char, usize, bool)> = None;
    for (index, line) in text.lines().enumerate() {
        let body = line.trim_start_matches([' ', '\t', '>']);
        let quoted = line.trim_start().starts_with('>');
        if let Some((mark, count, in_quote)) = block {
            // A quoted block also ends with its quote.
            if !in_quote || quoted {
                if fence(body)
                    .is_some_and(|(m, n, rest)| m == mark && n >= count && rest.trim().is_empty())
                {
                    block = None;
                }
                continue;
            }
            block = None;
        }
        if open.html.is_none() {
            let inner = if quoted {
                let inner = line.trim_start().trim_start_matches('>');
                inner.strip_prefix(' ').unwrap_or(inner)
            } else {
                line
            };
            if body.is_empty() {
                open.span = None;
                continue;
            }
            if indented(inner) && open.span.is_none() {
                continue;
            }
            let item = list_item(body);
            if item.is_some() || body.starts_with(['#', '|']) {
                open.span = None;
            }
            // ```` ```a``` ```` on one line is a code span, not a fence.
            if let Some((mark, count, rest)) = fence(item.unwrap_or(body))
                && (mark == '~' || !rest.contains('`'))
            {
                block = Some((mark, count, quoted));
                open.span = None;
                continue;
            }
            if item.is_some_and(indented) {
                continue;
            }
        }
        out.push((index + 1, line, visible(line, &mut open)));
    }
    out
}

/// Targets of `[text](target)` and `[text](<target>)`. Other forms are not read.
fn links(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut bracket = false;
    for (at, byte) in line.bytes().enumerate() {
        bracket |= byte == b'[';
        if !bracket || !line[at..].starts_with("](") {
            continue;
        }
        bracket = false;
        let rest = &line[at + 2..];
        // Each search stops at the next link's own bracket, which keeps the scan linear.
        let target = if let Some(rest) = rest.strip_prefix('<') {
            rest.find(['<', '>'])
                .filter(|end| rest[*end..].starts_with(">)"))
                .map(|end| &rest[..end])
        } else {
            rest.find(|c: char| c.is_whitespace() || "()<".contains(c))
                .filter(|end| rest[*end..].starts_with(')'))
                .map(|end| &rest[..end])
        };
        out.extend(target);
    }
    out
}

/// Path parts below the project root, or `None` for what is not clearly a file of the project.
/// Decided from the text alone, so no other disk or host is ever touched.
pub fn resolve(dest: &str) -> Option<Vec<String>> {
    let path = decode(dest.split(['#', '?']).next().unwrap_or_default());
    // A colon is a scheme or a drive; a backslash may be a Windows path or a network share.
    if path.is_empty() || path.starts_with("//") || path.contains([':', '\\', '\0']) {
        return None;
    }
    let mut parts: Vec<String> = if path.starts_with('/') {
        Vec::new()
    } else {
        vec!["docs".into(), "glossary".into()]
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part.to_owned()),
        }
    }
    Some(parts)
}

/// Undoes backslash escapes and percent encoding.
fn decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1).is_some_and(u8::is_ascii_punctuation) {
            i += 1;
        } else if bytes[i] == b'%'
            && let Some(byte) = bytes
                .get(i + 1..i + 3)
                .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
                .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Matches names exactly, so a link that works only on a case-insensitive disk is reported.
/// Stops at a link that leaves the project: nothing behind it is read.
/// `listed` keeps each folder's names, so many links cost one reading of it.
fn exists(
    root: &Path,
    parts: &[String],
    listed: &mut HashMap<PathBuf, Option<HashSet<OsString>>>,
) -> bool {
    let mut current = root.to_path_buf();
    for part in parts {
        let names = listed.entry(current.clone()).or_insert_with(|| {
            let entries = fs::read_dir(&current).ok()?;
            Some(entries.flatten().map(|entry| entry.file_name()).collect())
        });
        if names
            .as_ref()
            .is_some_and(|n| !n.contains(OsStr::new(part)))
        {
            return false;
        }
        current.push(part);
        let Ok(meta) = current.symlink_metadata() else {
            return false;
        };
        if !meta.is_dir() && !meta.is_file() {
            match current.canonicalize() {
                Ok(real) if real.starts_with(root) => current = real,
                Ok(_) => return true,
                Err(_) => return false,
            }
        }
    }
    true
}

/// Whether the text names the file, and not one whose name only ends the same way.
fn mentions(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        !before.is_some_and(|c| c.is_alphanumeric() || "-_.".contains(c))
    })
}

/// Index lines such as `- **Term**: meaning`.
fn duplicate_terms(file: &str, lines: &[(usize, &str, String)], out: &mut Vec<Warning>) {
    let mut seen = HashMap::new();
    // Indented items describe the term above them.
    let entry = |line| list_item(line)?.strip_prefix("**");
    for (number, raw, visible) in lines {
        let Some((term, _)) = entry(visible)
            .and(entry(raw))
            .and_then(|rest| rest.split_once("**"))
        else {
            continue;
        };
        let term = term.split_whitespace().collect::<Vec<_>>().join(" ");
        // `**Term:**` and `**Term**:` are the same term.
        let term = term.trim_end_matches([':', ' ']);
        let first = *seen.entry(term.to_lowercase()).or_insert(*number);
        if first != *number {
            let message = format!("term \"{term}\" is already listed on line {first}");
            out.push(warning(file, *number, message));
        }
    }
}
