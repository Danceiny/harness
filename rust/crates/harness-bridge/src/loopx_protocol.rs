//! LoopX CLI argument builders and response parsers — no engineer state.
//!
//! Harness still owns binding files, task links, and journals; this module owns
//! the words spoken to the `loopx` process and how its JSON is read.

use serde_json::Value;

/// Priorities LoopX accepts on `todo add` (lowest first is not meaningful).
pub const PRIORITIES: &[&str] = &["P0", "P1", "P2", "P3", "P4"];

/// `shlex.quote`: what the shell reads back as one word.
pub fn shell_quote(part: &str) -> String {
    if part.is_empty() {
        return "''".to_string();
    }
    let safe = part.bytes().all(|b| {
        matches!(
            b,
            b'a'..=b'z'
                | b'A'..=b'Z'
                | b'0'..=b'9'
                | b'_'
                | b'@'
                | b'%'
                | b'+'
                | b'='
                | b':'
                | b','
                | b'.'
                | b'/'
                | b'-'
        )
    });
    if safe {
        return part.to_string();
    }
    format!("'{}'", part.replace('\'', "'\"'\"'"))
}

/// The command LoopX runs (without a shell) before it lets the todo complete.
///
/// `program` is the absolute harness binary; `project_root` and `task_id` are
/// what `-C` / `--task` pass through.
pub fn validation_command(program: &str, project_root: &str, task_id: &str) -> String {
    [
        program,
        "-C",
        project_root,
        "dod",
        "check",
        "--task",
        task_id,
    ]
    .iter()
    .map(|part| shell_quote(part))
    .collect::<Vec<_>>()
    .join(" ")
}

/// ``git:github.com/owner/repo`` from a remote URL, or empty when unreadable.
pub fn repository_identity_from_url(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() {
        return String::new();
    }
    // Strip a leading scheme (`git@`, `ssh://`, `https://`, …) down to host/path.
    let rest = if let Some(at) = url.find("://") {
        let after = &url[at + 3..];
        // Drop userinfo (`git@` already handled below; `user:pass@host`).
        match after.find('@') {
            Some(user_end) if !after[..user_end].contains('/') => &after[user_end + 1..],
            _ => after,
        }
    } else if let Some(at) = url.find('@') {
        // `git@host:path`
        &url[at + 1..]
    } else {
        url
    };
    let (host, path) = if let Some((host, path)) = rest.split_once(':') {
        // SCP-like `host:path` — but not `host:22/path` with a numeric port only.
        if path.starts_with('/') || !path.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            (host, path)
        } else if let Some((port_host, path)) = rest.split_once('/') {
            // `host:22/owner/repo`
            let host = port_host
                .rsplit_once(':')
                .map(|(h, _)| h)
                .unwrap_or(port_host);
            (host, path)
        } else {
            return String::new();
        }
    } else if let Some((host, path)) = rest.split_once('/') {
        (host, path)
    } else {
        return String::new();
    };
    let path = path.trim_start_matches('/').trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || path.is_empty() {
        return String::new();
    }
    format!("git:{host}/{path}")
}

/// Clamp a priority string to a LoopX-known level (default `P1`).
pub fn normalize_priority(priority: &str) -> &str {
    if PRIORITIES.contains(&priority) {
        priority
    } else {
        "P1"
    }
}

/// Args for `loopx todo … add` (without registry / format flags).
pub fn todo_add_args(
    goal_id: &str,
    text: &str,
    priority: &str,
    validation_command: &str,
    repository_identity: &str,
) -> Vec<String> {
    let mut args = vec![
        "todo".to_string(),
        "--goal-id".to_string(),
        goal_id.to_string(),
        "--role".to_string(),
        "agent".to_string(),
        "--text".to_string(),
        text.to_string(),
        "--priority".to_string(),
        normalize_priority(priority).to_string(),
        "--validation-command".to_string(),
        validation_command.to_string(),
    ];
    if !repository_identity.is_empty() {
        args.push("--task-repository".to_string());
        args.push(repository_identity.to_string());
    }
    args.push("add".to_string());
    args
}

/// Args for the read-only exact read, `loopx todo --goal-id <goal> --todo-id <id> list`.
///
/// LoopX has no `todo show`. `list` with a `--todo-id` answers with that one todo, whatever its
/// status, archived ones included.
pub fn todo_read_args(goal_id: &str, todo_id: &str) -> Vec<String> {
    vec![
        "todo".to_string(),
        "--goal-id".to_string(),
        goal_id.to_string(),
        "--todo-id".to_string(),
        todo_id.to_string(),
        "list".to_string(),
    ]
}

/// `todo_id` from a successful `todo add` envelope.
pub fn todo_id_from_response(data: &Value) -> String {
    match data.get("todo_id") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

/// The status of `todo_id` in the answer to [`todo_read_args`]; `None` when the answer does not
/// hold that todo with a status (LoopX answers `ok` with `matched: false` for an unknown id).
pub fn status_from_response(data: &Value, todo_id: &str) -> Option<String> {
    let todo = data.get("todo")?;
    if todo.get("todo_id").and_then(Value::as_str) != Some(todo_id) {
        return None;
    }
    todo.get("status")
        .and_then(Value::as_str)
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shell_quote_leaves_safe_words_alone() {
        assert_eq!(shell_quote("harness"), "harness");
        assert_eq!(shell_quote("/tmp/a-b"), "/tmp/a-b");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("a'b"), "'a'\"'\"'b'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn validation_command_quotes_the_root() {
        let cmd = validation_command("/usr/bin/harness", "/tmp/my project", "T-1");
        assert!(cmd.contains("'/tmp/my project'"), "{cmd}");
        assert!(cmd.contains("dod check --task T-1"), "{cmd}");
    }

    #[test]
    fn repository_identity_reads_common_remotes() {
        assert_eq!(
            repository_identity_from_url("git@github.com:acme/shop.git"),
            "git:github.com/acme/shop"
        );
        assert_eq!(
            repository_identity_from_url("https://github.com/acme/shop.git"),
            "git:github.com/acme/shop"
        );
        assert_eq!(
            repository_identity_from_url("https://user:token@github.com/acme/shop.git"),
            "git:github.com/acme/shop"
        );
        assert_eq!(repository_identity_from_url(""), "");
        assert_eq!(repository_identity_from_url("not-a-url"), "");
    }

    #[test]
    fn todo_add_args_carry_validation_and_optional_repo() {
        let args = todo_add_args("G-1", "do it", "P0", "harness dod check", "git:h/r");
        assert_eq!(args[0], "todo");
        assert!(args.contains(&"--validation-command".into()));
        assert!(args.contains(&"harness dod check".into()));
        assert!(args.contains(&"--task-repository".into()));
        assert!(args.contains(&"git:h/r".into()));
        assert_eq!(args.last().map(String::as_str), Some("add"));
        let no_repo = todo_add_args("G-1", "do it", "Px", "cmd", "");
        assert!(!no_repo.iter().any(|a| a == "--task-repository"));
        assert!(no_repo.contains(&"P1".into()));
    }

    #[test]
    fn response_parsers_read_todo_id_and_status() {
        assert_eq!(
            todo_id_from_response(&json!({"todo_id": "todo_1"})),
            "todo_1"
        );
        assert_eq!(todo_id_from_response(&json!({"todo_id": 9})), "9");
        // The shape LoopX 2.3.0 and 2.4.5 answer an exact read with, cut to what is read here.
        let found = json!({"ok": true, "command": "list", "status_filter": null, "matched": true,
            "todo": {"todo_id": "todo_1", "status": "done", "archive_state": "archive"}});
        assert_eq!(
            status_from_response(&found, "todo_1").as_deref(),
            Some("done")
        );
        assert_eq!(status_from_response(&found, "todo_2"), None);
        let unknown = json!({"ok": true, "command": "list", "matched": false, "todo_count": 0});
        assert_eq!(status_from_response(&unknown, "todo_1"), None);
    }

    /// The `loopx todo` commands the bridge may use, each with the options it takes there: copied
    /// from `loopx todo --help` and `loopx todo <command> --help`, and only what 2.3.0, 2.4.0 and
    /// 2.4.5 all have. Add a line here only after reading it in the real tool's help.
    const LOOPX_TODO: &[(&str, &[&str])] = &[
        (
            "add",
            &[
                "--goal-id",
                "--role",
                "--text",
                "--priority",
                "--validation-command",
                "--task-repository",
            ],
        ),
        ("list", &["--goal-id", "--todo-id"]),
    ];

    #[test]
    fn the_arguments_are_commands_loopx_really_has() {
        for args in [
            todo_add_args("G-1", "do it", "P0", "harness dod check", "git:h/r"),
            todo_read_args("G-1", "todo_1"),
        ] {
            assert_eq!(args[0], "todo");
            let command = args.last().unwrap();
            let (_, options) = LOOPX_TODO
                .iter()
                .find(|(name, _)| name == command)
                .unwrap_or_else(|| panic!("loopx has no `todo {command}`"));
            // Between the two words: `--option value` pairs.
            let pairs = &args[1..args.len() - 1];
            assert_eq!(pairs.len() % 2, 0, "{args:?}");
            for pair in pairs.chunks(2) {
                assert!(
                    options.contains(&pair[0].as_str()),
                    "`loopx todo {command}` takes no {}",
                    pair[0]
                );
            }
        }
    }

    #[test]
    fn the_read_names_the_goal_and_the_todo() {
        assert_eq!(
            todo_read_args("G-1", "todo_1"),
            ["todo", "--goal-id", "G-1", "--todo-id", "todo_1", "list"]
        );
    }
}
