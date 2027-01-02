//! Read only when the desktop report is opened. Never return journal text or transcripts.
use super::*;
use crate::{journal, paths::Project, usage};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, serde::Serialize)]
struct Counts {
    automatic: usize,
    requests: usize,
    decisions: usize,
    completed: usize,
    prompt_estimate: usize,
}

impl Counts {
    fn add(&mut self, event: &Value) {
        match event["kind"].as_str().unwrap_or_default() {
            "auth.auto" => {
                self.automatic += 1;
                // A proxy for the short question that could otherwise have gone into chat.
                let text = event["what"].as_str().unwrap_or_default();
                let ascii = text.chars().filter(char::is_ascii).count();
                self.prompt_estimate += ascii.div_ceil(4) + text.chars().count() - ascii;
            }
            "auth.request" => self.requests += 1,
            "auth.approve" => self.decisions += 1,
            "auth.denied" if crate::auth::explicit_denial(event) => self.decisions += 1,
            "task.state" if event["state"] == "done" => self.completed += 1,
            _ => {}
        }
    }
}

pub fn report(days: i64, include_usage: bool) -> Result<Value> {
    let now = util::now();
    let since = now - util::time_delta(days * 86_400)?;
    let mut projects = BTreeSet::new();
    let mut total = Counts::default();
    let mut daily = BTreeMap::new();
    for offset in 0..=days {
        let date = now - util::time_delta(offset * 86_400)?;
        daily.insert(date.format("%Y-%m-%d").to_string(), Counts::default());
    }
    for event in journal::all() {
        let Ok(at) = util::parse_iso(event["ts"].as_str().unwrap_or_default()) else {
            continue;
        };
        if at < since || at > now {
            continue;
        }
        if let Some(id) = event["project"]
            .as_str()
            .filter(|id| !id.is_empty() && *id != "." && *id != ".." && !id.contains(['/', '\\']))
        {
            projects.insert(id.to_string());
        }
        total.add(&event);
        daily
            .entry(at.format("%Y-%m-%d").to_string())
            .or_default()
            .add(&event);
    }
    let mut result = json!({"schema":"harness.impact/v1", "at":util::iso(now),
        "days":days, "counts":total, "daily":daily});
    if include_usage {
        let (mut known, mut sources, mut failed) = (0, 0, 0);
        let mut tokens = None;
        let mut cached = 0;
        for id in projects {
            let project = Project::named("/", id);
            let Ok(report) = usage::report(&project, days, "", None) else {
                failed += 1;
                continue;
            };
            known += report.known;
            sources += report.sources;
            for usage in report.rows.into_iter().filter_map(|row| row.tokens) {
                *tokens.get_or_insert(0_i64) += usage.total();
                cached += usage.cache_read;
            }
        }
        result["usage"] = json!({"tokens":tokens, "cache_read":cached,
            "known":known, "sources":sources, "failed":failed});
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    #[test]
    fn only_standing_grant_hits_avoid_an_approval() {
        let mut counts = Counts::default();
        for kind in [
            "auth.auto",
            "auth.use",
            "auth.request",
            "auth.approve",
            "auth.denied",
            "auth.deny",
            "auth.withdraw",
            "auth.promote",
        ] {
            counts.add(&json!({"kind":kind, "what":"test一下", "via":"chat"}));
        }
        assert_eq!(
            (
                counts.automatic,
                counts.requests,
                counts.decisions,
                counts.prompt_estimate
            ),
            (1, 1, 2, 3)
        );
    }

    #[test]
    fn manual_decisions_exclude_unconfirmed_stops_in_both_daily_and_total_counts() {
        let mut home = Home::new("impact-");
        home.set_more("HARNESS_NOW", "2026-11-01T12:00:00Z");
        journal::log("auth.request", None, vec![]);
        journal::log(
            "auth.denied",
            None,
            vec![("via", json!("tty")), ("implicit_denial", json!(true))],
        );
        for via in ["tty", "asker", ""] {
            journal::log("auth.denied", None, vec![("via", json!(via))]);
        }
        journal::log("auth.denied", None, vec![]);

        home.set_more("HARNESS_NOW", "2026-11-02T12:00:00Z");
        journal::log(
            "auth.denied",
            None,
            vec![("via", json!("tty")), ("implicit_denial", json!(false))],
        );
        journal::log("auth.denied", None, vec![("via", json!("channel:desktop"))]);
        journal::log("auth.approve", None, vec![("via", json!("native"))]);
        let impact = report(2, false).unwrap();
        assert_eq!(impact["daily"]["2026-11-01"]["requests"], 1);
        assert_eq!(impact["daily"]["2026-11-01"]["decisions"], 0);
        assert_eq!(impact["daily"]["2026-11-02"]["decisions"], 3);
        assert_eq!(impact["counts"]["decisions"], 3);
    }
}
