//! Editing a TOML file as text, the way a person wrote it.
//!
//! `engineer.toml` and `project.toml` are read and edited by people: a rewrite that lost their
//! comments, ordering or blank lines would be a betrayal. [`set_value`] rewrites exactly the one
//! line a key belongs on — replacing it when the key is there, joining the end of its table when it
//! is not, appending a missing table at the end — and parses the result before anything is written:
//! a file harness cannot edit safely is left exactly as it was, and the human is told what to add
//! by hand.
//!
//! [`format_value`], [`format_key`] and [`format_table`] are the writer shapes harness itself
//! emits: a value as TOML writes it, a bare-or-quoted key, and one `[table]` block for a human to
//! paste. A string that would stay readable as a literal keeps its single quotes, so regexes and
//! Windows paths survive an edit.
//!
//! The reading is `toml_edit`'s (ground rule 7: a parser where a maintained one exists is borrowed,
//! not rebuilt); what is harness's own is the writing — where a new line or a new table goes.
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{Map, Value};
use toml_edit::{Decor, DocumentMut, Item, Table, Value as TomlValue};

use crate::bail;
use crate::config;
use crate::util::{self, Result};

// --- the writer -----------------------------------------------------------------------------------------

/// A character TOML does not allow raw inside a string or a comment (the tab aside).
fn is_control(char: char) -> bool {
    let code = char as u32;
    code < 0x20 || code == 0x7F
}

/// Plain text gets ordinary double quotes. A literal string keeps regexes and Windows paths
/// readable, so it is used when the text has a backslash or a double quote and nothing a literal
/// string cannot hold.
fn quote(text: &str) -> String {
    let plain = !text.contains('\'') && !text.chars().any(is_control);
    if plain && (text.contains('\\') || text.contains('"')) {
        return format!("'{}'", text);
    }
    let mut out = String::from("\"");
    for char in text.chars() {
        match char {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if is_control(other) => out.push_str(&format!("\\u{:04x}", other as u32)),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// A key as TOML writes it: bare when it can be, quoted when it holds a dot, a space or anything else.
pub fn format_key(key: &str) -> String {
    static BARE: OnceLock<Regex> = OnceLock::new();
    let bare = BARE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_-]+$").expect("bare key pattern"));
    if bare.is_match(key) {
        key.to_string()
    } else {
        quote(key)
    }
}

/// A value as TOML writes it: `true`, `90`, `"text"`, `["a", "b"]`.
pub fn format_value(value: &Value) -> Result<String> {
    Ok(match value {
        Value::Bool(flag) => (if *flag { "true" } else { "false" }).to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => quote(text),
        Value::Array(items) => {
            let mut out = String::from("[");
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format_value(item)?);
            }
            out.push(']');
            out
        }
        Value::Null => bail!("cannot write NoneType as TOML"),
        Value::Object(_) => bail!("cannot write dict as TOML"),
    })
}

/// One `[header]` (or `[[header]]`) block with scalar/list values; a null value is left out.
///
/// `header` is a dotted path of plain keys (`"dod.item"`), used as written; [`format_table_parts`]
/// takes the parts separately when a part may itself hold a dot or a space
/// (`["tools", "db.migrate"]`).
pub fn format_table(header: &str, values: &Map<String, Value>, array: bool) -> Result<String> {
    let opening = if array {
        format!("[[{}]]", header)
    } else {
        format!("[{}]", header)
    };
    render_table_block(&opening, values)
}

pub fn format_table_parts(
    parts: &[&str],
    values: &Map<String, Value>,
    array: bool,
) -> Result<String> {
    let header = parts
        .iter()
        .map(|part| format_key(part))
        .collect::<Vec<_>>()
        .join(".");
    format_table(&header, values, array)
}

fn render_table_block(opening: &str, values: &Map<String, Value>) -> Result<String> {
    let mut lines = vec![opening.to_string()];
    for (key, value) in values {
        if value.is_null() {
            continue;
        }
        lines.push(format!("{} = {}", format_key(key), format_value(value)?));
    }
    Ok(lines.join("\n") + "\n")
}

// --- the editor -----------------------------------------------------------------------------------------

/// Why [`rewrite`] changed nothing.
enum Stopped {
    /// The file is not TOML to begin with; the `toml` crate says where, in its own words.
    Broken(String),
    /// The path names something a key cannot join: an array of tables, or a value that is not an
    /// inline table.
    NotATable,
}

/// What the path's last part holds.
#[derive(PartialEq)]
enum Found {
    Missing,
    Table,
    Value,
    Other,
}

fn toml_error(text: &str) -> String {
    toml::from_str::<toml::Value>(text)
        .err()
        .map(|error| error.to_string())
        .unwrap_or_else(|| "not TOML".to_string())
}

/// The table at `parents` (each one there), or nothing: something on the way is not a table.
fn table_at<'a>(root: &'a Table, parents: &[&str]) -> Option<&'a Table> {
    let mut at = root;
    for part in parents {
        at = at.get(*part)?.as_table()?;
    }
    Some(at)
}

fn table_at_mut<'a>(root: &'a mut Table, parents: &[&str]) -> Option<&'a mut Table> {
    let mut at = root;
    for part in parents {
        at = at.get_mut(*part)?.as_table_mut()?;
    }
    Some(at)
}

fn found_at(root: &Table, parents: &[&str], last: &str) -> Found {
    match table_at(root, parents).and_then(|at| at.get(last)) {
        None => Found::Missing,
        Some(Item::Table(_)) => Found::Table,
        Some(Item::Value(_)) => Found::Value,
        Some(_) => Found::Other,
    }
}

/// Whether `name` is the last table of the file and holds only keys and values: what follows its
/// last line is the end of the document.
fn is_last_in_document(doc: &DocumentMut, name: &str) -> bool {
    doc.as_table().iter().last().is_some_and(|(found, item)| {
        found == name
            && !item.as_table().is_some_and(|table| {
                table
                    .iter()
                    .any(|(_, item)| item.is_table() || item.is_array_of_tables())
            })
    })
}

/// The comments at the end of the file, which a line joining the last table goes below: what comes
/// before that line, and what the file ends with after it. `None` when the file ends without a
/// comment.
fn comments_at_the_end(doc: &DocumentMut) -> Option<(String, String)> {
    let trailing = doc.trailing().as_str().unwrap_or("");
    let mut end_of_comments = 0usize;
    let mut at = 0usize;
    for line in trailing.split_inclusive('\n') {
        if line.trim_start().starts_with('#') {
            end_of_comments = at + line.len();
        }
        at += line.len();
    }
    if end_of_comments == 0 {
        return None;
    }
    let mut before = trailing[..end_of_comments].to_string();
    if !before.ends_with('\n') {
        before.push('\n');
    }
    Some((before, trailing[end_of_comments..].to_string()))
}

/// What goes before a table appended to the end of `doc`: the comment lines at the very end of
/// the file, each on its own line, and a blank line — or nothing at all when the file holds
/// nothing yet.
fn what_ends_the_document(doc: &DocumentMut) -> String {
    let mut prefix = comments_at_the_end(doc)
        .map(|(comments, _)| comments)
        .unwrap_or_default();
    if !doc.as_table().is_empty() || !prefix.is_empty() {
        prefix.push('\n');
    }
    prefix
}

/// The text of the file with `key` of `[table]` set to `value`, or why nothing was changed.
///
/// `toml_edit` reads and keeps: every key, value and comment it did not touch prints as it was
/// read. Three things are decided here, because this is how a person writes them: a new key joins
/// the end of its table, below the comments at the end of the file; a missing table comes after
/// them, with one blank line before it; and the file does not keep the blank lines it happened to
/// end with before a new table.
fn rewrite(
    text: &str,
    table: &str,
    key: &str,
    value: &str,
) -> std::result::Result<String, Stopped> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|_| Stopped::Broken(toml_error(text)))?;
    let new: TomlValue = value.parse().expect("format_value writes a TOML value");
    let parts: Vec<&str> = table.split('.').filter(|part| !part.is_empty()).collect();
    let Some((last, parents)) = parts.split_last() else {
        return Err(Stopped::NotATable);
    };
    // A parent that is not there yet is written without a header of its own.
    {
        let mut at = doc.as_table_mut();
        for part in parents {
            match at.get(*part) {
                Some(Item::Table(_)) => {}
                None => {
                    let mut parent = Table::new();
                    parent.set_implicit(true);
                    at.insert(part, Item::Table(parent));
                }
                Some(_) => return Err(Stopped::NotATable),
            }
            at = at
                .get_mut(*part)
                .and_then(Item::as_table_mut)
                .ok_or(Stopped::NotATable)?;
        }
    }
    let found = found_at(doc.as_table(), parents, last);
    match found {
        Found::Missing => {
            // Only a table at the top level is the last thing in the file.
            let prefix = if parents.is_empty() {
                let prefix = what_ends_the_document(&doc);
                doc.set_trailing("");
                prefix
            } else {
                "\n".to_string()
            };
            let mut made = Table::new();
            *made.decor_mut() = Decor::new(prefix, "");
            table_at_mut(doc.as_table_mut(), parents)
                .ok_or(Stopped::NotATable)?
                .insert(last, Item::Table(made));
        }
        // An inline table is a value: the key is set inside it and it stays on its line.
        Found::Value => {
            let inline = table_at_mut(doc.as_table_mut(), parents)
                .and_then(|at| at.get_mut(*last))
                .and_then(Item::as_value_mut)
                .and_then(TomlValue::as_inline_table_mut)
                .ok_or(Stopped::NotATable)?;
            inline.insert(key, new);
            return Ok(doc.to_string());
        }
        Found::Table => {}
        Found::Other => return Err(Stopped::NotATable),
    }
    // Decided from the document before anything under the header changes.
    let comments_above =
        (parents.is_empty() && found == Found::Table && is_last_in_document(&doc, last))
            .then(|| comments_at_the_end(&doc))
            .flatten();
    let target = table_at_mut(doc.as_table_mut(), parents)
        .and_then(|at| at.get_mut(*last))
        .and_then(Item::as_table_mut)
        .ok_or(Stopped::NotATable)?;
    let mut new = new;
    match target.get_mut(key) {
        Some(Item::Value(old)) => {
            *new.decor_mut() = old.decor().clone();
            *old = new;
        }
        _ => {
            target.insert(key, Item::Value(new));
            if let Some((before, _)) = &comments_above {
                // The comments go in the key's own margin, each on the line it had; the crate
                // ends the line before it and the file after it by itself.
                *target
                    .key_mut(key)
                    .expect("the key was just inserted")
                    .leaf_decor_mut() = Decor::new(before.clone(), " ");
            }
        }
    }
    if let Some((_, after)) = comments_above {
        doc.set_trailing(after);
    }
    Ok(doc.to_string())
}

/// The value at `[table] key` after the edit, `Null` when the path leads nowhere.
fn read_at<'a>(parsed: &'a Value, table: &str, key: &str) -> &'a Value {
    let mut at = parsed;
    for part in table.split('.').chain(std::iter::once(key)) {
        at = at.get(part).unwrap_or(&Value::Null);
    }
    at
}

fn toml_to_json(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(text) => Value::String(text.clone()),
        toml::Value::Integer(number) => Value::from(*number),
        toml::Value::Float(number) => Value::from(*number),
        toml::Value::Boolean(flag) => Value::Bool(*flag),
        toml::Value::Datetime(when) => Value::String(when.to_string()),
        toml::Value::Array(items) => Value::Array(items.iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, item)| (key.to_string(), toml_to_json(item)))
                .collect(),
        ),
    }
}

/// Set `key` in `[table]` of a TOML file, keeping every other line as the human wrote it.
///
/// The result is parsed before it is written: a file harness cannot edit safely is left exactly as
/// it was, and the human is told what to add by hand.
pub fn set_value(path: &Path, table: &str, key: &str, value: &Value) -> Result<()> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let written = format_value(value)?;
    let line = format!("{} = {}", format_key(key), written);
    let by_hand = format!("add `{}` under `[{}]` by hand", line, table);
    let updated = match rewrite(&text, table, key, &written) {
        Ok(updated) => updated,
        Err(Stopped::Broken(error)) => bail!(
            "{}: could not set [{}] {} without breaking the file ({}); it is unchanged — {}",
            path.display(),
            table,
            key,
            error,
            by_hand
        ),
        Err(Stopped::NotATable) => bail!(
            "{}: could not set [{}] {}; the file is unchanged — {}",
            path.display(),
            table,
            key,
            by_hand
        ),
    };

    let parsed: toml::Value = match toml::from_str(&updated) {
        Ok(parsed) => parsed,
        Err(error) => bail!(
            "{}: could not set [{}] {} without breaking the file ({}); it is unchanged — {}",
            path.display(),
            table,
            key,
            error,
            by_hand
        ),
    };
    let parsed_json = toml_to_json(&parsed);
    let found = read_at(&parsed_json, table, key);
    if found != value || found.is_boolean() != value.is_boolean() {
        bail!(
            "{}: could not set [{}] {}; the file is unchanged — {}",
            path.display(),
            table,
            key,
            by_hand
        );
    }
    util::atomic_write(path, &updated, util::PRIVATE_MODE)?;
    config::forget();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(original: &str, table: &str, key: &str, value: &Value) -> String {
        let scratch = util::TempDir::new("tomledit-").unwrap();
        let path = scratch.path().join("edited.toml");
        fs::write(&path, original).unwrap();
        set_value(&path, table, key, value).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        toml::from_str::<toml::Value>(&text).expect("the edited file is valid TOML");
        text
    }

    fn edit_err(original: &str, table: &str, key: &str, value: &Value) -> String {
        let scratch = util::TempDir::new("tomledit-").unwrap();
        let path = scratch.path().join("edited.toml");
        fs::write(&path, original).unwrap();
        let error = set_value(&path, table, key, value).unwrap_err();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            original,
            "left as it was"
        );
        error.message
    }

    const ORIGINAL: &str = "# Who this engineer is.\n\n[engineer]\nid = \"ada\"   # keep this comment\nname = \"Ada\"\n\n[retention]\n# raise it if you need more\nevidence_days = 90\n\n[memory]\nbackend = \"auto\"\n";

    #[test]
    fn an_existing_key_is_replaced_in_place_and_the_rest_is_byte_for_byte() {
        let scratch = util::TempDir::new("tomledit-").unwrap();
        let path = scratch.path().join("engineer.toml");
        fs::write(&path, ORIGINAL).unwrap();
        set_value(&path, "retention", "evidence_days", &Value::from(120)).unwrap();
        let mut expected = ORIGINAL.split('\n').map(String::from).collect::<Vec<_>>();
        let index = expected
            .iter()
            .position(|row| row == "evidence_days = 90")
            .unwrap();
        expected[index] = "evidence_days = 120".to_string();
        assert_eq!(fs::read_to_string(&path).unwrap(), expected.join("\n"));
    }

    #[test]
    fn a_new_key_joins_the_end_of_its_table() {
        let text = edit(ORIGINAL, "engineer", "role", &Value::from("backend"));
        let mut expected = ORIGINAL.split('\n').map(String::from).collect::<Vec<_>>();
        let after = expected
            .iter()
            .position(|row| row == "name = \"Ada\"")
            .unwrap();
        expected.insert(after + 1, "role = \"backend\"".to_string());
        assert_eq!(text, expected.join("\n"));
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        assert_eq!(parsed["engineer"]["role"].as_str(), Some("backend"));
        assert_eq!(parsed["engineer"]["id"].as_str(), Some("ada"));
    }

    #[test]
    fn a_new_table_is_appended_at_the_end() {
        let text = edit(ORIGINAL, "report", "max_highlights", &Value::from(5));
        assert_eq!(
            text,
            ORIGINAL.to_string() + "\n[report]\nmax_highlights = 5\n"
        );
    }

    #[test]
    fn values_are_written_as_toml() {
        let scratch = util::TempDir::new("tomledit-").unwrap();
        let path = scratch.path().join("engineer.toml");
        fs::write(&path, ORIGINAL).unwrap();
        set_value(
            &path,
            "engineer",
            "focus",
            &Value::Array(vec![
                Value::from("api"),
                Value::from("中文"),
                Value::from("C:\\tmp"),
            ]),
        )
        .unwrap();
        set_value(
            &path,
            "engineer",
            "bio",
            &Value::from("Says \"hi\"\nand leaves"),
        )
        .unwrap();
        set_value(&path, "memory", "recall_in_brief", &Value::Bool(false)).unwrap();
        set_value(&path, "report", "lint_over_chars", &Value::from(1.5)).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        let focus: Vec<&str> = parsed["engineer"]["focus"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_str().unwrap())
            .collect();
        assert_eq!(focus, vec!["api", "中文", "C:\\tmp"]);
        assert_eq!(
            parsed["engineer"]["bio"].as_str(),
            Some("Says \"hi\"\nand leaves")
        );
        assert_eq!(
            parsed["memory"]["recall_in_brief"],
            toml::Value::Boolean(false)
        );
        assert_eq!(parsed["report"]["lint_over_chars"].as_float(), Some(1.5));
        // The literal form keeps a regex readable, as the Python writer does.
        assert!(
            text.contains("focus = [\"api\", \"中文\", 'C:\\tmp']"),
            "{}",
            text
        );
    }

    #[test]
    fn a_key_that_only_shares_a_prefix_is_not_touched() {
        let text = edit(
            "[report]\nmax_chars_extra = 1\nmax_chars = 2\n",
            "report",
            "max_chars",
            &Value::from(9),
        );
        assert_eq!(text, "[report]\nmax_chars_extra = 1\nmax_chars = 9\n");
    }

    #[test]
    fn a_commented_out_key_is_left_as_a_comment() {
        let text = edit(
            "[notify]\n# command = \"say done\"\n",
            "notify",
            "command",
            &Value::from("notify-send"),
        );
        assert_eq!(
            text,
            "[notify]\n# command = \"say done\"\ncommand = \"notify-send\"\n"
        );
    }

    #[test]
    fn a_table_header_with_a_comment_is_still_that_table() {
        let text = edit(
            "[retention]  # kept for audits\nevidence_days = 90\n",
            "retention",
            "evidence_days",
            &Value::from(180),
        );
        assert_eq!(
            text,
            "[retention]  # kept for audits\nevidence_days = 180\n"
        );
    }

    #[test]
    fn a_missing_file_is_created() {
        let scratch = util::TempDir::new("tomledit-").unwrap();
        let fresh = scratch.path().join("new.toml");
        set_value(&fresh, "retention", "evidence_days", &Value::from(120)).unwrap();
        assert_eq!(
            fs::read_to_string(&fresh).unwrap(),
            "[retention]\nevidence_days = 120\n"
        );
    }

    #[test]
    #[cfg(unix)]
    fn the_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = util::TempDir::new("tomledit-").unwrap();
        let path = scratch.path().join("engineer.toml");
        fs::write(&path, ORIGINAL).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        set_value(&path, "retention", "evidence_days", &Value::from(120)).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn the_next_load_sees_the_new_value() {
        // Holds the environment lock and the scratch machine home for the whole test.
        let _home = crate::testutil::Home::new("tomledit-");
        let engineer = crate::paths::engineer_config();
        fs::create_dir_all(engineer.parent().unwrap()).unwrap();
        fs::write(&engineer, "[report]\nlead_max_chars = 100\n").unwrap();
        assert_eq!(config::load_engineer().unwrap().report.lead_max_chars, 100);
        set_value(&engineer, "report", "lead_max_chars", &Value::from(50)).unwrap();
        assert_eq!(config::load_engineer().unwrap().report.lead_max_chars, 50);
    }

    // --- shapes a person may have used ------------------------------------------------------

    #[test]
    fn a_value_written_over_several_lines_is_replaced_whole() {
        let text = edit(
            "[notify]\ncommand = [\n  \"notify-send\",\n  [\"nested\"],\n]\nquiet = true\n",
            "notify",
            "command",
            &Value::from("say hello"),
        );
        assert_eq!(text, "[notify]\ncommand = \"say hello\"\nquiet = true\n");
    }

    #[test]
    fn an_array_line_that_looks_like_a_header_does_not_end_the_table() {
        let original =
            "[tiers]\norder = [\n  [\"flagship\"],\n  [\"flash\"]\n]\n\n[notify]\ncommand = \"\"\n";
        let text = edit(original, "tiers", "default", &Value::from("flash"));
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        assert_eq!(parsed["tiers"]["default"].as_str(), Some("flash"));
        assert_eq!(parsed["tiers"]["order"][0][0].as_str(), Some("flagship"));
        assert!(text.find("default = \"flash\"").unwrap() < text.find("[notify]").unwrap());
    }

    #[test]
    fn a_bracket_inside_a_string_or_a_comment_is_only_text() {
        let original = "[notify]\nnote = \"use [brackets] and # freely\"  # [not a table]\ncommand = \"\"\n\n[memory]\nbackend = \"auto\"\n";
        let text = edit(original, "notify", "command", &Value::from("bell"));
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        assert_eq!(
            parsed["notify"]["note"].as_str(),
            Some("use [brackets] and # freely")
        );
        assert_eq!(parsed["notify"]["command"].as_str(), Some("bell"));
        assert_eq!(parsed["memory"]["backend"].as_str(), Some("auto"));
    }

    #[test]
    fn a_header_written_with_spaces_or_a_dotted_name_is_found() {
        let text = edit(
            "[ notify ]\ncommand = \"\"\n",
            "notify",
            "command",
            &Value::from("bell"),
        );
        assert_eq!(text.matches("notify").count(), 1);
        let text = edit(
            "[tiers . flash]  # the cheap one\nmodel = \"old\"\n",
            "tiers.flash",
            "model",
            &Value::from("new"),
        );
        assert_eq!(text, "[tiers . flash]  # the cheap one\nmodel = \"new\"\n");
    }

    #[test]
    fn a_file_it_cannot_edit_safely_is_left_exactly_as_it_was() {
        for (original, table, key) in [
            ("[notify\ncommand = \"old\"\n", "notify", "command"), // already broken
            ("[[dod.item]]\nid = 1\n", "dod.item", "text"), // an array of tables is not a table
            ("[notify]\ncommand = \"old\"\n", "notify.command", "x"), // a key is not a table
        ] {
            let message = edit_err(original, table, key, &Value::from("new"));
            assert!(message.contains("by hand"), "{}", message);
        }
        // A broken file is reported where the parser stopped, in the parser's own words.
        let message = edit_err(
            "[notify\ncommand = \"old\"\n",
            "notify",
            "command",
            &Value::from("new"),
        );
        assert!(
            message.contains("without breaking the file (TOML parse error"),
            "{}",
            message
        );
    }

    #[test]
    fn a_table_written_with_dotted_keys_a_quoted_header_or_an_inline_table_is_edited_in_place() {
        // The line editor the Python had refused these shapes; a TOML parser does not need to.
        assert_eq!(
            edit(
                "notify.command = \"old\"\n",
                "notify",
                "command",
                &Value::from("new")
            ),
            "notify.command = \"new\"\n"
        );
        assert_eq!(
            edit(
                "[\"notify\"]\ncommand = \"old\"\n",
                "notify",
                "command",
                &Value::from("new")
            ),
            "[\"notify\"]\ncommand = \"new\"\n"
        );
        assert_eq!(
            edit(
                "notify = { command = \"old\" }\n",
                "notify",
                "command",
                &Value::from("new")
            ),
            "notify = { command = \"new\" }\n"
        );
    }

    #[test]
    fn a_missing_table_comes_after_the_comment_at_the_end_of_the_file() {
        let five = Value::from(5);
        assert_eq!(
            edit(
                "[a]\nb = 1\n# trailing comment\n",
                "report",
                "max_highlights",
                &five
            ),
            "[a]\nb = 1\n# trailing comment\n\n[report]\nmax_highlights = 5\n"
        );
        assert_eq!(
            edit("[a]\nb = 1\n\n\n\n", "report", "max_highlights", &five),
            "[a]\nb = 1\n\n[report]\nmax_highlights = 5\n"
        );
        assert_eq!(
            edit(
                "[a]\nb = 1\n\n# trailing comment\n",
                "report",
                "max_highlights",
                &five
            ),
            "[a]\nb = 1\n\n# trailing comment\n\n[report]\nmax_highlights = 5\n"
        );
        assert_eq!(
            edit("# only a comment\n", "report", "max_highlights", &five),
            "# only a comment\n\n[report]\nmax_highlights = 5\n"
        );
    }

    #[test]
    fn a_new_key_goes_below_the_comment_at_the_end_of_its_table() {
        let on = Value::Bool(true);
        assert_eq!(
            edit(
                "[notify]\ncommand = \"x\"\n# trailing\n",
                "notify",
                "quiet",
                &on
            ),
            "[notify]\ncommand = \"x\"\n# trailing\nquiet = true\n"
        );
        assert_eq!(
            edit(
                "[notify]\ncommand = \"x\"\n\n# trailing\n",
                "notify",
                "quiet",
                &on
            ),
            "[notify]\ncommand = \"x\"\n\n# trailing\nquiet = true\n"
        );
        assert_eq!(
            edit(
                "[notify]\ncommand = \"x\"\n# trailing\n\n\n",
                "notify",
                "quiet",
                &on
            ),
            "[notify]\ncommand = \"x\"\n# trailing\nquiet = true\n\n\n"
        );
        // A comment that belongs to the next table stays above that table.
        assert_eq!(
            edit(
                "[notify]\n# for later\n\n[memory]\nbackend = \"auto\"\n",
                "notify",
                "quiet",
                &on
            ),
            "[notify]\nquiet = true\n# for later\n\n[memory]\nbackend = \"auto\"\n"
        );
    }

    #[test]
    fn a_missing_sub_table_is_written_under_its_parent() {
        let text = edit(
            "[tiers]\norder = 1\n\n[notify]\ncommand = \"\"\n",
            "tiers.flash",
            "model",
            &Value::from("new"),
        );
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        assert_eq!(parsed["tiers"]["flash"]["model"].as_str(), Some("new"));
        assert_eq!(parsed["notify"]["command"].as_str(), Some(""));
        assert!(
            text.find("[tiers.flash]").unwrap() < text.find("[notify]").unwrap(),
            "{text}"
        );
    }

    #[test]
    fn true_is_not_confused_with_one() {
        let text = edit(
            "[inbox]\nenabled = 1\n",
            "inbox",
            "enabled",
            &Value::Bool(true),
        );
        assert_eq!(text, "[inbox]\nenabled = true\n");
    }

    #[test]
    fn format_table_renders_one_block_for_a_human_to_paste() {
        let mut values = Map::new();
        values.insert("id".to_string(), Value::from("api-tests"));
        values.insert("text".to_string(), Value::from("Backend API tests pass"));
        values.insert("run".to_string(), Value::from("make test-api"));
        values.insert("gone".to_string(), Value::Null);
        assert_eq!(
            format_table("dod.item", &values, true).unwrap(),
            "[[dod.item]]\nid = \"api-tests\"\ntext = \"Backend API tests pass\"\nrun = \"make test-api\"\n"
        );
        let mut nested = Map::new();
        nested.insert("db.migrate".to_string(), Value::from("make migrate"));
        assert_eq!(
            // Only the header parts are taken apart; a key that holds a dot is quoted, as the
            // Python writer quotes it.
            format_table_parts(&["tools", "db.migrate"], &nested, false).unwrap(),
            "[tools.\"db.migrate\"]\n\"db.migrate\" = \"make migrate\"\n"
        );
        assert!(format_value(&Value::Object(Map::new())).is_err());
    }
}
