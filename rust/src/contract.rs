//! The project contract an engineer accepted, and what counts as loosening it.
//!
//! Wave 1 of the port carries only what [`crate::paths`] needs to name a project whose file is broken;
//! the rest of `contract.py` (accepting, comparing, disputing a contract) is ported with the
//! authorization kernel.
use serde_json::Value;

use crate::paths::Project;
use crate::util;

/// The contract this engineer last accepted for the project's checkout, when the record is a sound one.
pub fn stored(project: &Project) -> Option<Value> {
    let data = util::read_json(&crate::paths::contract_file(&project.root)).ok()??;
    let sound = data.get("contract").map(Value::is_object).unwrap_or(false);
    if sound {
        Some(data)
    } else {
        None
    }
}

/// The project id the accepted contract was stored under.
pub fn remembered_id(project: &Project) -> String {
    let value = stored(project).and_then(|data| data.get("id").cloned());
    match value {
        Some(Value::String(text)) => text,
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}
