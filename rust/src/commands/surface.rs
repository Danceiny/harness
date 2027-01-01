//! The CLI is the only writer. No URLs, identifiers, user text or caller-supplied counts.
use crate::{telemetry, util::Result};

pub(super) fn record(action: &str, result: &str) -> Result<i32> {
    let feature = format!("ui_{action}");
    if !telemetry::valid("features", &feature) || !matches!(result, "success" | "failure") {
        crate::bail!("Unknown panel action or result.");
    }
    // A disabled policy, unavailable file or busy writer must not break the user's action.
    let _ = telemetry::capture(&feature, &[("attempts", 1), (result, 1)]);
    Ok(0)
}
