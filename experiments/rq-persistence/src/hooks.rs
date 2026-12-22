fn format_answer_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_string(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => {
                    let trimmed = text.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_string())
                }
                other => {
                    let text = other.to_string();
                    (!text.is_empty()).then_some(text)
                }
            })
            .collect::<Vec<_>>()
            .join(", "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Extract the human's answer(s) from an `AskUserQuestion` / `AskQuestion` PostToolUse payload.
fn extract_ask_user_answers(payload: &Value) -> Option<String> {
    let raw_response = payload
        .get("tool_response")
        .or_else(|| payload.get("tool_output"))?;
    let parsed_string;
    let response = match raw_response {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Ok(value @ Value::Object(_)) = serde_json::from_str::<Value>(trimmed) {
                parsed_string = value;
                &parsed_string
            } else {
                return Some(trimmed.to_string());
            }
        }
        other => other,
    };
    let answers = response.get("answers").and_then(Value::as_object)?;
    if answers.is_empty() {
        return None;
    }
    let mut ordered: Vec<(String, String)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    if let Some(questions) = payload
        .pointer("/tool_input/questions")
        .and_then(Value::as_array)
    {
        for question in questions {
            let q_text = question
                .get("question")
                .or_else(|| question.get("prompt"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let q_id = question
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let matched = if !q_text.is_empty() && answers.contains_key(q_text) {
                Some(q_text.to_string())
            } else if !q_id.is_empty() && answers.contains_key(q_id) {
                Some(q_id.to_string())
            } else {
                None
            };
            if let Some(key) = matched {
                if seen.insert(key.clone()) {
                    let label = if !q_text.is_empty() {
                        q_text.to_string()
                    } else {
                        key.clone()
                    };
                    ordered.push((key, label));
                }
            }
        }
    }
    let mut remaining: Vec<String> = answers
        .keys()
        .filter(|key| !seen.contains(*key))
        .cloned()
        .collect();
    remaining.sort();
    for key in remaining {
        ordered.push((key.clone(), key));
    }
    let mut lines = Vec::new();
    for (key, label) in ordered {
        let answer = format_answer_value(&answers[&key]);
        if answer.is_empty() {
            continue;
        }
        if label.is_empty() {
            lines.push(answer);
        } else {
            lines.push(format!("{}: {}", label, answer));
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}
