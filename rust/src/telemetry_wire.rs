//! Recheck the on-disk batch at the last trust boundary before sending it.
//! Mirror telemetry/worker.mjs groups(), including the one-breakdown rule.
use crate::telemetry::valid;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch<'a> {
    schema: u8,
    day: Option<u32>,
    batch: &'a str,
    rate: u16,
    detail_rate: u16,
    #[serde(borrow)]
    rows: Vec<Row<'a>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row<'a> {
    feature: &'a str,
    metric: &'a str,
    dimension: &'a str,
    value: &'a str,
    count: u32,
}

pub(crate) fn valid_batch(v: &Value, today: i64) -> bool {
    if !v
        .get("rows")
        .and_then(Value::as_array)
        .is_some_and(|rows| (1..=256).contains(&rows.len()))
    {
        return false;
    }
    let Ok(b) = Batch::deserialize(v) else {
        return false;
    };
    // Never forward an arbitrary integer as a date, even after a disk edit.
    let dated = match (b.schema, b.day) {
        (1, None) => v.get("day").is_none(),
        (2, Some(day)) => (0..=7).contains(&today.saturating_sub(i64::from(day))),
        _ => false,
    };
    if !dated
        || b.batch.len() != 32
        || !b
            .batch
            .bytes()
            .all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x))
        || !(1..=10000).contains(&b.rate)
        || b.detail_rate > 10000
    {
        return false;
    }
    let mut detail = None;
    let mut seen = BTreeSet::new();
    b.rows.iter().all(|r| {
        let allowed = matches!(
            (r.dimension, r.value),
            ("all", "all")
                | ("os", "macos" | "linux" | "windows" | "other")
                | (
                    "host",
                    "codex" | "claude" | "opencode" | "orca" | "cli" | "desktop" | "other"
                )
                | ("version", "0.2" | "other")
        );
        allowed
            && (!matches!(
                r.metric,
                "closures"
                    | "with_checks"
                    | "checks"
                    | "failed_checks"
                    | "recovered_commands"
                    | "reviews"
            ) || (r.feature == "delivery" && b.schema == 2))
            && (r.dimension == "all"
                || (b.detail_rate != 0
                    && !r.feature.starts_with("op_")
                    && !matches!(r.feature, "mission" | "quality" | "delivery")
                    && *detail.get_or_insert(r.dimension) == r.dimension))
            && (1..=1_000_000).contains(&r.count)
            && valid("features", r.feature)
            && valid("metrics", r.metric)
            && seen.insert((r.feature, r.metric, r.dimension, r.value))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({
            "schema":1, "rate":10000, "detail_rate":1000,
            "batch":"1234567890abcdef1234567890abcdef",
            "rows":[
                {"feature":"followup","metric":"attempts","dimension":"all","value":"all","count":2},
                {"feature":"followup","metric":"attempts","dimension":"host","value":"codex","count":2}
            ]
        })
    }

    #[test]
    fn delivery_signals_require_aggregate_v2_and_their_own_feature() {
        let mut b = fixture();
        b["rows"] = json!([{"feature":"delivery","metric":"closures","count":1,"dimension":"all","value":"all"}]);
        assert!(!valid_batch(&b, 100));
        b["schema"] = json!(2);
        b["day"] = json!(100);
        assert!(valid_batch(&b, 100));
        b["rows"][0]["feature"] = json!("task");
        assert!(!valid_batch(&b, 100));
        b["rows"][0]["feature"] = json!("delivery");
        b["rows"][0]["dimension"] = json!("host");
        b["rows"][0]["value"] = json!("cli");
        assert!(!valid_batch(&b, 100));
    }
    #[test]
    fn only_registered_fields_and_bounded_counts_leave_the_client() {
        assert!(valid_batch(&fixture(), 100));
        for (field, value) in [
            ("count", json!(0)),
            ("count", json!(-1)),
            ("count", json!(1000001)),
            ("count", json!(1.2)),
            ("count", json!("1")),
            ("metric", json!("unknown")),
            ("feature", json!("repository-name")),
            ("dimension", json!("ip")),
            ("value", json!("private-project")),
            ("comment", json!("private-text")),
        ] {
            let mut b = fixture();
            b["rows"][1][field] = value;
            assert!(!valid_batch(&b, 100), "{field}");
        }
        for (field, value) in [
            ("rate", json!(0)),
            ("detail_rate", json!(0)),
            ("rate", json!(10001)),
            ("detail_rate", json!(10001)),
            ("schema", json!(2)),
            ("rows", json!([])),
            ("batch", json!("private-id")),
            ("batch", json!("A".repeat(32))),
            ("unexpected", json!("private")),
        ] {
            let mut b = fixture();
            b[field] = value;
            assert!(!valid_batch(&b, 100), "{field}");
        }
    }

    #[test]
    fn date_requires_v2_and_the_seven_day_retry_window() {
        let mut b = fixture();
        b["day"] = json!(93);
        assert!(!valid_batch(&b, 100));
        b["schema"] = json!(2);
        assert!(valid_batch(&b, 100));
        assert!(valid_batch(&b, 93));
        assert!(!valid_batch(&b, 101));
        assert!(!valid_batch(&b, 92));
        for bad in [json!(93.5), json!("93"), json!(null), json!(-1)] {
            b["day"] = bad;
            assert!(!valid_batch(&b, 100));
        }
        b["schema"] = json!(1);
        b["day"] = json!(null);
        assert!(!valid_batch(&b, 100));
    }

    #[test]
    fn sensitive_feature_classes_have_no_breakdowns() {
        for f in ["mission", "quality", "op_archive_check"] {
            let mut b = fixture();
            b["rows"][0]["feature"] = json!(f);
            assert!(valid_batch(&b, 100));
            b["rows"][1]["feature"] = json!(f);
            assert!(!valid_batch(&b, 100));
        }
    }

    #[test]
    fn reject_multiple_dimensions_and_duplicate_counters() {
        let mut b = fixture();
        let duplicate = b["rows"][1].clone();
        b["rows"].as_array_mut().unwrap().push(duplicate);
        assert!(!valid_batch(&b, 100));
        b["rows"][2]["value"] = json!("other");
        assert!(valid_batch(&b, 100));
        b["rows"][2]["dimension"] = json!("version");
        assert!(!valid_batch(&b, 100));
        b["rows"] = json!([b["rows"][0], b["rows"][2]]);
        assert!(valid_batch(&b, 100));
        b["rows"][1]["dimension"] = json!("os");
        assert!(valid_batch(&b, 100));
        b["rows"][1]["value"] = json!("0.2");
        assert!(!valid_batch(&b, 100));
    }
}
