use super::{policy_blocks, util, wait_outcomes};
use serde_json::json;

fn at(seconds: i64) -> util::Moment {
    util::parse_iso("2027-01-01T00:00:00Z").unwrap() + chrono::Duration::seconds(seconds)
}

#[test]
fn stops_compare_adjacent_times_within_one_session_and_rule() {
    let stop = |session: &str, rule: &str, seconds| {
        let ts = util::iso(at(seconds));
        json!({"kind":"auth.deny","session":session,"rule":rule,"ts":ts})
    };
    let mut events = [
        stop("a", "x", 70),
        stop("a", "y", 5),
        stop("a", "x", 0),
        stop("a", "x", 131),
        stop("a", "x", 10),
        stop("a", "y", 5),
        stop("b", "x", 10),
        stop("b", "y", 10),
        stop("-", "x", 10),
        stop("?", "x", 10),
        stop("a", " ", 11),
        stop("a", "unknown", 11),
        json!({"kind":"auth.deny","ts":util::iso(at(10))}),
        stop("b", "x", 132),
        json!({"kind":"auth.deny","ts":"bad"}),
        json!({"kind":"auth.denied","ts":util::iso(at(10))}),
    ];
    let (blocks, _, repeats) = policy_blocks(&events, at(131));
    assert_eq!(blocks["events"], 13);
    assert_eq!(
        repeats,
        json!({"sessions":2,"repeated_sessions":1,"repeat_events":4,
            "within_10s":2,"within_60s":3,"ungrouped":5})
    );
    events.reverse();
    assert_eq!(policy_blocks(&events, at(131)).2, repeats);
}

#[test]
fn waits_use_the_final_outcome_only_and_require_explicit_no() {
    let mut rows = [
        json!({"state":"used","via":"tty","prior_denial":{"state":"denied","via":"chat"}}),
        json!({"state":"expired","via":"chat"}),
        json!({"state":"withdrawn","via":"asker","by":"owner"}),
        json!({"state":"expired"}),
        json!({"state":"denied","via":"tty","implicit_denial":false}),
        json!({"state":"pending"}),
        json!({"state":"approved","via":"chat"}),
        json!({"state":"expired","by":"owner"}),
        json!({"state":"denied","via":"tty"}),
        json!({"state":"denied","via":"tty","implicit_denial":true}),
        json!({"state":"denied","via":"chat"}),
    ];
    for row in &mut rows {
        row["created"] = json!(util::iso(at(0)));
        row["overtime"] = json!(util::iso(at(5)));
        if row["state"] != "pending" {
            row["decided"] = json!(util::iso(at(10)));
        }
    }
    rows[0]["prior_denial"]["decided"] = json!(util::iso(at(7)));
    rows[6]["decided"] = json!(util::iso(at(5)));
    rows[10]["decided"] = json!(util::iso(at(4)));
    let (_, waits, outcomes) = wait_outcomes(&rows, at(10));
    assert_eq!(
        waits,
        json!({"requests":10,"approved_later":2,"used_after_approval":1,
            "ambiguous_order":1,"invalid_timing":1})
    );
    assert_eq!(
        outcomes,
        json!({"approved_later":2,"withdrawn":1,"expired_without_answer":1,
            "explicit_denial":1,"pending":1,"ambiguous_order":1,"other":3})
    );
}
