//! Changes to a client's configuration as text splices: only Hypercoop's own characters are added or
//! removed, so that everything else stays byte for byte and a removal undoes an insertion.

use std::ops::Range;

use jsonc_parser::{
    CollectOptions, CommentCollectionStrategy, ParseOptions, ast, common::Ranged,
    cst::CstInputValue,
};
use serde_json::Value;
use toml_edit::{Document, InlineTable, Item, Table, Value as TomlValue};

use crate::installed::config_value;

fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |found| found + 1)
}

/// The end of the line's content, in front of its line break.
fn line_end(text: &str, at: usize) -> usize {
    let end = text[at..].find('\n').map_or(text.len(), |found| at + found);
    end - usize::from(text[..end].ends_with('\r'))
}

fn indent_of(text: &str, at: usize) -> &str {
    let line = &text[line_start(text, at)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// One level of indentation, as the file writes it.
fn unit(text: &str) -> &str {
    text.lines()
        .find_map(|line| {
            let width = line.len() - line.trim_start_matches([' ', '\t']).len();
            (width > 0 && width < line.len()).then(|| &line[..width])
        })
        .unwrap_or("  ")
}

/// The length of the block comment at the start of `text`. Its own slash does not end it.
fn block_comment(text: &str) -> usize {
    text[2..].find("*/").map_or(text.len(), |end| end + 4)
}

/// Past whitespace and comments, of JSONC and of TOML: neither allows the other's marks there.
fn skip_trivia(text: &str, mut at: usize) -> usize {
    loop {
        let rest = &text[at..];
        let trimmed = rest.trim_start();
        at += rest.len() - trimmed.len();
        if trimmed.starts_with("//") || trimmed.starts_with('#') {
            at = line_end(text, at);
        } else if trimmed.starts_with("/*") {
            at += block_comment(trimmed);
        } else {
            return at;
        }
    }
}

/// Whether `at`, reached from `from` over nothing but commas, whitespace and comments, lies at the
/// end of a comment that runs to the end of its line.
fn ends_in_line_comment(text: &str, mut from: usize, at: usize) -> bool {
    while from < at {
        let rest = &text[from..at];
        if rest.starts_with("//") || rest.starts_with('#') {
            from = line_end(text, from);
            if from >= at {
                return true;
            }
        } else if rest.starts_with("/*") {
            from += block_comment(rest);
        } else {
            from += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    false
}

fn comma_follows(text: &str, last: Option<&Range<usize>>) -> bool {
    last.is_some_and(|last| text[skip_trivia(text, last.end)..].starts_with(','))
}

/// The indentation of a new member, `None` in a group written on one line. A line break inside a
/// member does not count: a TOML 1.0 inline table may hold one, but not between its keys.
fn member_indent(text: &str, group: &Range<usize>, members: &[Range<usize>]) -> Option<String> {
    let mut at = group.start;
    let mut several_lines = false;
    for member in members {
        several_lines |= text[at..member.start].contains('\n');
        at = member.end;
    }
    several_lines |= text[at..group.end].contains('\n');
    several_lines.then(|| match members.last() {
        Some(last) => indent_of(text, last.start).to_owned(),
        None => format!("{}{}", indent_of(text, group.end - 1), unit(text)),
    })
}

/// Adds `member` to the group that spans `group`, braces included, after its `members`.
fn append(text: &str, group: Range<usize>, members: &[Range<usize>], member: &str) -> String {
    let at = text[..group.end - 1].trim_end().len();
    let last = members.last();
    let trailing = comma_follows(text, last);
    let mut piece = match member_indent(text, &group, members) {
        Some(indent) => format!("{}{indent}{member}", eol(text)),
        None if last.is_some() => format!(" {member}"),
        None => member.to_owned(),
    };
    if trailing {
        piece.push(',');
    }
    let mut after = text.to_owned();
    after.insert_str(at, &piece);
    if let Some(last) = last
        && !trailing
    {
        after.insert(last.end, ',');
    }
    after
}

/// Removes `members[index]` of the group that starts at `open`, the exact inverse of `append`.
fn cut(text: &str, open: usize, members: &[Range<usize>], index: usize) -> String {
    let member = members[index].clone();
    let mut start = text[..member.start].trim_end().len();
    let next = skip_trivia(text, member.end);
    // Joining the lines must not put what follows the member behind a comment above it. Only the
    // space between two members can hold that comment: a value may contain the same characters.
    let above = index
        .checked_sub(1)
        .map_or(open + 1, |previous| members[previous].end);
    let comma = text[next..].starts_with(',') && text[member.end..next].trim().is_empty();
    let end = if comma { next + 1 } else { member.end };
    if !text[end..line_end(text, end)].trim().is_empty() && ends_in_line_comment(text, above, start)
    {
        start = member.start;
    }
    let mut after = text.to_owned();
    if text[next..].starts_with(',') {
        if next == member.end {
            let mut end = next + 1;
            if index == 0 && start == member.start {
                end = text.len() - text[end..].trim_start_matches([' ', '\t']).len();
            }
            after.replace_range(start..end, "");
        } else {
            after.remove(next);
            after.replace_range(start..member.end, "");
        }
        return after;
    }
    after.replace_range(start..member.end, "");
    if index > 0 {
        let comma = skip_trivia(&after, members[index - 1].end);
        if after[comma..].starts_with(',') {
            after.remove(comma);
        }
    }
    after
}

/// `indent` is `None` inside a group written on one line.
fn render(value: &CstInputValue, indent: Option<&str>, text: &str, trailing: bool) -> String {
    let quoted = |value: &str| Value::from(value).to_string();
    match value {
        CstInputValue::Null => "null".into(),
        CstInputValue::Bool(value) => value.to_string(),
        CstInputValue::Number(value) => value.clone(),
        CstInputValue::String(value) => quoted(value),
        CstInputValue::Array(items) => {
            let items: Vec<_> = items
                .iter()
                .map(|item| render(item, None, text, false))
                .collect();
            format!("[{}]", items.join(", "))
        }
        CstInputValue::Object(entries) => {
            let inner = indent.map(|indent| format!("{indent}{}", unit(text)));
            let entries: Vec<_> = entries
                .iter()
                .map(|(key, value)| {
                    let value = render(value, inner.as_deref(), text, trailing);
                    format!("{}: {value}", quoted(key))
                })
                .collect();
            match (indent, &inner) {
                (Some(indent), Some(inner)) if !entries.is_empty() => {
                    let eol = eol(text);
                    let entries = entries.join(&format!(",{eol}{inner}"));
                    let comma = if trailing { "," } else { "" };
                    format!("{{{eol}{inner}{entries}{comma}{eol}{indent}}}")
                }
                _ => format!("{{{}}}", entries.join(", ")),
            }
        }
    }
}

fn parse(text: &str) -> Result<Option<ast::Value<'_>>, String> {
    let collect = CollectOptions {
        comments: CommentCollectionStrategy::Off,
        tokens: false,
    };
    jsonc_parser::parse_to_ast(text, &collect, &ParseOptions::default())
        .map(|parsed| parsed.value)
        .map_err(|error| error.to_string())
}

fn range(node: &impl Ranged) -> Range<usize> {
    node.range().start..node.range().end
}

/// The last of two equal keys is the one that counts.
fn position(object: &ast::Object<'_>, name: &str) -> Option<usize> {
    object
        .properties
        .iter()
        .rposition(|property| property.name.as_str() == name)
}

/// The value at `path`, with the group that holds it and its position there.
struct Found<'a> {
    value: ast::Value<'a>,
    open: usize,
    members: Vec<Range<usize>>,
    index: usize,
}

fn find<'a>(text: &'a str, path: &[&str]) -> Result<Option<Found<'a>>, String> {
    let Some(mut value) = parse(text)? else {
        return Ok(None);
    };
    let (mut open, mut members, mut index) = (0, Vec::new(), 0);
    for part in path {
        let ast::Value::Object(mut object) = value else {
            return Ok(None);
        };
        let Some(found) = position(&object, part) else {
            return Ok(None);
        };
        open = range(&object).start;
        members = object.properties.iter().map(range).collect();
        index = found;
        value = object.properties.swap_remove(found).value;
    }
    Ok(Some(Found {
        value,
        open,
        members,
        index,
    }))
}

/// Where the value at `path` stands. `None` also for a TOML table with a header.
fn value_range(text: &str, path: &[&str], toml: bool) -> Result<Option<Range<usize>>, String> {
    if !toml {
        return Ok(find(text, path)?.map(|found| range(&found.value)));
    }
    let document = Document::parse(text).map_err(|error| error.to_string())?;
    let item = path.iter().try_fold(document.as_item(), |item, part| {
        item.as_table_like()?.get(part)
    });
    Ok(item.and_then(Item::as_value).and_then(TomlValue::span))
}

/// The value at `path` as the file writes it.
pub fn written(text: &str, path: &[&str], toml: bool) -> Option<String> {
    let range = value_range(text, path, toml).ok()??;
    Some(text[range].to_owned())
}

/// Puts `written` in the place of the value at `path`.
pub fn put_back(text: &str, path: &[&str], toml: bool, written: &str) -> Result<String, String> {
    let range = value_range(text, path, toml)?.ok_or("a value without a position")?;
    let mut after = text.to_owned();
    after.replace_range(range, written);
    Ok(after)
}

/// Writes `value` at `path`, creating the objects that are missing on the way.
pub fn json_set(text: &str, path: &[&str], value: CstInputValue) -> Result<String, String> {
    let Some(mut node) = parse(text)? else {
        let gap = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            eol(text)
        };
        let started = format!("{text}{gap}{{{}}}{}", eol(text), eol(text));
        return json_set(&started, path, value);
    };
    let nested = |from: usize, value: CstInputValue| {
        path[from..].iter().rev().fold(value, |value, key| {
            CstInputValue::Object(vec![((*key).into(), value)])
        })
    };
    for (depth, part) in path.iter().enumerate() {
        let group = range(&node);
        let ast::Value::Object(mut object) = node else {
            return Err("the JSON configuration must be an object".into());
        };
        let Some(found) = position(&object, part) else {
            let members: Vec<_> = object.properties.iter().map(range).collect();
            let indent = member_indent(text, &group, &members);
            let rendered = render(
                &nested(depth + 1, value),
                indent.as_deref(),
                text,
                comma_follows(text, members.last()),
            );
            let member = format!("{}: {rendered}", Value::from(*part));
            return Ok(append(text, group, &members, &member));
        };
        let child = object.properties.swap_remove(found);
        if depth + 1 == path.len() || !matches!(child.value, ast::Value::Object(_)) {
            let indent = text[group]
                .contains('\n')
                .then(|| indent_of(text, child.range.start));
            let mut after = text.to_owned();
            after.replace_range(
                range(&child.value),
                &render(&nested(depth + 1, value), indent, text, false),
            );
            return Ok(after);
        }
        node = child.value;
    }
    Err("an empty path".into())
}

/// Appends `item` to the list at `path`.
pub fn json_push(text: &str, path: &[&str], item: &str) -> Result<String, String> {
    let Some(Found {
        value: ast::Value::Array(list),
        ..
    }) = find(text, path)?
    else {
        return Err("not a list".into());
    };
    let members: Vec<_> = list.elements.iter().map(range).collect();
    let item = Value::from(item).to_string();
    Ok(append(text, range(&list), &members, &item))
}

/// Removes the member at `path`; with `only_if_empty`, only when it holds nothing, not even a comment.
pub fn json_remove(text: &str, path: &[&str], only_if_empty: bool) -> Result<String, String> {
    let Some(found) = find(text, path)? else {
        return Ok(text.to_owned());
    };
    if only_if_empty {
        let inner: String = text[range(&found.value)]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if inner != "{}" && inner != "[]" {
            return Ok(text.to_owned());
        }
    }
    Ok(cut(text, found.open, &found.members, found.index))
}

/// Removes the last `item` of the list at `path`.
pub fn json_remove_item(text: &str, path: &[&str], item: &str) -> Result<String, String> {
    let Some(Found {
        value: ast::Value::Array(list),
        ..
    }) = find(text, path)?
    else {
        return Ok(text.to_owned());
    };
    let members: Vec<_> = list.elements.iter().map(range).collect();
    let found = list.elements.iter().rposition(
        |element| matches!(element, ast::Value::StringLit(text) if text.value.as_ref() == item),
    );
    Ok(match found {
        Some(index) => cut(text, range(&list).start, &members, index),
        None => text.to_owned(),
    })
}

fn span(value: &TomlValue) -> Result<Range<usize>, String> {
    value
        .span()
        .ok_or_else(|| "a value without a position".into())
}

/// Where the last key of a table itself ends.
fn last_end(table: &Table) -> Option<usize> {
    table
        .iter()
        .filter_map(|(_, item)| match item {
            Item::Value(value) => value.span().map(|span| span.end),
            Item::Table(child) if child.is_dotted() => last_end(child),
            _ => None,
        })
        .max()
}

/// The members in the order they are written, a dotted key under its whole name.
fn inline_members(table: &InlineTable) -> Vec<(String, Range<usize>)> {
    let mut members = Vec::new();
    for (name, value) in table.iter() {
        if let TomlValue::InlineTable(child) = value
            && child.is_dotted()
        {
            let inner = inline_members(child).into_iter();
            members.extend(inner.map(|(rest, range)| (format!("{name}.{rest}"), range)));
        } else if let (Some(key), Some(value)) =
            (table.key(name).and_then(|key| key.span()), value.span())
        {
            members.push((name.to_owned(), key.start..value.end));
        }
    }
    members.sort_by_key(|(_, range)| range.start);
    members
}

fn nest(path: &[&str], value: &TomlValue) -> String {
    path.iter()
        .rev()
        .fold(value.to_string().trim().to_owned(), |value, key| {
            format!("{{ {key} = {value} }}")
        })
}

fn inline_set(
    text: &str,
    table: &InlineTable,
    group: Range<usize>,
    path: &[&str],
    value: &TomlValue,
) -> Result<String, String> {
    let (first, rest) = path.split_first().ok_or("an empty path")?;
    match table.get(first) {
        Some(existing) => match existing {
            TomlValue::InlineTable(child) if !rest.is_empty() => {
                inline_set(text, child, span(existing)?, rest, value)
            }
            _ => {
                let mut after = text.to_owned();
                after.replace_range(span(existing)?, &nest(rest, value));
                Ok(after)
            }
        },
        None => {
            let members: Vec<_> = inline_members(table)
                .into_iter()
                .map(|(_, range)| range)
                .collect();
            let member = format!("{first} = {}", nest(rest, value));
            Ok(append(text, group, &members, &member))
        }
    }
}

/// Writes `value` at the dotted `path`, as a line of the table or in a new table at the end.
pub fn toml_set(text: &str, path: &[&str], value: &TomlValue) -> Result<String, String> {
    let document = Document::parse(text).map_err(|error| error.to_string())?;
    let (last, parents) = path.split_last().ok_or("an empty path")?;
    let rendered = value.to_string();
    let rendered = rendered.trim();
    let mut table = document.as_table();
    // The nearest table with a header of its own, or the root, and how deep it is.
    let (mut header, mut depth) = (table, 0);
    let mut reached = true;
    for (index, part) in parents.iter().enumerate() {
        match table.get(part) {
            Some(Item::Table(child)) => {
                table = child;
                if !child.is_dotted() && !child.is_implicit() {
                    (header, depth) = (child, index + 1);
                }
            }
            Some(Item::Value(inline_value @ TomlValue::InlineTable(inline))) => {
                let group = span(inline_value)?;
                return inline_set(text, inline, group, &path[index + 1..], value);
            }
            Some(Item::ArrayOfTables(_)) => {
                return Err(format!("{} is not a table", path[..=index].join(".")));
            }
            Some(_) => return toml_set(&toml_remove(text, &path[..=index])?, path, value),
            None => {
                reached = false;
                break;
            }
        }
    }
    let mut after = text.to_owned();
    if reached && let Some(existing) = table.get(last).and_then(Item::as_value) {
        after.replace_range(span(existing)?, rendered);
        return Ok(after);
    }
    let eol = eol(text);
    if reached && (table.is_dotted() || !table.is_implicit()) {
        let key = if table.is_dotted() {
            path[depth..].join(".")
        } else {
            (*last).to_owned()
        };
        let end = last_end(header).or_else(|| header.span().map(|span| span.start));
        let at = line_end(text, end.ok_or("a table without a position")?);
        // The line break moves behind our key, so it must be the one that this line has.
        let eol = match &text[at..] {
            rest if rest.starts_with("\r\n") => "\r\n",
            rest if rest.starts_with('\n') => "\n",
            _ => eol,
        };
        after.insert_str(at, &format!("{eol}{key} = {rendered}"));
        return Ok(after);
    }
    let ends = text.ends_with('\n');
    let gap = match (text.is_empty(), ends) {
        (true, _) => String::new(),
        (false, true) => eol.to_owned(),
        (false, false) => eol.repeat(2),
    };
    let tail = if ends || text.is_empty() { eol } else { "" };
    after.push_str(&format!(
        "{gap}[{}]{eol}{last} = {rendered}{tail}",
        parents.join(".")
    ));
    Ok(after)
}

fn without_line_break(text: &str) -> &str {
    text.strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text)
}

/// Removes the lines from `start` to the content end `end`.
fn cut_lines(text: &str, start: usize, end: usize) -> String {
    let mut after = text.to_owned();
    match text[end..].find('\n') {
        Some(found) => after.replace_range(start..end + found + 1, ""),
        // The file did not end with a line break before these lines were added.
        None => {
            after.truncate(without_line_break(&text[..start]).len());
        }
    }
    after
}

/// Where a table and each table below it start and end, without what stands between them.
fn own_lines(table: &Table, found: &mut Vec<Range<usize>>) {
    if !table.is_implicit()
        && !table.is_dotted()
        && let Some(header) = table.span()
    {
        found.push(header.start..last_end(table).unwrap_or(header.start));
    }
    for (_, item) in table {
        match item {
            Item::Table(child) => own_lines(child, found),
            Item::ArrayOfTables(children) => {
                children.iter().for_each(|child| own_lines(child, found));
            }
            _ => {}
        }
    }
}

/// Removes the key or table at `path`, a table with its subtables.
pub fn toml_remove(text: &str, path: &[&str]) -> Result<String, String> {
    let document = Document::parse(text).map_err(|error| error.to_string())?;
    let (last, parents) = path.split_last().ok_or("an empty path")?;
    let mut table = document.as_table();
    for (index, part) in parents.iter().enumerate() {
        match table.get(part) {
            Some(Item::Table(child)) => table = child,
            Some(Item::Value(inline_value @ TomlValue::InlineTable(inline))) => {
                let mut inline = inline;
                let mut open = span(inline_value)?.start;
                for part in &path[index + 1..path.len() - 1] {
                    let Some(child_value @ TomlValue::InlineTable(child)) = inline.get(part) else {
                        return Ok(text.to_owned());
                    };
                    open = span(child_value)?.start;
                    inline = child;
                }
                let members = inline_members(inline);
                let Some(found) = members.iter().position(|(name, _)| name == last) else {
                    return Ok(text.to_owned());
                };
                let ranges: Vec<_> = members.into_iter().map(|(_, range)| range).collect();
                return Ok(cut(text, open, &ranges, found));
            }
            _ => return Ok(text.to_owned()),
        }
    }
    match table.get(last) {
        Some(Item::Value(value)) => {
            let span = span(value)?;
            let start = line_start(text, span.start);
            Ok(cut_lines(text, start, line_end(text, span.end)))
        }
        Some(Item::Table(child)) => {
            if child.is_dotted() {
                // A dotted key is a line of its own.
                let mut after = text.to_owned();
                for (name, _) in child {
                    let mut deeper = path.to_vec();
                    deeper.push(name);
                    after = toml_remove(&after, &deeper)?;
                }
                return Ok(after);
            }
            let mut tables = Vec::new();
            own_lines(child, &mut tables);
            // From the last one, so that the positions of the others hold.
            tables.sort_by_key(|lines| std::cmp::Reverse(lines.start));
            Ok(tables.into_iter().fold(text.to_owned(), |after, lines| {
                cut_table(&after, lines.start, lines.end)
            }))
        }
        _ => Ok(text.to_owned()),
    }
}

/// Removes the table at `path` when no key is in it. Of a table with subtables only the header goes.
pub fn toml_remove_empty(text: &str, path: &[&str]) -> Result<String, String> {
    let document = Document::parse(text).map_err(|error| error.to_string())?;
    let item = path.iter().try_fold(document.as_item(), |item, part| {
        item.as_table_like()?.get(part)
    });
    match item {
        Some(Item::Table(table))
            if !table.is_implicit()
                && !table.is_dotted()
                && table.iter().all(|(_, item)| {
                    item.is_array_of_tables()
                        || item.as_table().is_some_and(|child| !child.is_dotted())
                }) =>
        {
            let header = table.span().ok_or("a table without a position")?;
            // A comment on the header line is the user's, so the line stays.
            if text[header.end..line_end(text, header.end)].contains('#') {
                return Ok(text.to_owned());
            }
            Ok(cut_table(text, header.start, header.start))
        }
        Some(Item::Value(TomlValue::InlineTable(table))) if table.is_empty() => {
            toml_remove(text, path)
        }
        _ => Ok(text.to_owned()),
    }
}

/// Removes a table's own lines, with the blank line in front of them.
fn cut_table(text: &str, header: usize, end: usize) -> String {
    let mut start = line_start(text, header);
    let above = without_line_break(&text[..start]);
    if above.ends_with('\n') {
        start = above.len();
    }
    cut_lines(text, start, line_end(text, end))
}

/// Whether `path` is a table that only its subtables name, so that it has no header.
pub fn toml_implicit(text: &str, path: &str) -> bool {
    Document::parse(text).is_ok_and(|document| {
        path.split('.')
            .try_fold(document.as_item(), |item, part| {
                item.as_table_like()?.get(part)
            })
            .and_then(Item::as_table)
            .is_some_and(Table::is_implicit)
    })
}

/// The comments of a TOML or JSONC document and where they start, strings skipped.
pub fn comments(text: &str, toml: bool) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find(['"', '\'', '#', '/']) {
        at += start;
        let rest = &text[at..];
        let quote = ["\"\"\"", "'''", "\"", "'"]
            .into_iter()
            .find(|quote| (toml || quote.len() == 1) && rest.starts_with(quote));
        let length = if let Some(quote) = quote {
            let bytes = rest.as_bytes();
            let mut end = quote.len();
            while end < bytes.len() && !bytes[end..].starts_with(quote.as_bytes()) {
                let escapes = !toml || quote.starts_with('"');
                end += 1 + usize::from(bytes[end] == b'\\' && escapes);
            }
            end += quote.len();
            // A long string may end in quotes of its own.
            while quote.len() == 3 && bytes.get(end) == Some(&bytes[0]) {
                end += 1;
            }
            end.min(rest.len())
        } else if (toml && rest.starts_with('#')) || (!toml && rest.starts_with("//")) {
            let end = rest.find('\n').unwrap_or(rest.len());
            found.push((at, rest[..end].trim_end()));
            end
        } else if !toml && rest.starts_with("/*") {
            let end = block_comment(rest);
            found.push((at, &rest[..end]));
            end
        } else {
            1
        };
        at += length;
    }
    found
}

/// Takes `path`, and whatever it leaves empty, out of a parsed document.
fn strip(value: &mut Value, path: &[&str], item: Option<&str>) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    let Some(object) = value.as_object_mut() else {
        return;
    };
    let Some(child) = object.get_mut(*first) else {
        return;
    };
    let drop = if !rest.is_empty() && child.is_object() {
        strip(child, rest, item);
        child.as_object().is_some_and(serde_json::Map::is_empty)
    } else if *first == "instructions" || *first == "enabledMcpjsonServers" {
        match child.as_array_mut() {
            Some(list) => {
                list.retain(|entry| entry.as_str() != item);
                list.is_empty()
            }
            None => true,
        }
    } else {
        true
    };
    if drop {
        object.remove(*first);
    }
}

/// Fails unless the two texts parse and differ only in `keys`, of which lists only in `item`.
pub fn check(
    relative: &str,
    before: &str,
    after: &str,
    keys: &[String],
    item: Option<&str>,
) -> Result<(), String> {
    let read = |text: &str| {
        config_value(relative, text).map(|mut value| {
            for key in keys {
                let path: Vec<_> = key.split('.').collect();
                strip(&mut value, &path, item);
            }
            value
        })
    };
    match (read(before), read(after)) {
        (Some(before), Some(after)) if before == after => Ok(()),
        _ => Err(
            "the change would touch more than Hypercoop's own entries, or the file cannot be \
                  parsed, so nothing was written"
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_insertion_and_its_removal_give_back_the_same_bytes() {
        let path = ["mcpServers", "hypercoop"];
        let entry = || {
            CstInputValue::Object(vec![
                ("command".into(), "hypercoop".into()),
                ("args".into(), CstInputValue::Array(vec!["mcp".into()])),
            ])
        };
        for before in [
            "{\"mcpServers\": {\"my\": {\"command\": \"x\"}}}",
            "{\"zeta\":1,\"mcpServers\":{\"a\":{}}}\n",
            "{\n  \"mcpServers\": {\"my\": {}},\n  \"a\": 1\n}\n",
            "{\n  \"mcpServers\": {\n    \"my\": 1 // mine\n  }\n}\n",
            "{\r\n\t\"mcpServers\": {\r\n\t\t\"my\": 1, /* mine */\r\n\t}\r\n}",
            "{\n  \"mcpServers\": {\n  }\n}\n",
            "{\"mcpServers\": {}}",
            "{\n  \"mcpServers\": {\n    // none yet\n  }\n}\n",
        ] {
            let after = json_set(before, &path, entry()).unwrap();
            assert_ne!(after, before);
            let keys = ["mcpServers.hypercoop".into()];
            check(".claude.json", before, &after, &keys, None).unwrap();
            if !before.contains('\n') {
                assert!(!after.contains('\n'), "{after}");
            }
            let back = json_remove(&after, &path, false).unwrap();
            assert_eq!(back, before, "{after}");
        }
    }

    #[test]
    fn a_comment_above_a_member_never_swallows_what_shares_its_line() {
        for (before, after) in [
            (
                "{\n  // c\n  \"k\": 1, \"b\": 2\n}",
                "{\n  // c\n  \"b\": 2\n}",
            ),
            (
                "{\n  \"a\": 0, // c\n  \"k\": 1}",
                "{\n  \"a\": 0 // c\n  }",
            ),
            (
                "{\n  // c\n  \"k\": 1 /* x\n */, \"b\": 2\n}",
                "{\n  // c\n   /* x\n */ \"b\": 2\n}",
            ),
            (
                "{\n  \"a\": \"//\", // c\n  \"k\": 1, \"b\": 2}",
                "{\n  \"a\": \"//\", // c\n   \"b\": 2}",
            ),
            (
                "{\n  \"a\": 0, /* b */ // c\n  \"k\": 1}",
                "{\n  \"a\": 0 /* b */ // c\n  }",
            ),
            (
                "{ /*/ x */ // c\n  \"k\": 1, \"b\": 2}",
                "{ /*/ x */ // c\n  \"b\": 2}",
            ),
            (
                "{ // c\n  \"k\": 1 /* x */, \"b\": 2}",
                "{ // c\n   /* x */ \"b\": 2}",
            ),
        ] {
            assert_eq!(json_remove(before, &["k"], false).unwrap(), after);
        }
    }

    #[test]
    fn a_comment_that_starts_with_a_slash_ends_at_its_own_mark() {
        let text = "{ /*/ \"x */ \"a\": 1 } // c";
        assert_eq!(comments(text, false), [(2, "/*/ \"x */"), (21, "// c")]);
    }

    #[test]
    fn a_list_item_and_its_removal_give_back_the_same_bytes() {
        for before in [
            "{\"instructions\": [\"a.md\"]}",
            "{\n  \"instructions\": [\n    \"a.md\", // a\n  ]\n}\n",
            "{\"instructions\": []}",
        ] {
            let after = json_push(before, &["instructions"], "r.md").unwrap();
            let back = json_remove_item(&after, &["instructions"], "r.md").unwrap();
            assert_eq!(back, before, "{after}");
        }
    }

    #[test]
    fn a_toml_insertion_and_its_removal_give_back_the_same_bytes() {
        let crlf = "[agents.reviewer]\r\nmodel = 'x'\r\n";
        for before in [
            "",
            "model = 'x'",
            "model = 'x'\n",
            "[agents]\ncustom = true # c\n\n# BEGIN hypercompact-skills MCP\n[mcp_servers.h]\ncommand = 'h'\n# END hypercompact-skills MCP\n",
            "agents = { custom = true }\nmcp_servers = { o = { command = 'o' } }\n",
            "agents.custom = true\n\n[other]\nz = 1\n",
            crlf,
            "[mcp_servers.other]\ncommand = 'o'",
        ] {
            let mut after = before.to_owned();
            for (path, value) in [
                (&["agents", "max_depth"][..], TomlValue::from(1)),
                (&["mcp_servers", "hypercoop", "command"], "hypercoop".into()),
                (&["mcp_servers", "hypercoop", "args"], "mcp".into()),
            ] {
                after = toml_set(&after, path, &value).unwrap();
            }
            let keys = ["agents.max_depth".into(), "mcp_servers.hypercoop".into()];
            check(".codex/config.toml", before, &after, &keys, None).unwrap();
            let mut back = toml_remove(&after, &["mcp_servers", "hypercoop"]).unwrap();
            back = toml_remove(&back, &["agents", "max_depth"]).unwrap();
            // What the record lists as added by us.
            if !before.contains("agents") || toml_implicit(before, "agents") {
                back = toml_remove_empty(&back, &["agents"]).unwrap();
            }
            assert_eq!(back, before, "{after:?}");
        }
    }

    #[test]
    fn a_table_goes_with_its_subtables_and_nothing_between_them() {
        let text = "[a.hypercoop]\nx = 1\n\n# mine\n[b]\ny = 2\n\n[a.hypercoop.env]\nZ = '1'\n";
        let after = toml_remove(text, &["a", "hypercoop"]).unwrap();
        assert_eq!(after, "\n# mine\n[b]\ny = 2\n");
        let text = "[a.hypercoop]\nx = 1\n[[a.hypercoop.l]]\ny = 2\n[b]\n[[a.hypercoop.l]]\n[a.hypercoop.l.m]\nz = 3\n";
        assert_eq!(toml_remove(text, &["a", "hypercoop"]).unwrap(), "[b]\n");
    }

    #[test]
    fn a_change_to_anything_else_is_refused() {
        let keys = ["env.X".to_owned()];
        let check = |before, after| check("s.json", before, after, &keys, None);
        assert!(check("{\"a\":1}", "{\"a\":1,\"env\":{\"X\":\"3\"}}").is_ok());
        assert!(check("{\"a\":1}", "{\"a\":2,\"env\":{\"X\":\"3\"}}").is_err());
        assert!(check("{\"a\":1}", "{\"a\":1").is_err());
    }
}
