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

pub(crate) fn valid_batch(v: &Value) -> bool {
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
    if b.schema != 1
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
            && (r.dimension == "all"
                || (b.detail_rate != 0 && *detail.get_or_insert(r.dimension) == r.dimension))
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
    fn only_registered_fields_and_bounded_counts_leave_the_client() {
        assert!(valid_batch(&fixture()));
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
            assert!(!valid_batch(&b), "{field}");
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
            assert!(!valid_batch(&b), "{field}");
        }
    }

    #[test]
    fn reject_multiple_dimensions_and_duplicate_counters() {
        let mut b = fixture();
        let duplicate = b["rows"][1].clone();
        b["rows"].as_array_mut().unwrap().push(duplicate);
        assert!(!valid_batch(&b));
        b["rows"][2]["value"] = json!("other");
        assert!(valid_batch(&b));
        b["rows"][2]["dimension"] = json!("version");
        assert!(!valid_batch(&b));
        b["rows"] = json!([b["rows"][0], b["rows"][2]]);
        assert!(valid_batch(&b));
        b["rows"][1]["dimension"] = json!("os");
        assert!(valid_batch(&b));
        b["rows"][1]["value"] = json!("0.2");
        assert!(!valid_batch(&b));
    }
}
