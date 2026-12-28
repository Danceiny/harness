//! Local Orca chats only. Do not write to a terminal or answer an approval prompt.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, String>;

fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    path.is_absolute()
        && path.metadata().is_ok_and(|m| {
            #[cfg(unix)]
            if m.permissions().mode() & 0o111 == 0 {
                return false;
            }
            m.is_file()
        })
}

fn cli() -> Result<PathBuf> {
    let bundle = "Applications/Orca.app/Contents/Resources/bin/orca";
    let mut candidates = vec![
        Path::new("/").join(bundle),
        PathBuf::from("/usr/local/bin/orca"),
        PathBuf::from("/opt/homebrew/bin/orca"),
    ];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        candidates.extend([home.join(bundle), home.join(".local/bin/orca")]);
    }
    if let Some(paths) = std::env::var_os("PATH") {
        candidates.extend(
            std::env::split_paths(&paths)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("orca")),
        );
    }
    candidates
        .into_iter()
        .find(|p| executable(p))
        .ok_or_else(|| "missing".into())
}

fn call(bin: &Path, args: &[&str]) -> Result<Value> {
    let mut command = vec!["agent"];
    command.extend_from_slice(args);
    command.extend(["--environment", "local", "--json"]);
    let out = super::harness::local_json(bin, &command).map_err(|_| "unavailable")?;
    if out["ok"] != true || !out["result"].is_object() {
        return Err("unavailable".into());
    }
    Ok(out["result"].clone())
}

fn sessions(result: &Value, root: &str) -> Result<Vec<Value>> {
    let mut chats = vec![];
    for a in result["agents"].as_array().ok_or("unavailable")? {
        if a["kind"] != "chat" {
            continue;
        }
        let (Some(id), Some(tree)) = (a["orcaSessionId"].as_str(), a["worktreeId"].as_str()) else {
            continue;
        };
        let id = id.strip_prefix("orca_session_id:").unwrap_or(id);
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            continue;
        }
        let matched = tree
            .split_once("::")
            .is_some_and(|(_, p)| Path::new(p).is_absolute() && Path::new(p) == Path::new(root));
        chats.push(
            json!({"id":id,"tree":tree,"matched":matched,"title":a["title"],
            "workspace":a["workspace"],"repo":a["repo"],"agent":a["agent"],"state":a["state"]}),
        );
    }
    chats.sort_by_key(|x| x["matched"] != true);
    Ok(chats)
}

pub fn list(root: &str) -> Result<Value> {
    let result = call(&cli()?, &["list"])?;
    Ok(json!({"chats":sessions(&result,root)?,"truncated":result["truncated"]==true}))
}

fn check_session(
    bin: &Path,
    session: &str,
    tree: &str,
    direct_root: Option<&str>,
) -> Result<String> {
    let result = call(bin, &["list"])?;
    let available = sessions(&result, direct_root.unwrap_or_default())?;
    // A shortcut is valid only while the exact same chat is still the sole match.
    if direct_root.is_some() {
        let mut same = available.iter().filter(|c| c["matched"] == true);
        if result["truncated"] == true
            || !same
                .next()
                .is_some_and(|c| c["id"] == session && c["tree"] == tree)
            || same.next().is_some()
        {
            return Err("changed".into());
        }
    }
    if !available
        .iter()
        .any(|c| c["id"] == session && c["tree"] == tree)
    {
        return Err("changed".into());
    }
    Ok(format!("orca_session_id:{session}"))
}

fn messages(result: &Value, address: &str) -> Result<Value> {
    let id = result["orcaSessionId"].as_str().ok_or("changed")?;
    if result["kind"] != "chat"
        || (id != address && Some(id) != address.strip_prefix("orca_session_id:"))
    {
        return Err("changed".into());
    }
    let history = result["entries"].as_array().ok_or("unavailable")?;
    // Only activity after the newest visible message belongs next to it. Do not
    // forward tool arguments, output, or a stale assistant answer as a new one.
    let mut tools = 0;
    let mut running = 0;
    for entry in history.iter().rev() {
        if entry["kind"] == "message"
            && (entry["role"] == "user" || entry["role"] == "assistant")
            && entry["text"].as_str().is_some_and(|s| !s.trim().is_empty())
        {
            break;
        }
        if entry["kind"] == "tool" {
            tools += 1;
            if entry["state"] == "running" {
                running += 1;
            }
        }
    }
    let mut entries: Vec<_> = history.iter()
        .rev()
        .filter(|e| e["kind"] == "message" && (e["role"] == "assistant" || e["role"] == "user"))
        .filter_map(|e| Some(json!({"role":e["role"],"text":e["text"].as_str().filter(|s|!s.trim().is_empty())?})))
        .take(8)
        .collect();
    entries.reverse();
    Ok(json!({"entries":entries,"state":result["state"],"tools":tools,"running":running}))
}

pub fn read(session: &str, tree: &str) -> Result<Value> {
    read_from(&cli()?, session, tree)
}

fn read_from(bin: &Path, session: &str, tree: &str) -> Result<Value> {
    let address = check_session(bin, session, tree, None)?;
    messages(&call(bin, &["read", &address, "--limit", "100"])?, &address)
}

fn deliver(
    bin: &Path,
    session: &str,
    tree: &str,
    text: &str,
    direct_root: Option<&str>,
) -> Result<()> {
    if text.trim().is_empty() || text.len() > 16000 || text.contains('\0') || text.starts_with('-')
    {
        return Err("invalid".into());
    }
    let address = check_session(bin, session, tree, direct_root)?;
    // No --now, no retries, no fallback to a different recipient or a shell.
    call(bin, &["send", &address, text])
        .map(|_| ())
        .map_err(|_| "uncertain".into())
}

pub fn send(session: &str, tree: &str, text: &str, direct_root: Option<&str>) -> Result<()> {
    deliver(&cli()?, session, tree, text, direct_root)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_chat_ids_from_the_selected_worktree_match() {
        let result = json!({"agents":[
       {"kind":"chat","worktreeId":"a::/tmp/b-other","orcaSessionId":"one"},
       {"kind":"terminal","worktreeId":"a::/tmp/b","orcaSessionId":"other"},
       {"kind":"chat","worktreeId":"a::/tmp/b","orcaSessionId":"orca_session_id:two"}]});
        let a = sessions(&result, "/tmp/b").unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[0]["id"], "two");
        assert_eq!(a[1]["matched"], false);
    }
    #[test]
    fn only_show_messages_from_the_selected_chat() {
        let d = json!({"kind":"chat","orcaSessionId":"one","entries":[
       {"kind":"message","role":"system","text":"no"},{"kind":"tool","role":"assistant","text":"no"},
       {"kind":"message","role":"assistant","text":"yes"}]});
        assert!(messages(&d, "orca_session_id:other").is_err());
        let result = messages(&d, "orca_session_id:one").unwrap();
        assert_eq!(
            result["entries"],
            json!([{"role":"assistant","text":"yes"}])
        );
    }
    #[test]
    fn long_running_turn_keeps_previous_reply_separate_and_hides_tool_output() {
        let mut history = vec![
            json!({"kind":"tool","state":"completed"}),
            json!({"kind":"message","role":"assistant","text":"previous"}),
            json!({"kind":"message","role":"user","text":"pending"}),
        ];
        history.extend((0..60).map(|_| json!({"kind":"tool","state":"completed","text":"secret"})));
        history.push(json!({"kind":"tool","state":"running"}));
        history.push(json!({"kind":"message","role":"assistant","text":" "}));
        let data = messages(
            &json!({"kind":"chat","orcaSessionId":"abc","entries":history,"state":"working"}),
            "orca_session_id:abc",
        )
        .unwrap();
        assert_eq!(data["tools"], 61);
        assert_eq!(data["running"], 1);
        assert_eq!(
            data["entries"],
            json!([{"role":"assistant","text":"previous"},{"role":"user","text":"pending"}])
        );
        assert!(!data.to_string().contains("secret"));
    }

    #[cfg(unix)]
    #[test]
    fn sends_once_and_only_to_the_chosen_chat() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "harness-orca-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let bin = dir.join("orca");
        std::fs::write(&bin,r#"#!/bin/sh
test "$1" = agent || exit 1
case "$2" in
list) echo '{"ok":true,"result":{"agents":[{"kind":"chat","worktreeId":"repo::/work","orcaSessionId":"abc"}]}}' ;;
read) test "$3" = orca_session_id:abc && test "$4" = --limit && test "$5" = 100 && test "$7" = local || exit 1
 echo '{"ok":true,"result":{"kind":"chat","orcaSessionId":"abc","entries":[{"kind":"message","role":"assistant","text":"existing"}]}}' ;;
send) test "$3" = orca_session_id:abc && test "$5" = --environment && test "$6" = local && test "$7" = --json || exit 1
 printf '%s' "$4" >> "$0.log"
 test "$4" != uncertain || exit 2
 echo '{"ok":true,"result":{"accepted":true}}' ;;
esac
"#).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!executable(&bin));
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(executable(&bin));
        for _ in 0..2 {
            let data = read_from(&bin, "abc", "repo::/work").unwrap();
            assert_eq!(data["entries"][0]["text"], "existing");
        }
        assert!(!dir.join("orca.log").exists());
        let body = "这项工作怎么样了？\n$(echo test) 'abc'";
        assert!(deliver(&bin, "abc", "repo::/changed", body, None).is_err());
        assert!(deliver(&bin, "xx", "repo::/work", body, None).is_err());
        assert!(deliver(&bin, "abc", "repo::/work", "--now", None).is_err());
        assert!(deliver(&bin, "abc", "repo::/work", body, Some("/wrong")).is_err());
        deliver(&bin, "abc", "repo::/work", body, Some("/work")).unwrap();
        assert_eq!(
            deliver(&bin, "abc", "repo::/work", "uncertain", None).unwrap_err(),
            "uncertain"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("orca.log")).unwrap(),
            format!("{body}uncertain")
        );
        for extra in [
            r#","truncated":true"#,
            r#","agents":[{"kind":"chat","worktreeId":"repo::/work","orcaSessionId":"abc"},{"kind":"chat","worktreeId":"repo::/work","orcaSessionId":"def"}]"#,
        ] {
            std::fs::write(&bin,format!(r#"#!/bin/sh
echo '{{"ok":true,"result":{{"agents":[{{"kind":"chat","worktreeId":"repo::/work","orcaSessionId":"abc"}}]{extra}}}}}'
"#)).unwrap();
            assert_eq!(
                check_session(&bin, "abc", "repo::/work", Some("/work")).unwrap_err(),
                "changed"
            );
            assert!(check_session(&bin, "abc", "repo::/work", None).is_ok());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
