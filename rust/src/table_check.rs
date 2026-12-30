//! A single pipe table. Compare trimmed source text, without rendering Markdown.
//! Require outer pipes and reject escaped delimiters instead of guessing cell boundaries.
use serde::Deserialize;
use std::collections::BTreeSet;

const MAX_BYTES: usize = 1 << 20;
const MAX_ROWS: usize = 4096;
const MAX_COLUMNS: usize = 64;
const MAX_CELL: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rules {
    rows: usize,
    columns: Vec<Column>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Column {
    name: String,
    #[serde(default)]
    sequence: bool,
    // Missing means unrestricted. An explicit null must not silently remove the constraint.
    #[serde(default, deserialize_with = "allowed_values")]
    allowed: Option<Vec<String>>,
    #[serde(default)]
    unique: bool,
    #[serde(default)]
    min_chars: usize,
    #[serde(default)]
    distinct_text: bool,
}

impl Rules {
    pub(crate) fn closed(&self) -> bool {
        self.columns
            .iter()
            .all(|column| column.sequence || column.allowed.is_some())
    }
}

fn allowed_values<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    Vec::<String>::deserialize(d).map(Some)
}

fn valid_cell(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_CELL
        && !text.contains('|')
        && !text.chars().any(char::is_control)
}

fn cells(line: &str, number: usize, width: usize) -> Result<Vec<&str>, String> {
    let body = line
        .trim()
        .strip_prefix('|')
        .and_then(|s| s.strip_suffix('|'))
        .ok_or_else(|| format!("line {number}: missing outer pipes"))?;
    if line.contains("\\|") {
        return Err(format!("line {number}: escaped pipes are unsupported"));
    }
    let fields: Vec<_> = body.split('|').take(width + 1).map(str::trim).collect();
    if fields.len() != width {
        return Err(format!("line {number}: expected {width} cells"));
    }
    for (i, field) in fields.iter().enumerate() {
        if !valid_cell(field) {
            return Err(format!(
                "line {number}, column {}: empty, oversized or invalid cell",
                i + 1
            ));
        }
    }
    Ok(fields)
}

fn separator(field: &str) -> bool {
    let field = field.strip_prefix(':').unwrap_or(field);
    let dashes = field.strip_suffix(':').unwrap_or(field);
    dashes.len() >= 3 && dashes.bytes().all(|b| b == b'-')
}

pub(crate) fn check(rules: &Rules, input: &str) -> Result<(), String> {
    let width = rules.columns.len();
    if !(1..=MAX_ROWS).contains(&rules.rows) || !(1..=MAX_COLUMNS).contains(&width) {
        return Err(format!(
            "expected 1..={MAX_ROWS} rows and 1..={MAX_COLUMNS} columns"
        ));
    }
    if input.len() > MAX_BYTES {
        return Err("table exceeds 1 MiB".into());
    }
    let mut lines = input.lines();
    let header = cells(lines.next().unwrap_or_default(), 1, width)?;
    let alignment = cells(lines.next().unwrap_or_default(), 2, width)?;
    let mut names = BTreeSet::new();
    let mut allowed = Vec::with_capacity(width);
    for (i, col) in rules.columns.iter().enumerate() {
        let n = i + 1;
        if !names.insert(&col.name) || col.min_chars > MAX_CELL {
            return Err(format!(
                "column {n}: duplicate name or excessive minimum length"
            ));
        }
        if header[i] != col.name {
            return Err(format!("column {n}: header mismatch"));
        }
        if !separator(alignment[i]) {
            return Err(format!("column {n}: malformed separator"));
        }
        let mut values = BTreeSet::new();
        if let Some(entries) = &col.allowed {
            if !(1..=MAX_ROWS).contains(&entries.len()) {
                return Err(format!(
                    "column {n}: expected 1..={MAX_ROWS} allowed values"
                ));
            }
            for value in entries {
                if !valid_cell(value) || value.trim() != value || !values.insert(value.as_str()) {
                    return Err(format!("column {n}: invalid or duplicate allowed value"));
                }
            }
        }
        allowed.push(values);
    }
    let mut seen = vec![BTreeSet::new(); width];
    let mut writing = vec![std::collections::BTreeMap::new(); width];
    for row in 1..=rules.rows {
        let line = lines
            .next()
            .ok_or_else(|| format!("missing data row {row}"))?;
        let fields = cells(line, row + 2, width)?;
        if fields.iter().all(|s| separator(s)) {
            return Err(format!("row {row}: unexpected second separator"));
        }
        for (i, col) in rules.columns.iter().enumerate() {
            let value = fields[i];
            let error = |why: &str| format!("row {row}, column {}: {why}", i + 1);
            if col.sequence && value != row.to_string() {
                return Err(error("out of sequence"));
            }
            if col.allowed.is_some() && !allowed[i].contains(value) {
                return Err(error("value outside allowed set"));
            }
            if col.unique && !seen[i].insert(value) {
                return Err(error("duplicate value"));
            }
            if col.distinct_text {
                let words: String = value
                    .chars()
                    .filter(|c| c.is_alphabetic())
                    .flat_map(char::to_lowercase)
                    .collect();
                if words.is_empty() {
                    return Err(error("no letters in text"));
                }
                if let Some(first) = writing[i].insert(words, row) {
                    return Err(error(&format!("same letters as row {first} ignoring case, numbers, punctuation and spacing")));
                }
            }
            if value.chars().count() < col.min_chars {
                return Err(error("below minimum character count"));
            }
        }
    }
    if lines.next().is_some() {
        return Err(format!("unexpected content after {} rows", rules.rows));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_text_compares_letters_without_a_dictionary() {
        let rules =
            serde_json::from_str(r#"{"rows":2,"columns":[{"name":"D","distinct_text":true}]}"#)
                .unwrap();
        for pair in ["|A b 1|\n|AB-2|", "|样稿①|\n|样 稿 02|"] {
            assert!(check(&rules, &format!("|D|\n|---|\n{pair}"))
                .unwrap_err()
                .contains("same letters"));
        }
        assert!(check(&rules, "|D|\n|---|\n|One|\n|Two|").is_ok());
    }

    const TABLE: &str = "| N | A | B |\n|---:|:---|:---:|\n| 1 | x | 你好 |\n| 2 | y | text |\n";

    fn rules() -> Rules {
        serde_json::from_str(
            r#"{"rows":2,"columns":[{"name":"N","sequence":true},
            {"name":"A","allowed":["x","y"]},{"name":"B","unique":true,"min_chars":2}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn validates_the_complete_table_and_each_constraint() {
        let rules = rules();
        assert_eq!(check(&rules, TABLE), Ok(()));
        assert_eq!(check(&rules, &TABLE.replace('\n', "\r\n")), Ok(()));
        for (from, to, expected) in [
            ("N", "a", "header"),
            ("---:", "--:", "separator"),
            ("2 |", "02 |", "sequence"),
            ("| y |", "| sensitive |", "allowed"),
            ("text", " 你好 ", "duplicate"),
            ("text", "你", "minimum"),
            ("text", " ", "empty"),
            ("text", "a|b", "expected"),
            ("text", "a\\|b", "escaped"),
            ("text |", "text", "outer pipes"),
        ] {
            let error = check(&rules, &TABLE.replace(from, to)).unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("sensitive"));
        }
    }

    #[test]
    fn rejects_missing_extra_and_oversized_content() {
        for input in [
            TABLE.lines().take(3).collect::<Vec<_>>().join("\n"),
            format!("intro\n{TABLE}"),
            format!("{TABLE}outro"),
            format!("{TABLE}|3|x|more|"),
            format!("{TABLE}{TABLE}"),
            TABLE.replace("text", &"x".repeat(MAX_CELL + 1)),
            "x".repeat(MAX_BYTES + 1),
        ] {
            assert!(check(&rules(), &input).is_err());
        }
    }

    #[test]
    fn rejects_bad_rules_instead_of_silently_losing_constraints() {
        for json in [
            r#"{"rows":1,"columns":[{"name":"N"}],"extra":true}"#,
            r#"{"rows":1,"columns":[{"name":"N","uniq":true}]}"#,
            r#"{"rows":1,"columns":[{"name":"N","allowed":null}]}"#,
        ] {
            assert!(serde_json::from_str::<Rules>(json).is_err());
        }
        let mut bad = rules();
        bad.columns[1].allowed = Some(vec![]);
        assert!(check(&bad, TABLE).is_err());
        bad = rules();
        bad.columns[1].name = "N".into();
        assert!(check(&bad, &TABLE.replace(" A ", " N ")).is_err());
        bad = rules();
        bad.rows = usize::MAX;
        assert!(check(&bad, TABLE).is_err());
    }
}
