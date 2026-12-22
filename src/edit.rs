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

/// Past whitespace and comments.
fn skip_trivia(text: &str, mut at: usize) -> usize {
    loop {
        let rest = &text[at..];
        let trimmed = rest.trim_start();
        at += rest.len() - trimmed.len();
        if trimmed.starts_with("//") {
            at = line_end(text, at);
        } else if trimmed.starts_with("/*") {
            at += trimmed.find("*/").map_or(trimmed.len(), |end| end + 2);
        } else {
            return at;
        }
    }
}

fn comma_follows(text: &str, last: Option<&Range<usize>>) -> bool {
    last.is_some_and(|last| text[skip_trivia(text, last.end)..].starts_with(','))
}

/// The indentation of a new member, `None` in a group written on one line.
fn member_indent(text: &str, group: &Range<usize>, last: Option<&Range<usize>>) -> Option<String> {
    text[group.clone()].contains('\n').then(|| match last {
        Some(last) => indent_of(text, last.start).to_owned(),
        None => format!("{}{}", indent_of(text, group.end - 1), unit(text)),
    })
}

/// Adds `member` to the group that spans `group`, braces included, after the `last` one.
fn append(text: &str, group: Range<usize>, last: Option<Range<usize>>, member: &str) -> String {
    let at = text[..group.end - 1].trim_end().len();
    let trailing = comma_follows(text, last.as_ref());
    let mut piece = match member_indent(text, &group, last.as_ref()) {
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

/// Removes `members[index]` of a group, the exact inverse of `append`.
fn cut(text: &str, members: &[Range<usize>], index: usize) -> String {
    let member = members[index].clone();
    let mut start = text[..member.start].trim_end().len();
    let next = skip_trivia(text, member.end);
    // Joining the lines must not put what follows the member behind a comment above it.
    let end = if text[next..].starts_with(',') {
        next + 1
    } else {
        member.end
    };
    if text[start..member.start].contains('\n')
        && !text[end..line_end(text, end)].trim().is_empty()
        && text[line_start(text, start)..start].contains("//")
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
    members: Vec<Range<usize>>,
    index: usize,
}

fn find<'a>(text: &'a str, path: &[&str]) -> Result<Option<Found<'a>>, String> {
    let Some(mut value) = parse(text)? else {
        return Ok(None);
    };
    let (mut members, mut index) = (Vec::new(), 0);
    for part in path {
        let ast::Value::Object(mut object) = value else {
            return Ok(None);
        };
        let Some(found) = position(&object, part) else {
            return Ok(None);
        };
        members = object.properties.iter().map(range).collect();
        index = found;
        value = object.properties.swap_remove(found).value;
    }
    Ok(Some(Found {
        value,
        members,
        index,
    }))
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
            let last = object.properties.last().map(range);
            let indent = member_indent(text, &group, last.as_ref());
            let rendered = render(
                &nested(depth + 1, value),
                indent.as_deref(),
                text,
                comma_follows(text, last.as_ref()),
            );
            let member = format!("{}: {rendered}", Value::from(*part));
            return Ok(append(text, group, last, &member));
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
    let last = list.elements.last().map(range);
    let item = Value::from(item).to_string();
    Ok(append(text, range(&list), last, &item))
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
    Ok(cut(text, &found.members, found.index))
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
        Some(index) => cut(text, &members, index),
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

fn inline_members(table: &InlineTable) -> Vec<(String, Range<usize>)> {
    table
        .iter()
        .filter_map(|(name, value)| {
            let start = table.key(name)?.span()?.start;
            Some((name.to_owned(), start..value.span()?.end))
        })
        .collect()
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
            let last = inline_members(table).pop().map(|(_, range)| range);
            let member = format!("{first} = {}", nest(rest, value));
            Ok(append(text, group, last, &member))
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
            Some(_) => {
                let without = toml_remove(text, &path[..=index])?;
                // An array of tables cannot be taken out as one key.
                if without == text {
                    return Err(format!("{} is not a table", path[..=index].join(".")));
                }
                return toml_set(&without, path, value);
            }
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

/// Removes the lines from `start` to the content end `end`.
fn cut_lines(text: &str, start: usize, end: usize) -> String {
    let mut after = text.to_owned();
    match text[end..].find('\n') {
        Some(found) => after.replace_range(start..end + found + 1, ""),
        // The file did not end with a line break before these lines were added.
        None => {
            let head = &text[..start];
            let head = head
                .strip_suffix("\r\n")
                .or_else(|| head.strip_suffix('\n'))
                .unwrap_or(head);
            after.truncate(head.len());
        }
    }
    after
}

/// Removes the key or table at `path`, a table with its subtables.
pub fn toml_remove(text: &str, path: &[&str]) -> Result<String, String> {
    let document = Document::parse(text).map_err(|error| error.to_string())?;
    let (last, parents) = path.split_last().ok_or("an empty path")?;
    let mut table = document.as_table();
    for (index, part) in parents.iter().enumerate() {
        match table.get(part) {
            Some(Item::Table(child)) => table = child,
            Some(Item::Value(TomlValue::InlineTable(inline))) => {
                let mut inline = inline;
                for part in &path[index + 1..path.len() - 1] {
                    let Some(TomlValue::InlineTable(child)) = inline.get(part) else {
                        return Ok(text.to_owned());
                    };
                    inline = child;
                }
                let members = inline_members(inline);
                let Some(found) = members.iter().position(|(name, _)| name == last) else {
                    return Ok(text.to_owned());
                };
                let ranges: Vec<_> = members.into_iter().map(|(_, range)| range).collect();
                return Ok(cut(text, &ranges, found));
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
            // Subtables and dotted keys first, each on its own lines.
            let inner: Vec<String> = child
                .iter()
                .filter(|(_, item)| child.is_dotted() || item.is_table())
                .map(|(name, _)| name.to_owned())
                .collect();
            if let Some(name) = inner.last() {
                let mut deeper = path.to_vec();
                deeper.push(name);
                let after = toml_remove(text, &deeper)?;
                return if after == text {
                    Ok(after)
                } else {
                    toml_remove(&after, path)
                };
            }
            // An implicit table has no lines of its own.
            let (false, false, Some(header)) =
                (child.is_implicit(), child.is_dotted(), child.span())
            else {
                return Ok(text.to_owned());
            };
            let end = last_end(child).unwrap_or(header.start);
            Ok(cut_table(text, header.start, end))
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
                && table
                    .iter()
                    .all(|(_, item)| item.as_table().is_some_and(|child| !child.is_dotted())) =>
        {
            let header = table.span().ok_or("a table without a position")?;
            // A comment on the header line is the user's, so the line stays.
            if text[header.start..line_end(text, header.start)].contains('#') {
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
    let blank = eol(text);
    if text[..start].ends_with(&blank.repeat(2)) {
        start -= blank.len();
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
        ] {
            assert_eq!(json_remove(before, &["k"], false).unwrap(), after);
        }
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
