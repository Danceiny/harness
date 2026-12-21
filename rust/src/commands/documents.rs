//! The documents harness ships inside the binary: the engineering playbooks and the templates.
//! Read, never edited — `harness playbook <name>` prints one page of method, `harness template
//! <name>` one shape of document. Ported from `commands.py`'s `cmd_playbook` and `cmd_template`;
//! the Python read them from its package, the binary carries them ([`crate::data`]).
use std::collections::BTreeMap;

use crate::bail;
use crate::cli::Args;
use crate::commands::{say, EXIT_OK};
use crate::data;
use crate::util::{self, Result};

/// The way Python's `%r` shows a string: single quotes, unless it holds one and no double quote.
fn repr(text: &str) -> String {
    if text.contains('\'') && !text.contains('"') {
        format!("\"{}\"", text)
    } else {
        format!("'{}'", text)
    }
}

/// The documents of one table, by name without the extension, in file-name order as the Python
/// listed the directory.
fn documents(table: &[(&'static str, &'static str)]) -> Vec<(String, &'static str)> {
    let mut found: Vec<(String, &'static str)> = table
        .iter()
        .map(|(file, text)| (file.trim_end_matches(".md").to_string(), *text))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// What stands between `---` lines at the top of a page, and the page without it.
fn front_matter(text: &str) -> (BTreeMap<String, String>, String) {
    let mut meta = BTreeMap::new();
    if let Some(rest) = text.strip_prefix("---\n") {
        if let Some((head, tail)) = rest.split_once("\n---") {
            for line in head.lines() {
                if let Some((key, value)) = line.split_once(':') {
                    meta.insert(
                        key.trim().to_string(),
                        value
                            .trim()
                            .trim_matches(|c| c == '"' || c == '\'')
                            .to_string(),
                    );
                }
            }
            return (meta, tail.trim_start_matches('\n').to_string());
        }
    }
    (meta, text.to_string())
}

pub fn cmd_playbook(args: &Args) -> Result<i32> {
    let found = documents(data::PLAYBOOKS);
    let wanted = args.first("");
    if wanted.is_empty() {
        say("Engineering playbooks — load the one that fits before you start (`harness playbook <name>`):");
        for (name, text) in &found {
            let (meta, _body) = front_matter(text);
            say(&format!(
                "  {:<24} {}",
                name,
                meta.get("title").map(String::as_str).unwrap_or("")
            ));
            if let Some(when) = meta.get("load_when").filter(|when| !when.is_empty()) {
                say(&format!("  {:<24} when: {}", "", util::truncate(when, 110)));
            }
        }
        return Ok(EXIT_OK);
    }
    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    let exact: Vec<&str> = names.iter().copied().filter(|name| *name == wanted).collect();
    let matches: Vec<&str> = if exact.is_empty() {
        names
            .iter()
            .copied()
            .filter(|name| name.contains(wanted.as_str()))
            .collect()
    } else {
        exact
    };
    if matches.len() != 1 {
        bail!(
            "no playbook {} (have: {})",
            repr(&wanted),
            names.join(", ")
        );
    }
    let (_meta, body) = front_matter(
        found
            .iter()
            .find(|(name, _)| name == matches[0])
            .map(|(_, text)| *text)
            .unwrap_or_default(),
    );
    say(body.trim_end_matches('\n'));
    Ok(EXIT_OK)
}

pub fn cmd_template(args: &Args) -> Result<i32> {
    let found = documents(data::TEMPLATES);
    let wanted = args.first("");
    if wanted.is_empty() {
        say("Templates (`harness template <name>`):");
        for (name, text) in &found {
            // A template may open with front matter for tools to read; the list shows its heading.
            let (_meta, body) = front_matter(text);
            let first = body
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("")
                .trim_start_matches(['#', ' '])
                .trim();
            say(&format!("  {:<14} {}", name, first));
        }
        return Ok(EXIT_OK);
    }
    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    let Some((_, text)) = found.iter().find(|(name, _)| name.as_str() == wanted) else {
        bail!("no template {} (have: {})", repr(&wanted), names.join(", "));
    };
    say(text.trim_end_matches('\n'));
    Ok(EXIT_OK)
}

/// The commands of this file, by the path typed on the command line; `None` when it is another
/// file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "playbook" => cmd_playbook,
        "template" => cmd_template,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{capture, Capture};

    fn out_of(cell: &Capture) -> String {
        cell.borrow().lines().join("\n")
    }

    // tests/test_docs.py::PlaybooksAndTemplatesTest

    #[test]
    fn test_every_playbook_is_listed_and_prints() {
        let (cell, held) = capture();
        let result = cmd_playbook(&Args::new("playbook"));
        drop(held);
        result.unwrap();
        let listing = out_of(&cell);
        for (name, text) in documents(data::PLAYBOOKS) {
            assert!(
                listing.contains(&format!("\n  {name:<24} ")) || listing.starts_with(&format!("  {name:<24} ")),
                "{name} is listed: {listing}"
            );
            let (result, cell) = {
                let (cell, held) = capture();
                let result = cmd_playbook(&Args {
                    positionals: vec![name.clone()],
                    ..Args::new("playbook")
                });
                drop(held);
                (result, cell)
            };
            result.unwrap();
            let (_meta, body) = front_matter(text);
            assert_eq!(out_of(&cell), body.trim_end_matches('\n'), "{name}");
        }
    }

    #[test]
    fn test_a_playbook_can_be_found_by_a_word_from_its_title() {
        let (cell, held) = capture();
        let result = cmd_playbook(&Args {
            positionals: vec!["rca".to_string()],
            ..Args::new("playbook")
        });
        drop(held);
        result.unwrap();
        assert!(out_of(&cell).to_lowercase().contains("root cause"));
    }

    #[test]
    fn test_an_unknown_playbook_lists_the_ones_that_exist() {
        let (cell, held) = capture();
        let result = cmd_playbook(&Args {
            positionals: vec!["astrology".to_string()],
            ..Args::new("playbook")
        });
        drop(held);
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(out_of(&cell).is_empty());
        let names: Vec<String> = documents(data::PLAYBOOKS)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            error.message,
            format!("no playbook 'astrology' (have: {})", names.join(", "))
        );
    }

    #[test]
    fn test_every_template_is_listed_and_prints() {
        let (cell, held) = capture();
        let result = cmd_template(&Args::new("template"));
        drop(held);
        result.unwrap();
        let listing = out_of(&cell);
        for (name, text) in documents(data::TEMPLATES) {
            assert!(listing.contains(&format!("  {name:<14} ")), "{name}: {listing}");
            let (cell, held) = capture();
            let result = cmd_template(&Args {
                positionals: vec![name.clone()],
                ..Args::new("template")
            });
            drop(held);
            result.unwrap();
            assert_eq!(out_of(&cell), text.trim_end_matches('\n'), "{name}");
        }
    }

    #[test]
    fn an_unknown_template_says_which_there_are() {
        let (cell, held) = capture();
        let result = cmd_template(&Args {
            positionals: vec!["sonnet".to_string()],
            ..Args::new("template")
        });
        drop(held);
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(out_of(&cell).is_empty());
        assert_eq!(
            error.message,
            "no template 'sonnet' (have: adr, context-brief, design, pack-domain, pack-repo, pack-stack, rca, status, task-brief, task-recall-bridge, test-plan)"
        );
    }
}
