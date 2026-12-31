//! The ORG-01 experiment (`experiments/org-01/`): one input protocol, two generated Org Pack
//! drafts, held to the MECE rules of `docs/org-layers.md`.
//!
//! What is checked here is the artifacts, not the model: the two inputs share one shape; each
//! draft's `manifest.toml` lists every pack once with the right kind, scope and path, custom
//! domains extend shared ids in the same manifest, every body agrees with its manifest entry,
//! `bindings/` lives only under custom domains and holds 5–9 Markdown files, no directory is an
//! orphan, the proposed site pin binds only listed ids, and `approval.json` says the draft is not
//! in force. The two drafts must differ in seats, acceptance and escalation, and each must list
//! the open questions its input's conflicts call for. The `harness-rd` proposal would replace this
//! repository's `.harness/project.toml`: its recorded config diff must still say what that adds,
//! changes and drops.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn experiments() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .join("experiments/org-01")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn toml_at(path: &Path) -> toml::Value {
    let text = read(path);
    toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn json_at(path: &Path) -> serde_json::Value {
    let text = read(path);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn drafts() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(experiments().join("drafts"))
        .expect("experiments/org-01/drafts")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}

fn inputs() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(experiments().join("inputs"))
        .expect("experiments/org-01/inputs")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    found.sort();
    found
}

fn front_matter(text: &str) -> Option<(BTreeMap<String, String>, String)> {
    let rest = text.strip_prefix("---\n")?;
    let (head, body) = rest.split_once("\n---\n")?;
    let mut fields = BTreeMap::new();
    for line in head.lines() {
        if let Some((key, value)) = line.split_once(':') {
            fields.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    Some((fields, body.to_string()))
}

fn list_extends(raw: &str) -> Vec<String> {
    raw.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|part| {
            part.trim()
                .trim_matches(|c| c == '\'' || c == '"')
                .to_string()
        })
        .filter(|part| !part.is_empty())
        .collect()
}

fn strings(value: &toml::Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// One draft's problems against the MECE pack rules. Empty when the draft is valid.
fn problems_in(draft: &Path) -> Vec<String> {
    let name = draft.file_name().unwrap().to_string_lossy().into_owned();
    let mut problems = Vec::new();
    let manifest_path = draft.join("manifest.toml");
    if !manifest_path.is_file() {
        return vec![format!("{name}: manifest.toml missing")];
    }
    let manifest = toml_at(&manifest_path);
    let org_id = manifest
        .get("org")
        .and_then(|org| org.get("id"))
        .and_then(|id| id.as_str())
        .unwrap_or("");
    if org_id.is_empty() {
        problems.push("manifest: [org].id is empty".to_string());
    }
    let packs = manifest
        .get("pack")
        .and_then(|p| p.as_array())
        .cloned()
        .unwrap_or_default();
    if !(3..=9).contains(&packs.len()) {
        problems.push(format!("manifest: {} pack(s); want 3–9", packs.len()));
    }
    let mut ids: BTreeMap<String, &toml::Value> = BTreeMap::new();
    for (i, pack) in packs.iter().enumerate() {
        let pid = pack.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if pid.is_empty() {
            problems.push(format!("manifest pack[{i}]: id empty"));
            continue;
        }
        if ids.insert(pid.to_string(), pack).is_some() {
            problems.push(format!("manifest: duplicate id {pid}"));
        }
    }
    let shared_domains: BTreeSet<String> = ids
        .iter()
        .filter(|(_, p)| {
            p.get("kind").and_then(|v| v.as_str()) == Some("domain")
                && p.get("scope").and_then(|v| v.as_str()) == Some("shared")
        })
        .map(|(id, _)| id.clone())
        .collect();
    let domain_count = ids
        .values()
        .filter(|p| p.get("kind").and_then(|v| v.as_str()) == Some("domain"))
        .count();
    if !(5..=9).contains(&domain_count) {
        problems.push(format!(
            "manifest: {domain_count} top-level domain id(s); want 5–9 where possible"
        ));
    }
    for (pid, pack) in &ids {
        let kind = pack.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let scope = pack.get("scope").and_then(|v| v.as_str());
        let path = pack.get("path").and_then(|v| v.as_str()).unwrap_or("");
        if !["craft", "stack", "domain"].contains(&kind) {
            problems.push(format!("pack {pid}: kind {kind:?} not craft|stack|domain"));
            continue;
        }
        let want = match kind {
            "domain" => {
                if !matches!(scope, Some("shared") | Some("custom")) {
                    problems.push(format!(
                        "pack {pid}: domain scope {scope:?} not shared|custom"
                    ));
                    continue;
                }
                format!("domains/{}/{pid}", scope.unwrap())
            }
            "craft" => {
                if scope.is_some() {
                    problems.push(format!("pack {pid}: scope is domain-only"));
                }
                format!("craft/{pid}")
            }
            _ => {
                if scope.is_some() {
                    problems.push(format!("pack {pid}: scope is domain-only"));
                }
                format!("stacks/{pid}")
            }
        };
        if path != want {
            problems.push(format!("pack {pid}: path {path:?} should be {want:?}"));
        }
        let extends = strings(pack, "extends");
        if kind == "domain" && scope == Some("custom") {
            if extends.is_empty() {
                problems.push(format!("pack {pid}: custom domain must extend a shared id"));
            }
            for parent in &extends {
                if !shared_domains.contains(parent) {
                    problems.push(format!(
                        "pack {pid}: extends {parent:?}, not a shared domain in this manifest"
                    ));
                }
            }
        } else if !extends.is_empty() {
            problems.push(format!("pack {pid}: only custom domains carry extends"));
        }
        // Body
        let body_path = draft.join(path).join(format!("{pid}.md"));
        if !body_path.is_file() {
            problems.push(format!("pack {pid}: body {path}/{pid}.md missing"));
            continue;
        }
        let text = read(&body_path);
        let Some((fields, body)) = front_matter(&text) else {
            problems.push(format!("pack {pid}: body has no front matter"));
            continue;
        };
        if fields.get("name").map(String::as_str) != Some(pid.as_str()) {
            problems.push(format!("pack {pid}: front matter name disagrees with id"));
        }
        if fields.get("kind").map(String::as_str) != Some(kind) {
            problems.push(format!(
                "pack {pid}: front matter kind disagrees with manifest"
            ));
        }
        if kind == "domain" {
            if fields.get("scope").map(String::as_str) != scope {
                problems.push(format!(
                    "pack {pid}: front matter scope disagrees with manifest"
                ));
            }
            let got = list_extends(fields.get("extends").map(String::as_str).unwrap_or("[]"));
            let mut want_ext = extends.clone();
            let mut got_ext = got.clone();
            want_ext.sort();
            got_ext.sort();
            if scope == Some("custom") && got_ext != want_ext {
                problems.push(format!(
                    "pack {pid}: front matter extends {got:?} != {extends:?}"
                ));
            }
            if scope == Some("shared") && fields.contains_key("extends") {
                problems.push(format!("pack {pid}: shared domain carries extends"));
            }
        } else if fields.contains_key("scope") {
            problems.push(format!("pack {pid}: front matter scope is domain-only"));
        }
        if fields.get("load_when").map_or(0, |w| w.chars().count()) <= 10 {
            problems.push(format!("pack {pid}: load_when missing or too short"));
        }
        if !body.trim_start().starts_with("# ") {
            problems.push(format!("pack {pid}: body does not open with a title"));
        }
        // Bindings
        let bindings = draft.join(path).join("bindings");
        if bindings.exists() {
            if !(kind == "domain" && scope == Some("custom")) {
                problems.push(format!(
                    "pack {pid}: bindings/ only belongs to a custom domain"
                ));
            } else {
                let entries: Vec<PathBuf> = std::fs::read_dir(&bindings)
                    .expect("bindings/")
                    .flatten()
                    .map(|e| e.path())
                    .collect();
                let md = entries
                    .iter()
                    .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "md"))
                    .count();
                if md != entries.len() {
                    problems.push(format!("pack {pid}: bindings/ holds non-Markdown files"));
                }
                if !(5..=9).contains(&md) {
                    problems.push(format!("pack {pid}: bindings/ has {md} file(s); want 5–9"));
                }
            }
        }
    }
    // Orphans: every directory under the four trees is a listed pack path.
    let listed: BTreeSet<&str> = ids
        .values()
        .filter_map(|p| p.get("path").and_then(|v| v.as_str()))
        .collect();
    for top in ["craft", "stacks", "domains/shared", "domains/custom"] {
        let base = draft.join(top);
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                let rel = format!("{top}/{}", entry.file_name().to_string_lossy());
                if !listed.contains(rel.as_str()) {
                    problems.push(format!("orphan directory {rel} is not in manifest.toml"));
                }
            }
        }
    }
    // Proposed site pin
    let site_path = draft.join("site.project.toml");
    if !site_path.is_file() {
        problems.push("site.project.toml missing".to_string());
    } else {
        let site = toml_at(&site_path);
        let rev = site
            .get("packs")
            .and_then(|p| p.get("rev"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if rev != "draft" {
            problems.push(format!(
                "site.project.toml: [packs].rev is {rev:?}; want \"draft\""
            ));
        }
        let remote = site
            .get("packs")
            .and_then(|p| p.get("remote"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if remote.is_empty() {
            problems.push("site.project.toml: [packs].remote is empty".to_string());
        }
        let domains = site
            .get("domains")
            .map(|d| strings(d, "ids"))
            .unwrap_or_default();
        let stacks = site
            .get("stacks")
            .map(|s| strings(s, "ids"))
            .unwrap_or_default();
        if domains.len() > 9 {
            problems.push(format!(
                "site.project.toml: binds {} domain ids; want <= 9",
                domains.len()
            ));
        }
        for id in &domains {
            let kind = ids
                .get(id)
                .and_then(|p| p.get("kind"))
                .and_then(|v| v.as_str());
            if kind != Some("domain") {
                problems.push(format!(
                    "site.project.toml: domain id {id:?} is not a domain pack"
                ));
            }
        }
        for id in &stacks {
            let kind = ids
                .get(id)
                .and_then(|p| p.get("kind"))
                .and_then(|v| v.as_str());
            if kind != Some("stack") {
                problems.push(format!(
                    "site.project.toml: stack id {id:?} is not a stack pack"
                ));
            }
        }
        let verify = site
            .get("gates")
            .and_then(|g| g.get("verify"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if verify.is_empty() {
            problems.push("site.project.toml: [gates].verify is empty".to_string());
        }
        let items = site
            .get("dod")
            .and_then(|d| d.get("item"))
            .and_then(|i| i.as_array())
            .cloned()
            .unwrap_or_default();
        if items.is_empty() {
            problems.push("site.project.toml: no [[dod.item]] entries".to_string());
        }
        for item in &items {
            let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let has_text = item
                .get("text")
                .and_then(|v| v.as_str())
                .is_some_and(|t| !t.is_empty());
            let has_run = item
                .get("run")
                .and_then(|v| v.as_str())
                .is_some_and(|t| !t.is_empty());
            if id.is_empty() || !(has_text || has_run) {
                problems.push(format!(
                    "site.project.toml: dod item {id:?} needs id and text or run"
                ));
            }
        }
    }
    // Approval
    let approval_path = draft.join("approval.json");
    if !approval_path.is_file() {
        problems.push("approval.json missing".to_string());
    } else {
        let approval = json_at(&approval_path);
        if approval.get("status").and_then(|v| v.as_str()) != Some("draft") {
            problems.push("approval.json: status must be \"draft\"".to_string());
        }
        if approval.get("approved").and_then(|v| v.as_bool()) != Some(false) {
            problems.push("approval.json: approved must be false".to_string());
        }
        if approval.get("in_force").and_then(|v| v.as_bool()) != Some(false) {
            problems.push("approval.json: in_force must be false".to_string());
        }
    }
    if !draft.join("README.md").is_file() {
        problems.push("README.md missing".to_string());
    }
    problems
        .into_iter()
        .map(|p| format!("{name}: {p}"))
        .collect()
}

#[test]
fn every_draft_obeys_the_mece_pack_rules() {
    let found = drafts();
    assert_eq!(found.len(), 2, "two drafts expected: {found:?}");
    let mut problems = Vec::new();
    for draft in &found {
        problems.extend(problems_in(draft));
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn the_two_inputs_share_one_protocol_shape() {
    let found = inputs();
    assert_eq!(found.len(), 2, "two inputs expected: {found:?}");
    let required: BTreeSet<&str> = [
        "protocol",
        "company",
        "goals",
        "people",
        "data_scope",
        "budget",
        "approval_requirements",
        "industry_constraints",
        "existing_assets",
    ]
    .into_iter()
    .collect();
    for path in &found {
        let input = json_at(path);
        assert_eq!(
            input.get("protocol").and_then(|v| v.as_str()),
            Some("harness.org-config/v1"),
            "{}",
            path.display()
        );
        let keys: BTreeSet<&str> = input
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, required, "{}: protocol fields", path.display());
        for (parent, child) in [
            ("company", "id"),
            ("company", "name"),
            ("people", "leader"),
            ("people", "existing"),
            ("people", "to_hire"),
            ("data_scope", "may_read"),
            ("data_scope", "may_write"),
            ("data_scope", "must_not_touch"),
            ("data_scope", "unknown"),
            ("budget", "monthly_usd"),
            ("budget", "token_usd_per_month"),
            ("approval_requirements", "irreversible"),
            ("approval_requirements", "approvers"),
            ("approval_requirements", "missing"),
            ("industry_constraints", "known"),
            ("industry_constraints", "unclear"),
            ("existing_assets", "repo"),
        ] {
            assert!(
                input[parent].get(child).is_some(),
                "{}: {parent}.{child} missing",
                path.display()
            );
        }
    }
}

#[test]
fn the_drafts_differ_in_seats_acceptance_and_escalation() {
    let found = drafts();
    let a = json_at(&found[0].join("seats.json"));
    let b = json_at(&found[1].join("seats.json"));
    let seats = |v: &serde_json::Value| v["seats"].as_array().expect("seats").clone();
    let (sa, sb) = (seats(&a), seats(&b));
    assert_ne!(
        sa.len(),
        sb.len(),
        "the two drafts should differ in seat count"
    );
    let roles = |s: &[serde_json::Value]| -> BTreeSet<String> {
        s.iter()
            .map(|x| x["role"].as_str().unwrap_or("").to_string())
            .collect()
    };
    assert_ne!(roles(&sa), roles(&sb), "responsibilities should differ");
    let acceptance = |s: &[serde_json::Value]| -> BTreeSet<String> {
        s.iter()
            .flat_map(|x| x["acceptance"].as_array().cloned().unwrap_or_default())
            .map(|t| t.as_str().unwrap_or("").to_string())
            .collect()
    };
    let esc = |s: &[serde_json::Value]| -> BTreeSet<String> {
        s.iter()
            .flat_map(|x| x["escalation"].as_array().cloned().unwrap_or_default())
            .map(|t| t.as_str().unwrap_or("").to_string())
            .collect()
    };
    assert_ne!(acceptance(&sa), acceptance(&sb), "acceptance should differ");
    assert_ne!(esc(&sa), esc(&sb), "escalation should differ");
    // Every seat says why it exists; a reusing seat names the existing one it reuses.
    for (draft, seats) in [(&found[0], &sa), (&found[1], &sb)] {
        for seat in seats {
            let id = seat["id"].as_str().unwrap_or("");
            assert!(
                !seat["why"].as_str().unwrap_or("").is_empty(),
                "{id}: why empty"
            );
            if seat["reuses"].as_bool() == Some(true) {
                let reused = seat["reuses_seat"].as_str().unwrap_or("");
                assert!(!reused.is_empty(), "{id}: reuses_seat empty");
            }
            assert!(
                !seat["acceptance"].as_array().map_or(true, |a| a.is_empty()),
                "{id}: no acceptance"
            );
            assert!(
                !seat["escalation"].as_array().map_or(true, |a| a.is_empty()),
                "{id}: no escalation"
            );
        }
        let _ = draft;
    }
}

#[test]
fn open_questions_cover_every_conflict_the_inputs_state() {
    for draft in drafts() {
        let seats = json_at(&draft.join("seats.json"));
        let questions = seats["open_questions"]
            .as_array()
            .expect("open_questions")
            .clone();
        let kinds: BTreeSet<String> = questions
            .iter()
            .map(|q| q["kind"].as_str().unwrap_or("").to_string())
            .collect();
        for q in &questions {
            assert!(
                q["question"].as_str().unwrap_or("").ends_with('?'),
                "question must end with ?: {q}"
            );
            assert!(
                !q["who"].as_str().unwrap_or("").is_empty(),
                "who empty: {q}"
            );
            assert!(
                !q["evidence"].as_str().unwrap_or("").is_empty(),
                "evidence empty: {q}"
            );
        }
        assert!(
            kinds.contains("budget_conflict"),
            "{}: the budget arithmetic conflicts, so a budget_conflict question is required: {kinds:?}",
            draft.display()
        );
        assert!(
            kinds.contains("unclear_industry_constraint"),
            "{}: industry_constraints.unclear is non-empty: {kinds:?}",
            draft.display()
        );
        // The customer-service input has approval_requirements.missing non-empty; the R&D input has none.
        let company = toml_at(&draft.join("manifest.toml"))
            .get("org")
            .and_then(|o| o.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if company == "pinecone-desk" {
            assert!(
                kinds.contains("missing_permission"),
                "{company}: approval_requirements.missing is non-empty: {kinds:?}"
            );
        }
    }
}

#[test]
fn the_drafts_are_not_in_force_and_the_protocol_is_documented() {
    let doc = read(&experiments().join("protocol/input-protocol.md"));
    for field in [
        "company.id",
        "goals[]",
        "people.existing[]",
        "people.to_hire",
        "data_scope",
        "budget",
        "approval_requirements",
        "industry_constraints",
        "existing_assets",
    ] {
        assert!(
            doc.contains(field),
            "input-protocol.md does not name {field}"
        );
    }
    for draft in drafts() {
        let approval = json_at(&draft.join("approval.json"));
        assert_eq!(approval["approved"], serde_json::Value::Bool(false));
        assert_eq!(approval["in_force"], serde_json::Value::Bool(false));
    }
    // This repository's own pin must not have changed: the drafts are not in force here.
    let own = toml_at(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(".harness/project.toml"),
    );
    assert!(
        own.get("packs").is_none(),
        "the repository's own project.toml must not pin a draft pack"
    );
}

/// An array of tables that each carry a string `id` (`[[dod.item]]`, `[[gates.part]]`).
fn keyed_by_id(value: &toml::Value) -> bool {
    value.as_array().is_some_and(|items| {
        !items.is_empty()
            && items
                .iter()
                .all(|item| item.is_table() && item.get("id").and_then(|id| id.as_str()).is_some())
    })
}

fn by_id(value: &toml::Value) -> BTreeMap<String, toml::Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| Some((item.get("id")?.as_str()?.to_string(), item.clone())))
        .collect()
}

/// What replacing `current` with `proposed` adds, changes and drops, at the highest path where
/// they differ — the same walk as `diff_drafts.py --against`.
fn config_changes(
    current: &toml::Value,
    proposed: &toml::Value,
    path: &str,
    out: &mut Vec<(&'static str, String)>,
) {
    let at = |key: &str| {
        if path.is_empty() {
            key.to_string()
        } else {
            format!("{path}.{key}")
        }
    };
    let none = toml::Value::Array(Vec::new());
    if let (Some(cur), Some(new)) = (current.as_table(), proposed.as_table()) {
        let keys: BTreeSet<&String> = cur.keys().chain(new.keys()).collect();
        for key in keys {
            match (cur.get(key.as_str()), new.get(key.as_str())) {
                (None, Some(p)) if keyed_by_id(p) => config_changes(&none, p, &at(key), out),
                (None, Some(_)) => out.push(("add", at(key))),
                (Some(c), None) if keyed_by_id(c) => config_changes(c, &none, &at(key), out),
                (Some(_), None) => out.push(("drop", at(key))),
                (Some(c), Some(p)) => config_changes(c, p, &at(key), out),
                (None, None) => {}
            }
        }
        return;
    }
    let empty = |v: &toml::Value| v.as_array().is_some_and(|items| items.is_empty());
    let listed = |v: &toml::Value| keyed_by_id(v) || empty(v);
    if listed(current) && listed(proposed) && (keyed_by_id(current) || keyed_by_id(proposed)) {
        let (cur, new) = (by_id(current), by_id(proposed));
        let ids: BTreeSet<&String> = cur.keys().chain(new.keys()).collect();
        for id in ids {
            let at = format!("{path}[{id}]");
            match (cur.get(id), new.get(id)) {
                (None, Some(_)) => out.push(("add", at)),
                (Some(_), None) => out.push(("drop", at)),
                (Some(c), Some(p)) => config_changes(c, p, &at, out),
                (None, None) => {}
            }
        }
    } else if current != proposed {
        out.push(("change", path.to_string()));
    }
}

#[test]
fn the_harness_rd_proposal_says_what_applying_it_would_drop() {
    // The proposal is a whole `.harness/project.toml` for this repository. Applied as written it
    // replaces the file, so a reviewer must see what would be lost, not only what is new.
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    let proposed = toml_at(&experiments().join("drafts/harness-rd/site.project.toml"));
    let current = toml_at(&checkout.join(".harness/project.toml"));
    let mut changes = Vec::new();
    config_changes(&current, &proposed, "", &mut changes);
    let recorded = json_at(&experiments().join("results/harness-rd.config-diff.json"));
    let markdown = read(&experiments().join("results/harness-rd.config-diff.md"));
    assert_eq!(recorded["current"], ".harness/project.toml");
    assert_eq!(
        recorded["proposed"],
        "experiments/org-01/drafts/harness-rd/site.project.toml"
    );
    let regenerate =
        "python3 experiments/org-01/diff_drafts.py experiments/org-01/drafts/harness-rd \
         --against .harness/project.toml \
         --out-md experiments/org-01/results/harness-rd.config-diff.md \
         --out-json experiments/org-01/results/harness-rd.config-diff.json";
    for kind in ["add", "change", "drop"] {
        let computed: Vec<String> = changes
            .iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, path)| path.clone())
            .collect();
        let listed: Vec<String> = recorded[kind]
            .as_array()
            .unwrap_or_else(|| panic!("harness-rd.config-diff.json has no `{kind}` list"))
            .iter()
            .map(|path| path.as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(
            listed, computed,
            "results/harness-rd.config-diff.json `{kind}` no longer matches the draft and \
             .harness/project.toml; from the checkout root run: {regenerate}"
        );
        for path in &computed {
            assert!(
                markdown.contains(&format!("| `{path}` |")),
                "results/harness-rd.config-diff.md does not list `{path}`; run: {regenerate}"
            );
        }
    }
}
