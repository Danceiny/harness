//! Local report facts. Product exit and the ability to hand off are independent.
mod author;
mod view;
use super::{say, EXIT_NOT_DONE, EXIT_OK};
use crate::bail;
use crate::util::{HarnessError, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    build: String,
    environment: String,
    round: String,
    #[serde(default)]
    previous: String,
    changes: String,
    advice: String,
    reason: String,
    #[serde(default)]
    isolation: String,
    reviewed: bool,
    cases: Vec<Case>,
}

/// Evidence is local to one case and kept in observation order.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    kind: String,
    system: String,
    record: String,
    at: String,
    finding: String,
    url: String,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    scope: String,
    required: bool,
    status: String,
    #[serde(default)]
    scenarios: Vec<String>,
    #[serde(default)]
    intermittent: bool,
    #[serde(default)]
    required_infra: Vec<String>,
    #[serde(default)]
    infra: Vec<Observation>,
    #[serde(flatten)]
    details: BTreeMap<String, String>,
}

const EVIDENCE: &[(&str, &[&str])] = &[
    ("ui", &["capture"]),
    ("api", &["request", "response", "log"]),
    ("rpc", &["request", "response", "log"]),
    ("async", &["execution", "result"]),
    ("data", &["before", "after", "trace"]),
    ("performance", &["load", "baseline", "run"]),
    ("partner", &["request", "response", "tracking"]),
];
const ACTION: &[&str] = &["owner", "action", "retest", "review"];
const LINKS: &[&str] = &["capture", "log", "execution", "trace", "run", "tracking"];
const STATES: &[&str] = &["PASS", "FAIL", "BLOCKED", "NOT RUN", "N/A"];

fn link(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    rest.split_once('/').is_some_and(|(host, path)| {
        !host.is_empty()
            && !host.contains(['@', '?', '#'])
            && !path
                .split(['?', '#'])
                .next()
                .unwrap_or_default()
                .trim_matches('/')
                .is_empty()
    }) && !value.contains(char::is_whitespace)
        && !value.contains(['<', '>'])
}

fn frequency(value: &str, initial: bool) -> bool {
    let Some((a, b)) = value.split_once('/') else {
        return false;
    };
    matches!(
        (a.parse::<u64>(), b.parse::<u64>()),
        (Ok(hits), Ok(n)) if n > 0 && hits <= n && (!initial || hits > 0)
    )
}

impl Case {
    fn field(&self, key: &str) -> &str {
        self.details.get(key).map_or("", |v| v.trim())
    }

    fn problems(&self) -> Vec<String> {
        let mut missing = Vec::new();
        for kind in &self.required_infra {
            if kind.trim().is_empty() || !self.infra.iter().any(|row| &row.kind == kind) {
                missing.push(format!("missing infra {kind}"));
            }
        }
        for (index, row) in self.infra.iter().enumerate() {
            for (name, value) in [
                ("kind", &row.kind),
                ("system", &row.system),
                ("record", &row.record),
                ("at", &row.at),
                ("finding", &row.finding),
                ("url", &row.url),
            ] {
                if value.trim().is_empty() || (name == "url" && !link(value)) {
                    missing.push(format!("infra {} {} {name}", index + 1, row.kind));
                }
            }
        }
        for key in self.details.keys().map(String::as_str) {
            if ![
                "expected", "observed", "steps", "initial", "retries", "gaps",
            ]
            .contains(&key)
                && !ACTION.contains(&key)
                && !EVIDENCE.iter().any(|(_, fields)| fields.contains(&key))
            {
                missing.push(format!("unknown field {key}"));
            }
        }
        let mut needed = BTreeSet::from(["expected", "observed"]);
        if self.scope.trim().is_empty() {
            missing.push("scope".into());
        }
        if !STATES.contains(&self.status.as_str()) {
            missing.push("invalid status".into());
        }
        if self.status == "N/A" && self.required {
            missing.push("required case cannot be excluded".into());
        }
        let executed = matches!(self.status.as_str(), "PASS" | "FAIL");
        if executed && self.scenarios.is_empty() {
            missing.push("scenarios".into());
        }
        for scenario in &self.scenarios {
            match EVIDENCE.iter().find(|(name, _)| *name == scenario) {
                Some((_, fields)) if executed => needed.extend(fields.iter().copied()),
                None => missing.push(format!("unknown scenario {scenario}")),
                _ => {}
            }
        }
        if matches!(self.status.as_str(), "FAIL" | "BLOCKED" | "NOT RUN") {
            needed.extend(ACTION.iter().copied());
        }
        if self.status == "FAIL" {
            needed.insert("steps");
        }
        if self.intermittent {
            if self.status != "FAIL" {
                missing.push("keep the intermittent failure separate from retry outcomes".into());
            }
            for key in ["initial", "retries"] {
                if !frequency(self.field(key), key == "initial") {
                    missing.push(format!("{key} hits/runs"));
                }
            }
        }
        for key in needed {
            if self.field(key).is_empty() || (LINKS.contains(&key) && !link(self.field(key))) {
                missing.push(key.into());
            }
        }
        if !self.field("gaps").is_empty() {
            missing.push("unresolved evidence gaps".into());
        }
        missing
    }
}

#[derive(Clone, Copy, Ord, PartialOrd, PartialEq, Eq)]
enum Exit {
    Met,
    Unknown,
    Unmet,
}
impl Exit {
    fn label(self) -> &'static str {
        match self {
            Self::Met => "met",
            Self::Unknown => "undetermined",
            Self::Unmet => "unmet",
        }
    }
}

struct Assessment<'a> {
    exit: Exit,
    scopes: BTreeMap<&'a String, Exit>,
    counts: BTreeMap<&'a str, usize>,
    issues: Vec<String>,
}

impl Report {
    fn assess(&self) -> Assessment<'_> {
        let mut issues = Vec::new();
        for (key, v) in [
            ("build", &self.build),
            ("environment", &self.environment),
            ("round", &self.round),
            ("changes", &self.changes),
            ("reason", &self.reason),
        ] {
            if v.trim().is_empty() {
                issues.push(key.to_string());
            }
        }
        if !self.reviewed {
            issues.push("reviewed: verify evidence and recipient access".into());
        }
        if !matches!(
            self.advice.as_str(),
            "release" | "limited" | "delay" | "stop"
        ) {
            issues.push("advice".into());
        }
        if self.advice == "limited" && !link(&self.isolation) {
            issues.push("isolation evidence".into());
        }
        let mut ids = BTreeSet::new();
        let mut scopes = BTreeMap::new();
        let mut counts = BTreeMap::new();
        let mut invalid = false;
        for (i, c) in self.cases.iter().enumerate() {
            let problems = c.problems();
            if c.id.trim().is_empty()
                || !ids.insert(c.id.trim())
                || !STATES.contains(&c.status.as_str())
            {
                invalid = true;
                issues.push(format!(
                    "case {}: unique id and valid status required",
                    i + 1
                ));
            }
            *counts.entry(c.status.as_str()).or_insert(0usize) += 1;
            if c.required {
                let exit = match c.status.as_str() {
                    "FAIL" => Exit::Unmet,
                    "PASS" if problems.is_empty() && !c.intermittent => Exit::Met,
                    _ => Exit::Unknown,
                };
                let scope = scopes.entry(&c.scope).or_insert(Exit::Met);
                *scope = (*scope).max(exit);
            }
            if !problems.is_empty() {
                issues.push(format!(
                    "case {} [{}]: {}",
                    i + 1,
                    c.id,
                    problems.join(", ")
                ));
            }
        }
        if scopes.is_empty() {
            issues.push("no required criteria".into());
        }
        let mut exit = scopes.values().copied().max().unwrap_or(Exit::Unknown);
        if invalid || self.build.trim().is_empty() || self.environment.trim().is_empty() {
            exit = exit.max(Exit::Unknown);
        }
        if self.advice == "limited" && !scopes.values().any(|v| *v == Exit::Met) {
            issues.push("limited release needs a verified scope".into());
        }
        if self.advice == "release" && exit != Exit::Met {
            issues.push("release requires met exit".into());
        }
        Assessment {
            exit,
            scopes,
            counts,
            issues,
        }
    }

    fn evaluate(&self, format: &str) -> (String, bool) {
        let Assessment {
            exit,
            scopes,
            counts,
            issues,
        } = self.assess();
        if format != "check" {
            return (
                view::render(self, format == "html", exit, &scopes, &issues),
                issues.is_empty(),
            );
        }
        let quality = if issues.is_empty() { "checked" } else { "OPEN" };
        let mut out = format!(
            "# {} · {} · {}\n\n**Exit** {} · **Release advice** {} · **Report quality** {quality}\n\n{}\n\n**Changes** {}\n\n**Execution** {} planned",
            self.build, self.environment, self.round, exit.label(), self.advice,
            self.reason, self.changes, self.cases.len()
        );
        for status in STATES {
            write!(out, " · {status} {}", counts.get(status).unwrap_or(&0)).unwrap();
        }
        for issue in &issues {
            write!(out, "\n- Missing or invalid: {issue}").unwrap();
        }
        (out, issues.is_empty())
    }
}

pub(super) fn run(args: &[String]) -> Result<i32> {
    let usage = "use guide GOAL, init [GOAL], example, check FILE, render FILE, html FILE, validate FILE or deliver FILE OUTPUT [SHA256]";
    let (action, file, target, expected) = match args {
        [a] if a == "init" => {
            say(include_str!("../../data/test-report.toml"));
            return Ok(EXIT_OK);
        }
        [a] if a == "example" => {
            say(include_str!("../../data/test-report-example.toml"));
            return Ok(EXIT_OK);
        }
        [a, goal] if a == "guide" => {
            say(&crate::util::json_text(&author::guide(goal))?);
            return Ok(EXIT_OK);
        }
        [a, goal] if a == "init" => {
            say(&author::candidate(goal)?);
            return Ok(EXIT_OK);
        }
        [a, file] if matches!(a.as_str(), "check" | "render" | "html" | "validate") => {
            (a, file, None, None)
        }
        [a, file, target, rest @ ..] if a == "deliver" && rest.len() <= 1 => {
            (a, file, Some(target), rest.first())
        }
        _ => bail!("{usage}"),
    };
    let text = std::fs::read_to_string(file)?;
    let machine = action == "validate" || target.is_some();
    let report: Report = match toml::from_str(&text) {
        Ok(r) => r,
        Err(e) if machine => {
            say(&serde_json::json!({"valid":false,"diagnostics":[{"subject":"TOML","evidence":e.message(),"repair":"Check field types and table boundaries against init."}]}).to_string());
            return Ok(EXIT_NOT_DONE);
        }
        Err(e) => return Err(HarnessError::new(e.to_string())),
    };
    if machine {
        let assessment = report.assess();
        let mut issues = assessment.issues;
        let digest = crate::util::digest(&text, 64);
        if expected.is_some_and(|sha| sha != &digest) {
            issues.push("source_sha256: candidate changed since review".into());
        }
        let mut receipt = author::receipt(&report, &issues, assessment.exit.label());
        let ok = receipt["valid"] == true;
        receipt["source_sha256"] = serde_json::json!(digest);
        if let Some(target) = target {
            if ok {
                author::deliver(&report, &text, target, &mut receipt)?;
            }
        }
        say(&crate::util::json_text(&receipt)?);
        return Ok(if ok { EXIT_OK } else { EXIT_NOT_DONE });
    }
    let (output, ok) = report.evaluate(action);
    say(&output);
    Ok(if ok { EXIT_OK } else { EXIT_NOT_DONE })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> Report {
        let mut r: Report = toml::from_str(include_str!("../../data/test-report.toml")).unwrap();
        r.build = "rc".into();
        r.environment = "UAT".into();
        r.round = "baseline".into();
        r.changes = "first".into();
        r.advice = "delay".into();
        r.reason = "review pending".into();
        r.reviewed = true;
        let c = &mut r.cases[0];
        c.id = "one".into();
        c.scope = "pay".into();
        c.status = "PASS".into();
        c.scenarios = vec!["ui".into(), "async".into()];
        for (key, value) in [
            ("expected", "paid"),
            ("observed", "paid"),
            ("capture", "https://e/img"),
            ("execution", "https://e/job"),
            ("result", "settled"),
        ] {
            c.details.insert(key.into(), value.into());
        }
        r
    }

    #[test]
    fn mixed_evidence_and_release_are_independent() {
        let mut r = report();
        assert!(r.evaluate("check").1);
        r.cases[0].details.remove("execution");
        let (text, ok) = r.evaluate("check");
        assert!(!ok && text.contains("execution") && text.contains("undetermined"));
        r.cases[0].status = "BLOCKED".into();
        for key in ACTION {
            r.cases[0].details.insert(key.to_string(), "team".into());
        }
        assert!(r.evaluate("check").1);
        r.advice = "release".into();
        assert!(!r.evaluate("check").1);
        r.advice = "limited".into();
        assert!(!r.evaluate("check").1);
        r.isolation = "https://e/isolated".into();
        assert!(!r.evaluate("check").1);
        let mut safe = report().cases.remove(0);
        safe.id = "two".into();
        safe.scope = "search".into();
        r.cases.push(safe);
        assert!(r.evaluate("check").1);
    }

    #[test]
    fn failed_required_case_dominates_unknown_and_clean_retries() {
        let mut r = report();
        let c = &mut r.cases[0];
        c.status = "FAIL".into();
        c.intermittent = true;
        for key in ACTION {
            c.details.insert(key.to_string(), "team".into());
        }
        c.details.insert("steps".into(), "replay".into());
        c.details.insert("initial".into(), "1/100".into());
        c.details.insert("retries".into(), "0/50".into());
        assert!(r.evaluate("check").1);
        let mut other = report().cases.remove(0);
        other.status = "NOT RUN".into();
        r.cases.push(other);
        let (text, ok) = r.evaluate("check");
        assert!(!ok && text.contains("unique id") && text.contains("unmet"));
        assert!(!frequency("2/1", true));
        assert!(!frequency("0/5", true));
    }
}
