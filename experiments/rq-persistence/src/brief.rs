fn pending_approvals(project: &Project, limit: usize) -> Result<Option<String>> {
    let pending = auth::pending(Some(project))?;
    if pending.is_empty() {
        return Ok(None);
    }
    let prefix = "approvals pending: ";
    let details = pending
        .iter()
        .map(|r| {
            let id = r["id"].as_str().unwrap_or_default();
            let scenario = r["scenario"].as_str().unwrap_or_default();
            format!("{id} ({scenario})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    if prefix.len() + details.chars().count() <= limit {
        return Ok(Some(format!("{prefix}{details}")));
    }

    // Drop scenario descriptions before dropping any IDs.
    let mut line = prefix.to_string();
    let mut used = prefix.len();
    for (i, request) in pending.iter().enumerate() {
        let id = request["id"].as_str().unwrap_or_default();
        let separator = if i == 0 { "" } else { ", " };
        used += separator.len() + id.chars().count();
        if i > 0 && used > limit {
            line.push_str(&format!(
                " (+{} more, check `harness auth list`)",
                pending.len() - i
            ));
            // A pointer can cost more space than the remaining IDs themselves.
            let compact = pending
                .iter()
                .map(|request| request["id"].as_str().unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" ");
            if prefix.len() + compact.chars().count() <= line.chars().count() {
                return Ok(Some(format!("{prefix}{compact}")));
            }
            break;
        }
        line.push_str(separator);
        line.push_str(id);
    }
    Ok(Some(line))
}
