//! A grant is scoped to the existing destination, never to a release or list of actions.
use super::*;
use crate::telemetry_policy::{valid_categories, CATEGORIES};

fn category(f: &str, m: &str) -> &'static str {
    if f.starts_with("ui_") {
        return "surfaces";
    }
    if matches!(
        m,
        "outcome_idea"
            | "outcome_delivered"
            | "outcome_trial"
            | "outcome_sale"
            | "outcome_feedback_applied"
    ) {
        return "business";
    }
    if m.starts_with("outcome_human_") {
        return "effort";
    }
    if matches!(f, "mission" | "delivery") || m.starts_with("outcome_") {
        return "mission";
    }
    if f.starts_with("op_") || f == "quality" || matches!(m, "request_ok" | "request_error") {
        return "operations";
    }
    "basic"
}
pub(super) fn select(answer: &str, allowed: &[String]) -> util::Result<Vec<String>> {
    let mut chosen = if answer == "send" {
        allowed.to_vec()
    } else {
        answer
            .strip_prefix("send ")
            .unwrap_or("")
            .split(',')
            .map(|v| v.trim().to_owned())
            .collect()
    };
    if !valid_categories(&chosen) || chosen.iter().any(|name| !allowed.contains(name)) {
        return Err(HarnessError::new(
            "select basic and only listed categories, once each",
        ));
    }
    chosen.sort_by_key(|name| CATEGORIES.iter().position(|c| c == name));
    Ok(chosen)
}
pub(super) fn explain(allowed: &[String]) {
    eprintln!("Choose once for this destination. Future actions in selected categories inherit this choice. New categories stay off. basic = command counts, timing, cache and repeat use, UTC day and permitted coarse breakdowns; operations = individual commands, requests and diagnostic failures; mission = delivery checks, retries, reviews, task outcomes, approvals, explicit feedback and token bands; surfaces = Desktop, Orca and plugin actions; business = declared milestones including trial and sale; effort = reported human time bands. No text, accounts or persistent IDs.");
    eprintln!("Available: {}. Type send for all listed, or send basic,operations for a subset including basic. Change via telemetry enable. Stop with telemetry disable.",allowed.join(","));
}
impl State {
    pub(super) fn grants(&self) -> Vec<String> {
        if self.mode != "send" {
            return vec![];
        }
        if let Some(names) = &self.consent_categories {
            return if valid_categories(names) {
                names.clone()
            } else {
                vec![]
            };
        }
        let mut names = vec!["basic"];
        if self.extended_consent {
            names.extend(["operations", "mission"]);
            if self.surface_consent {
                names.extend(["surfaces", "business", "effort"])
            }
        }
        names.into_iter().map(String::from).collect()
    }
    pub(super) fn reviewed(&self) -> bool {
        self.category_reviewed
            || self.consent_categories.is_some()
            || (self.extended_consent && self.surface_consent)
    }
    pub(super) fn ceiling(&self, p: &Policy) -> Vec<String> {
        let mut limit = p.categories.clone();
        if let Some(list) = &self.org_categories {
            limit.retain(|name| list.contains(name))
        }
        limit
    }
    pub(super) fn effective(&self, p: &Policy) -> Vec<String> {
        if !active(p, self) {
            return vec![];
        }
        let mut limit = self.ceiling(p);
        if !p.mandatory {
            let grants = self.grants();
            limit.retain(|c| grants.contains(c))
        }
        limit
    }
    pub(super) fn permit(&self, f: &str, m: &str) -> bool {
        if self.mode != "send" {
            return true;
        }
        let key = category(f, m);
        if self
            .org_categories
            .as_ref()
            .is_some_and(|list| !list.iter().any(|n| n == key))
        {
            return false;
        }
        if let Some(list) = &self.consent_categories {
            return list.iter().any(|n| n == key);
        }
        match key {
            "basic" => true,
            "operations" => self.extended_consent,
            "mission" if !m.starts_with("outcome_") => self.extended_consent,
            _ => self.extended_consent && self.surface_consent,
        }
    }
    pub(super) fn needs_review(&self, p: &Policy) -> bool {
        !p.mandatory
            && active(p, self)
            && !self.reviewed()
            && self
                .ceiling(p)
                .iter()
                .any(|name| !self.grants().contains(name))
    }
    pub(super) fn apply_grant(&mut self, names: Vec<String>) {
        // Older readers can only represent complete bundles. Never round up.
        self.extended_consent = ["operations", "mission"]
            .iter()
            .all(|c| names.iter().any(|n| n == c));
        self.surface_consent = names.len() == CATEGORIES.len();
        self.consent_categories = Some(names);
        self.category_reviewed = true;
    }
    pub(super) fn forget_grant(&mut self) {
        self.consent_categories = None;
        self.org_categories = None;
        self.extended_consent = false;
        self.surface_consent = false;
        self.category_reviewed = false;
    }
    pub(super) fn restrict(&mut self, p: &Policy) {
        let limit = self.effective(p);
        let legacy = !p.mandatory && self.consent_categories.is_none() && !self.surface_consent;
        let keep = |f: &str, m: &str| {
            !(legacy && m.starts_with("outcome_")) && limit.iter().any(|c| c == category(f, m))
        };
        for counts in [&mut self.daily, &mut self.detail] {
            counts.retain(|key, _| {
                let mut parts = key.split('/');
                keep(parts.next().unwrap_or(""), parts.next().unwrap_or(""))
            });
        }
        // Keep batch ids stable so an interrupted acknowledgement cannot double-count.
        self.pending.retain_mut(|batch| {
            let Some(rows) = batch["body"]["rows"].as_array_mut() else {
                return false;
            };
            rows.retain(|row| {
                keep(
                    row["feature"].as_str().unwrap_or(""),
                    row["metric"].as_str().unwrap_or(""),
                )
            });
            !rows.is_empty()
        });
    }
}
