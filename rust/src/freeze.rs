//! Change freezes: a window of time, in a stated time zone, during which standing grants do not
//! count and a matching action is asked about again or forbidden outright.
//!
//! A project declares its windows in `.harness/project.toml`:
//!
//! ```toml
//! [[freeze]]
//! from = "2026-12-24T00:00:00+08:00"      # ISO 8601; an offset, `Z` or `timezone` says which zone
//! until = "2026-12-26T00:00:00+08:00"
//! reason = "Year-end release freeze"
//! mode = "ask"                             # "ask" (default) or "deny"
//! scenarios = ["shared-change"]            # optional: absent means every scenario
//! targets = ["pull-request-merge:*"]       # optional: globs over the scope; absent means every target
//! ```
//!
//! A window only ever tightens: during it a standing grant is kept and not honoured, so when the
//! window ends the grant works again without being earned anew. The project contract treats
//! removing, shortening or loosening a window as a weakening ([`crate::contract`]).
use serde_json::Value;

use crate::auth::{ASK, DENY};
use crate::util::{self, HarnessError, Moment};

/// One freeze window, parsed. `from <= now < until`: the start is inside the window, the end is
/// the first moment after it, so the grant works again the second the window closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub from: Moment,
    pub until: Moment,
    pub from_text: String,
    pub until_text: String,
    pub reason: String,
    /// `ask` or `deny`.
    pub mode: String,
    pub scenarios: Vec<String>,
    pub targets: Vec<String>,
    /// Position in the file's list, for messages.
    pub index: usize,
}

impl Window {
    pub fn denies(&self) -> bool {
        self.mode == DENY
    }

    /// Whether the window names this question: its scenario and its scope both have to match when
    /// they are declared.
    pub fn covers(&self, scenario: &str, scope: &str) -> bool {
        if !self.scenarios.is_empty() && !self.scenarios.iter().any(|name| name == scenario) {
            return false;
        }
        if self.targets.is_empty() {
            return true;
        }
        let label = scope.split('#').next().unwrap_or(scope);
        self.targets
            .iter()
            .any(|pattern| target_matches(pattern, scope) || target_matches(pattern, label))
    }

    /// Whether the window is in force at `now`.
    pub fn active_at(&self, now: Moment) -> bool {
        self.from <= now && now < self.until
    }

    /// `Change freeze until 2026-12-26T00:00:00Z (2026-12-26 08:00 +08) — Year-end release freeze`
    pub fn sentence(&self) -> String {
        format!(
            "Change freeze until {} ({}) — {}",
            util::iso(self.until),
            util::local_stamp(self.until),
            if self.reason.is_empty() {
                "change freeze"
            } else {
                &self.reason
            }
        )
    }

    /// The JSON kept on a request filed during this window, so the human's answer can tell it is
    /// an emergency exception and say why.
    pub fn marker(&self) -> Value {
        util::object(vec![
            ("from", Value::String(util::iso(self.from))),
            ("until", Value::String(util::iso(self.until))),
            ("reason", Value::String(self.reason.clone())),
            ("mode", Value::String(self.mode.clone())),
            ("sentence", Value::String(self.sentence())),
        ])
    }
}

/// A target glob over a scope (`pull-request-merge:acme/shop#abc`): `*` matches anything, `/` included.
fn target_matches(pattern: &str, scope: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    let mut out = String::from("^");
    for c in pattern.chars() {
        match c {
            '*' => out.push_str(".*"),
            '?' => out.push('.'),
            other => out.push_str(&regex::escape(&other.to_string())),
        }
    }
    out.push('$');
    regex::Regex::new(&out)
        .map(|regex| regex.is_match(scope))
        .unwrap_or(false)
}

/// Parse the `[[freeze]]` entries of a contract's terms. A malformed entry is reported and ignored,
/// the way a malformed project rule is: a broken file changes nothing until it is repaired.
pub fn windows(terms: &Value, problems: &mut Vec<String>) -> Vec<Window> {
    let Some(entries) = terms.get("freeze").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        match parse_one(entry, index) {
            Ok(window) => out.push(window),
            Err(why) => problems.push(format!(
                "project.toml freeze #{}: {}; ignored",
                index + 1,
                why
            )),
        }
    }
    out
}

fn parse_one(entry: &Value, index: usize) -> std::result::Result<Window, String> {
    let Some(map) = entry.as_object() else {
        return Err("not a table".to_string());
    };
    let text = |key: &str| -> String {
        map.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let list = |key: &str| -> Vec<String> {
        map.get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|item| item.trim().to_string())
                    .filter(|item| !item.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    let from_text = text("from");
    let until_text = text("until");
    if from_text.is_empty() || until_text.is_empty() {
        return Err("needs both `from` and `until`".to_string());
    }
    let timezone = text("timezone");
    let from = parse_time(&from_text, &timezone)?;
    let until = parse_time(&until_text, &timezone)?;
    if until <= from {
        return Err(format!(
            "`until` ({until_text}) is not after `from` ({from_text})"
        ));
    }
    let mode = text("mode").to_lowercase();
    let mode = if mode.is_empty() {
        ASK.to_string()
    } else if mode == ASK || mode == DENY {
        mode
    } else {
        return Err(format!(
            "mode must be \"ask\" or \"deny\", not {:?}",
            text("mode")
        ));
    };
    let reason = {
        let reason = text("reason");
        if reason.is_empty() {
            "change freeze".to_string()
        } else {
            reason
        }
    };
    Ok(Window {
        from,
        until,
        from_text,
        until_text,
        reason,
        mode,
        scenarios: list("scenarios"),
        targets: list("targets"),
        index,
    })
}

/// A window's time: an ISO 8601 instant with an offset or `Z`; a wall-clock reading uses the
/// window's `timezone` (`+08:00`, `-05:00`, `UTC`) when given, else this machine's zone.
fn parse_time(text: &str, timezone: &str) -> std::result::Result<Moment, String> {
    let has_offset = text.contains('Z')
        || text.contains('z')
        || text
            .split_once(['T', 't', ' '])
            .map(|(_, clock)| clock.contains('+') || clock.contains('-'))
            .unwrap_or(false);
    if has_offset || timezone.is_empty() {
        return util::parse_iso(text).map_err(|error: HarnessError| error.message);
    }
    let offset = match timezone.to_uppercase().as_str() {
        "UTC" | "GMT" | "Z" => "+00:00".to_string(),
        other => other.to_string(),
    };
    let zone: i32 = {
        let (sign, digits) = if let Some(rest) = offset.strip_prefix('-') {
            (-1, rest)
        } else if let Some(rest) = offset.strip_prefix('+') {
            (1, rest)
        } else {
            return Err(format!(
                "timezone must look like +08:00 or UTC, not {timezone:?}"
            ));
        };
        let digits: String = digits.chars().filter(|c| *c != ':').collect();
        if digits.len() != 4 || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!(
                "timezone must look like +08:00 or UTC, not {timezone:?}"
            ));
        }
        let hours: i32 = digits[..2]
            .parse()
            .map_err(|_| "bad timezone".to_string())?;
        let minutes: i32 = digits[2..]
            .parse()
            .map_err(|_| "bad timezone".to_string())?;
        if hours > 23 || minutes > 59 {
            return Err(format!(
                "timezone must look like +08:00 or UTC, not {timezone:?}"
            ));
        }
        sign * (hours * 3600 + minutes * 60)
    };
    let naive = text.replace(' ', "T");
    let naive = if naive.contains('T') || naive.contains('t') {
        naive
    } else {
        format!("{naive}T00:00:00")
    };
    util::parse_iso(&format!("{naive}{}", format_offset(zone)))
        .map_err(|error: HarnessError| error.message)
}

fn format_offset(seconds: i32) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let seconds = seconds.abs();
    format!("{}{:02}:{:02}", sign, seconds / 3600, (seconds % 3600) / 60)
}

/// The windows in force at `now` that cover this question: the strictest one (`deny` beats `ask`,
/// and among equals the one that ends last, so the message names the longest wait).
pub fn active<'a>(
    windows: &'a [Window],
    now: Moment,
    scenario: &str,
    scope: &str,
) -> Option<&'a Window> {
    let mut found: Vec<&Window> = windows
        .iter()
        .filter(|window| window.active_at(now) && window.covers(scenario, scope))
        .collect();
    found.sort_by_key(|window| (!window.denies(), std::cmp::Reverse(window.until)));
    found.into_iter().next()
}

/// The active windows, for `harness auth policy`.
pub fn active_any<'a>(windows: &'a [Window], now: Moment) -> Vec<&'a Window> {
    windows
        .iter()
        .filter(|window| window.active_at(now))
        .collect()
}

/// Parse a list of windows from contract terms, for a caller that only wants them.
pub fn from_terms(terms: &Value) -> Vec<Window> {
    let mut problems = Vec::new();
    windows(terms, &mut problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Env;
    use serde_json::json;

    fn terms(entries: Value) -> Value {
        json!({ "freeze": entries })
    }

    fn parsed(entries: Value) -> (Vec<Window>, Vec<String>) {
        let mut problems = Vec::new();
        let windows = windows(&terms(entries), &mut problems);
        (windows, problems)
    }

    #[test]
    fn a_window_parses_from_iso_and_names_its_mode_and_reason() {
        let (windows, problems) = parsed(json!([{
            "from": "2026-12-24T00:00:00+08:00",
            "until": "2026-12-26T00:00:00+08:00",
            "mode": "deny",
            "reason": "Year-end release freeze",
            "scenarios": ["shared-change"],
            "targets": ["pull-request-merge:*"]
        }]));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(windows.len(), 1);
        let window = &windows[0];
        assert_eq!(util::iso(window.from), "2026-12-23T16:00:00Z");
        assert_eq!(util::iso(window.until), "2026-12-25T16:00:00Z");
        assert!(window.denies());
        assert_eq!(window.reason, "Year-end release freeze");
        assert!(window.covers("shared-change", "pull-request-merge:acme/shop#abc"));
        assert!(!window.covers("shared-change", "protected-push:acme/shop:main"));
        assert!(!window.covers("external-message", "email:ops@example.com"));
        assert!(window.sentence().contains("2026-12-25T16:00:00Z"));
        assert!(window.sentence().contains("Year-end release freeze"));
    }

    #[test]
    fn a_wall_clock_reading_uses_the_declared_timezone() {
        let (windows, problems) = parsed(json!([{
            "from": "2026-12-24T00:00:00",
            "until": "2026-12-25T00:00:00",
            "timezone": "+08:00",
            "reason": "Freeze"
        }]));
        assert!(problems.is_empty(), "{problems:?}");
        let window = &windows[0];
        assert_eq!(util::iso(window.from), "2026-12-23T16:00:00Z");
        assert_eq!(util::iso(window.until), "2026-12-24T16:00:00Z");
        assert_eq!(window.mode, ASK, "ask is the default");
        let (west, _) = parsed(json!([{
            "from": "2026-12-24",
            "until": "2026-12-25",
            "timezone": "-05:00"
        }]));
        assert_eq!(util::iso(west[0].from), "2026-12-24T05:00:00Z");
    }

    #[test]
    fn a_malformed_window_is_reported_and_ignored() {
        let (windows, problems) = parsed(json!([
            {"from": "2026-12-24T00:00:00Z"},
            {"from": "2026-12-26T00:00:00Z", "until": "2026-12-24T00:00:00Z"},
            {"from": "2026-12-24T00:00:00Z", "until": "2026-12-25T00:00:00Z", "mode": "allow"},
            "not a table"
        ]));
        assert!(windows.is_empty());
        assert_eq!(problems.len(), 4, "{problems:?}");
    }

    #[test]
    fn a_window_starts_inclusively_and_ends_exclusively_on_a_fixed_clock() {
        let (windows, _) = parsed(json!([{
            "from": "2026-12-24T00:00:00+08:00",
            "until": "2026-12-26T00:00:00+08:00",
            "reason": "Freeze"
        }]));
        let mut env = Env::set(&[("HARNESS_NOW", "2026-12-23T15:59:59Z")]);
        assert!(
            active(&windows, util::now(), "shared-change", "x").is_none(),
            "one second before the start"
        );
        env.set_more("HARNESS_NOW", "2026-12-23T16:00:00Z");
        assert!(
            active(&windows, util::now(), "shared-change", "x").is_some(),
            "at the start, in +08:00"
        );
        env.set_more("HARNESS_NOW", "2026-12-25T15:59:59Z");
        assert!(
            active(&windows, util::now(), "shared-change", "x").is_some(),
            "one second before the end"
        );
        env.set_more("HARNESS_NOW", "2026-12-25T16:00:00Z");
        assert!(
            active(&windows, util::now(), "shared-change", "x").is_none(),
            "at the end, in +08:00"
        );
    }

    #[test]
    fn a_cross_timezone_boundary_uses_the_windows_own_zone() {
        // 2026-12-24 23:30 in +08:00 is 15:30Z: inside. 2026-12-24 08:00 in -05:00 is 13:00Z: inside.
        let (east, _) = parsed(json!([{
            "from": "2026-12-24T22:00:00+08:00",
            "until": "2026-12-25T02:00:00+08:00",
            "reason": "East"
        }]));
        let (west, _) = parsed(json!([{
            "from": "2026-12-24T22:00:00-05:00",
            "until": "2026-12-25T02:00:00-05:00",
            "reason": "West"
        }]));
        let mut env = Env::set(&[("HARNESS_NOW", "2026-12-24T15:30:00Z")]);
        assert!(active(&east, util::now(), "shared-change", "x").is_some());
        assert!(active(&west, util::now(), "shared-change", "x").is_none());
        env.set_more("HARNESS_NOW", "2026-12-25T05:30:00Z");
        assert!(active(&east, util::now(), "shared-change", "x").is_none());
        assert!(active(&west, util::now(), "shared-change", "x").is_some());
    }

    #[test]
    fn deny_wins_over_ask_and_the_later_end_names_the_wait() {
        let (windows, _) = parsed(json!([
            {"from": "2026-12-24T00:00:00Z", "until": "2026-12-26T00:00:00Z", "mode": "ask", "reason": "Long"},
            {"from": "2026-12-24T12:00:00Z", "until": "2026-12-25T00:00:00Z", "mode": "deny", "reason": "Strict"}
        ]));
        let _env = Env::set(&[("HARNESS_NOW", "2026-12-24T13:00:00Z")]);
        let found = active(&windows, util::now(), "shared-change", "x").unwrap();
        assert_eq!(found.reason, "Strict");
        assert!(found.denies());
    }
}
