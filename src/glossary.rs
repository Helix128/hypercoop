//! Warnings about the project glossary in `docs/glossary/`. Nothing here blocks work.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::Path,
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

    // `None` until the index has been read, so a skipped index reports no unlinked page.
    let mut linked: Option<HashSet<Vec<String>>> = None;
    for name in &names {
        let file = format!("{DIR}/{name}");
        let text = match read_page(&root, &dir.join(name)) {
            Ok(text) => text,
            Err(message) => {
                out.push(warning(&file, 1, message));
                continue;
            }
        };
        let is_index = name == INDEX;
        let mut targets = HashSet::new();
        for (line, dest) in links(&text) {
            let Some(parts) = resolve(&dest) else {
                continue;
            };
            if !exists(&root, &parts) {
                let message = format!("link target does not exist: {dest}");
                out.push(warning(&file, line, message));
            }
            targets.insert(parts);
        }
        if is_index {
            duplicate_terms(&file, &text, &mut out);
            linked = Some(targets);
        }
    }

    let has_index = names.iter().any(|name| name == INDEX);
    if !has_index && !names.is_empty() {
        let file = format!("{DIR}/{INDEX}");
        out.push(warning(&file, 1, "the glossary has pages but no INDEX.md"));
    }
    if let Some(linked) = linked {
        for name in names.iter().filter(|name| *name != INDEX) {
            let parts = vec!["docs".into(), "glossary".into(), name.clone()];
            if !linked.contains(&parts) {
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

/// Markdown blocks outside code blocks, each with the number of its first line.
fn blocks(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut open: Option<(char, usize)> = None;
    let (mut new_block, mut after_blank, mut in_list, mut indented_code) =
        (true, true, false, false);
    for (index, line) in text.lines().enumerate() {
        let body = line.trim_start_matches([' ', '\t', '>']);
        if let Some((mark, count)) = open {
            if fence(body)
                .is_some_and(|(m, n, rest)| m == mark && n >= count && rest.trim().is_empty())
            {
                open = None;
            }
            continue;
        }
        if body.is_empty() {
            (new_block, after_blank) = (true, true);
            continue;
        }
        let indented = line.starts_with("    ") || line.starts_with('\t');
        if indented && !in_list && (after_blank || indented_code) {
            (indented_code, after_blank) = (true, false);
            continue;
        }
        (indented_code, after_blank) = (false, false);
        let item = list_item(body);
        if !indented {
            in_list = item.is_some() || (in_list && line.starts_with(' '));
        }
        // ```` ```a``` ```` on one line is a code span, not a fence.
        if let Some((mark, count, rest)) = fence(item.unwrap_or(body))
            && (mark == '~' || !rest.contains('`'))
        {
            (open, new_block) = (Some((mark, count)), true);
            continue;
        }
        if new_block || item.is_some() || body.starts_with(['#', '|']) {
            out.push((index + 1, String::new()));
            new_block = false;
        }
        if let Some((_, block)) = out.last_mut() {
            block.push_str(body);
            block.push('\n');
        }
    }
    out
}

/// Blanks code spans, keeping line breaks.
fn mask_code(block: &str) -> Vec<u8> {
    let mut bytes = block.as_bytes().to_vec();
    let run = |from: usize| {
        block.as_bytes()[from..]
            .iter()
            .take_while(|b| **b == b'`')
            .count()
    };
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => {
                let open = run(i);
                let mut j = i + open;
                let mut end = None;
                while j < bytes.len() {
                    let close = run(j);
                    if close == open {
                        end = Some(j + close);
                        break;
                    }
                    j += close.max(1);
                }
                if let Some(end) = end {
                    for byte in &mut bytes[i..end] {
                        if *byte != b'\n' {
                            *byte = b' ';
                        }
                    }
                }
                i = end.unwrap_or(i + open);
            }
            _ => i += 1,
        }
    }
    bytes
}

/// Link destinations of inline links, images and reference definitions, with their lines.
fn links(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (first, block) in blocks(text) {
        let bytes = mask_code(&block);
        let line = |at: usize| first + bytes[..at].iter().filter(|b| **b == b'\n').count();
        let mut definitions = true;
        let mut start = 0;
        for row in bytes.split_inclusive(|b| *b == b'\n') {
            definitions = definitions
                && row.starts_with(b"[")
                && !row.starts_with(b"[^")
                && row
                    .windows(2)
                    .position(|w| w == b"]:")
                    .is_some_and(|colon| {
                        let dest = destination(&bytes, start + colon + 2);
                        if let Some((dest, _)) = dest {
                            out.push((line(start), dest));
                        }
                        true
                    });
            start += row.len();
        }
        for at in 0..bytes.len().saturating_sub(1) {
            let escapes = bytes[..at]
                .iter()
                .rev()
                .take_while(|b| **b == b'\\')
                .count();
            if &bytes[at..at + 2] != b"](" || escapes % 2 == 1 {
                continue;
            }
            if let Some((dest, end)) = destination(&bytes, at + 2)
                && closes(&bytes, end)
            {
                out.push((line(at), dest));
            }
        }
    }
    out
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

/// The destination that starts at `at`, as written, and where it ends.
fn destination(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let start = skip_space(bytes, at);
    let text = |from: usize, to: usize| String::from_utf8_lossy(&bytes[from..to]).into_owned();
    // Bounded, so a page full of unclosed links stays cheap.
    let limit = bytes.len().min(start + 2048);
    if bytes.get(start) == Some(&b'<') {
        let end = (start + 1..limit).find(|i| matches!(bytes[*i], b'>' | b'\n'))?;
        return (bytes[end] == b'>').then(|| (text(start + 1, end), end + 1));
    }
    let (mut end, mut depth) = (start, 0usize);
    while end < limit && !bytes[end].is_ascii_whitespace() {
        match bytes[end] {
            b'\\' => end += 1,
            b'(' => depth += 1,
            b')' if depth == 0 => break,
            b')' => depth -= 1,
            _ => {}
        }
        end += 1;
    }
    let end = end.min(bytes.len());
    Some((text(start, end), end))
}

/// Whether an inline link ends here, after an optional title.
fn closes(bytes: &[u8], at: usize) -> bool {
    let mut at = skip_space(bytes, at);
    let quote = match bytes.get(at) {
        Some(b'"') => Some(b'"'),
        Some(b'\'') => Some(b'\''),
        Some(b'(') => Some(b')'),
        _ => None,
    };
    if let Some(quote) = quote {
        let limit = bytes.len().min(at + 1000);
        let Some(end) = (at + 1..limit).find(|i| bytes[*i] == quote && bytes[*i - 1] != b'\\')
        else {
            return false;
        };
        at = skip_space(bytes, end + 1);
    }
    bytes.get(at) == Some(&b')')
}

/// Path parts below the project root, or `None` for what is not a file of the project.
fn resolve(dest: &str) -> Option<Vec<String>> {
    let path = dest.split(['#', '?']).next().unwrap_or_default();
    // A scheme, a drive letter or a protocol-relative address.
    let scheme = path.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    if path.is_empty() || scheme || path.starts_with("//") {
        return None;
    }
    let path = decode(path);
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
fn exists(root: &Path, parts: &[String]) -> bool {
    let mut current = root.to_path_buf();
    for part in parts {
        let listed = fs::read_dir(&current).map(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name() == part.as_str())
        });
        current.push(part);
        let Ok(meta) = current.symlink_metadata() else {
            return false;
        };
        if listed.is_ok_and(|found| !found) {
            return false;
        }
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

/// Index lines such as `- **Term**: meaning`.
fn duplicate_terms(file: &str, text: &str, out: &mut Vec<Warning>) {
    let mut seen = HashMap::new();
    for (first, block) in blocks(text) {
        let Some((term, _)) = list_item(&block)
            .and_then(|item| item.strip_prefix("**"))
            .and_then(|rest| rest.split_once("**"))
        else {
            continue;
        };
        let term = term.split_whitespace().collect::<Vec<_>>().join(" ");
        let line = *seen.entry(term.to_lowercase()).or_insert(first);
        if line != first {
            let message = format!("term \"{term}\" is already listed on line {line}");
            out.push(warning(file, first, message));
        }
    }
}
