//! A bounded, local projection of explicitly selected Obelisk user messages.
//! Never execute a provider, open a transcript or scan a directory on task creation.
use crate::bail;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

#[derive(Deserialize, Serialize, Clone)]
struct Excerpt {
    id: String,
    source: String,
    text: String,
}

impl Excerpt {
    fn line(&self) -> String {
        format!(
            "Obelisk {} [{}] (historical, verify before use) {}",
            self.id, self.source, self.text
        )
    }
}

fn scope(project: &Project) -> String {
    util::digest(
        &format!("{}\0{}", paths::place(&project.root), project.id()),
        32,
    )
}

fn key(scope: &str, source: &str, text: &str) -> String {
    util::digest(&format!("{scope}\0{source}\0{text}"), 24)
}

fn read(path: &Path, limit: u64) -> Result<String> {
    if !fs::symlink_metadata(path)?.is_file() {
        bail!("expected a regular file");
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > limit {
        bail!("recall input exceeds {limit} bytes");
    }
    Ok(text)
}

fn preview(scope: &str, data: &str) -> Result<Vec<Excerpt>> {
    let value = util::parse_json(data, "Obelisk USF")?;
    let session = &value["session"];
    let id = session["id"].as_str().unwrap_or_default();
    let Some(turns) = session["turns"].as_array() else {
        bail!("expected one USF session")
    };
    if session["usf"] != 1
        || session["harness"]["name"] != "codex"
        || !id.starts_with("codex:")
        || id.len() != 42
        || !id[6..].bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
    {
        bail!("expected one Codex USF v1 session");
    }
    let mut out = Vec::new();
    for (i, turn) in turns.iter().enumerate() {
        let Some(items) = turn["items"].as_array() else {
            bail!("missing USF turn items")
        };
        for (j, item) in items.iter().enumerate() {
            if item["type"] != "user" {
                continue;
            }
            let Some(raw) = item["content"].as_str() else {
                continue;
            };
            let (safe, _) = super::redact::redact(raw);
            let text = util::one_line(&safe, 160);
            if text.is_empty() {
                continue;
            }
            let source = format!("{id}/{i}/{j}");
            out.push(Excerpt {
                id: key(scope, &source, &text),
                source,
                text,
            });
            if out.len() == 64 {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

fn load(path: &Path, scope: &str) -> Result<Vec<Excerpt>> {
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let entries: Vec<Excerpt> = serde_json::from_str(&read(path, 128 * 1024)?)
        .map_err(|_| HarnessError::new("invalid Obelisk recall index"))?;
    if entries.len() > 64
        || entries.iter().any(|e| {
            e.id != key(scope, &e.source, &e.text)
                || e.text != util::one_line(&e.text, 160)
                || e.source != util::one_line(&e.source, 80)
        })
    {
        bail!("wrong scope or damaged Obelisk recall index");
    }
    Ok(entries)
}

fn ranked(entries: &[Excerpt], query: &str) -> Vec<String> {
    let query = util::one_line(query, 512);
    let mut terms = crate::memory::words_worth_matching(&query);
    // Adjacent Han characters also match inside an unsegmented sentence.
    let chars: Vec<_> = query.chars().collect();
    for pair in chars.windows(2) {
        if pair.iter().all(|c| ('\u{3400}'..='\u{9fff}').contains(c)) {
            terms.push(pair.iter().collect());
        }
    }
    terms.sort();
    terms.dedup();
    let mut hits = Vec::new();
    for entry in entries.iter().rev() {
        let text = entry.text.to_lowercase();
        let score = terms
            .iter()
            .filter(|word| text.contains(word.as_str()))
            .count();
        if score > 0 {
            hits.push((score, entry));
        }
    }
    hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    hits.into_iter().take(2).map(|(_, e)| e.line()).collect()
}

fn index(scope: &str) -> std::path::PathBuf {
    paths::home()
        .join("obelisk-recall")
        .join(format!("{scope}.json"))
}

fn permitted(project: &Project) -> bool {
    paths::home().join("obelisk-recall").is_dir()
        && crate::distillation::permits_local_recall(project)
        && crate::config::load_engineer().is_ok_and(|cfg| cfg.memory.recall_in_brief)
}

pub fn active(project: &Project) -> bool {
    if !permitted(project) {
        return false;
    }
    let scope = scope(project);
    load(&index(&scope), &scope).is_ok_and(|entries| !entries.is_empty())
}

pub fn matches(project: &Project, query: &str) -> Vec<String> {
    if !permitted(project) {
        return Vec::new();
    }
    let scope = scope(project);
    load(&index(&scope), &scope)
        .map(|entries| ranked(&entries, query))
        .unwrap_or_default()
}

pub fn manage(
    project: &Project,
    file: &str,
    allow: &str,
    drop: &str,
    query: &str,
) -> Result<Vec<String>> {
    let scope = scope(project);
    let path = index(&scope);
    let added = match (file, allow, drop, query) {
        ("", "", "", "") => return Ok(load(&path, &scope)?.iter().map(Excerpt::line).collect()),
        ("", "", "", q) => return Ok(ranked(&load(&path, &scope)?, q)),
        ("", "", _, "") => None,
        ("", _, _, _) => bail!("--allow requires --usf"),
        (_, _, "", "") => {
            let items = preview(&scope, &read(Path::new(file), 8 * 1024 * 1024)?)?;
            if allow.is_empty() {
                return Ok(items.iter().map(Excerpt::line).collect());
            }
            Some(items.into_iter().find(|e| e.id == allow).ok_or_else(|| {
                HarnessError::new("preview ID does not match this repository and export")
            })?)
        }
        _ => bail!("use --usf with optional --allow, --drop or --search separately"),
    };
    let _lock = util::locked(&path, Duration::from_secs(2))?;
    let mut entries = load(&path, &scope)?;
    let message = if let Some(entry) = added {
        if !entries.iter().any(|e| e.id == allow) {
            if entries.len() >= 64 {
                bail!("64 excerpts allowed; drop one first");
            }
            entries.push(entry);
        }
        format!("Allowed {allow} for local task recall")
    } else {
        let before = entries.len();
        entries.retain(|e| e.id != drop);
        if before == entries.len() {
            bail!("unknown recall ID");
        }
        format!("Revoked {drop}")
    };
    util::write_json(&path, &serde_json::json!(entries), util::PRIVATE_MODE)?;
    Ok(vec![message])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn export(words: &str) -> String {
        json!({"session": {
            "id":"codex:00000000-0000-4000-8000-000000000001",
            "harness":{"name":"codex"}, "usf":1,
            "turns":[{"items":[
                {"type":"assistant","content":"do not project"},
                {"type":"tool_result","content":"do not project"},
                {"type":"user","content":words}
            ]}]
        }})
        .to_string()
    }

    #[test]
    fn only_the_displayed_user_excerpt_is_selected_and_bound_to_its_scope() {
        let _home = crate::testutil::Home::new("recall-");
        let input = export(&format!("供应商暂停报价\n{}", "字".repeat(300)));
        let items = preview("repo", &input).unwrap();
        assert_eq!(items.len(), 1);
        assert!(!items[0].line().contains("do not project"));
        assert!(!items[0].text.contains('\n'));
        assert!(items[0].text.chars().count() <= 160);
        assert_ne!(items[0].id, preview("other", &input).unwrap()[0].id);
        assert_ne!(
            items[0].id,
            preview("repo", &export("changed")).unwrap()[0].id
        );
        assert_eq!(ranked(&items, "跟进供应商无报价").len(), 1);
        assert!(ranked(&items, "nothing relevant").is_empty());
        assert!(preview("repo", "[]").is_err());
    }

    #[test]
    fn two_results_at_most_ranked_by_overlap_then_recency() {
        let _home = crate::testutil::Home::new("recall-");
        let entries: Vec<_> = ["pricing backend", "pricing second", "pricing third"]
            .iter()
            .flat_map(|s| preview("repo", &export(s)).unwrap())
            .collect();
        let hits = ranked(&entries, "pricing backend");
        assert_eq!(hits.len(), 2);
        assert!(hits[0].ends_with("pricing backend"));
        assert!(hits[1].ends_with("pricing third"));
    }
}
