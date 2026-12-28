//! Local Orca chats only. Do not write to a terminal or answer an approval prompt.
use serde_json::{json, Value};
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

fn cli() -> Result<&'static Path> {
    [
        "/Applications/Orca.app/Contents/Resources/bin/orca",
        "/usr/local/bin/orca",
        "/opt/homebrew/bin/orca",
    ]
    .into_iter()
    .map(Path::new)
    .find(|p| p.is_file())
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
    let result = call(cli()?, &["list"])?;
    Ok(json!({"chats":sessions(&result,root)?,"truncated":result["truncated"]==true}))
}

fn check_session(bin: &Path, session: &str, tree: &str) -> Result<String> {
    let available = sessions(&call(bin, &["list"])?, "")?;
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
    let mut entries: Vec<_> = result["entries"]
        .as_array()
        .ok_or("unavailable")?
        .iter()
        .rev()
        .filter(|e| e["kind"] == "message" && (e["role"] == "assistant" || e["role"] == "user"))
        .filter_map(|e| Some(json!({"role":e["role"],"text":e["text"].as_str()?})))
        .take(8)
        .collect();
    entries.reverse();
    Ok(json!({"entries":entries,"state":result["state"]}))
}

pub fn read(session: &str, tree: &str) -> Result<Value> {
    let bin = cli()?;
    let address = check_session(bin, session, tree)?;
    messages(&call(bin, &["read", &address, "--limit", "50"])?, &address)
}

fn deliver(bin: &Path, session: &str, tree: &str, text: &str) -> Result<()> {
    if text.trim().is_empty() || text.len() > 16000 || text.contains('\0') || text.starts_with('-')
    {
        return Err("invalid".into());
    }
    let address = check_session(bin, session, tree)?;
    // No --now, no retries, no fallback to a different recipient or a shell.
    call(bin, &["send", &address, text])
        .map(|_| ())
        .map_err(|_| "uncertain".into())
}

pub fn send(session: &str, tree: &str, text: &str) -> Result<()> {
    deliver(cli()?, session, tree, text)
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
send) test "$3" = orca_session_id:abc && test "$5" = --environment && test "$6" = local && test "$7" = --json || exit 1
 printf '%s' "$4" >> "$0.log"
 test "$4" != uncertain || exit 2
 echo '{"ok":true,"result":{"accepted":true}}' ;;
esac
"#).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let body = "这项工作怎么样了？\n$(echo test) 'abc'";
        assert!(deliver(&bin, "abc", "repo::/changed", body).is_err());
        assert!(deliver(&bin, "xx", "repo::/work", body).is_err());
        assert!(deliver(&bin, "abc", "repo::/work", "--now").is_err());
        deliver(&bin, "abc", "repo::/work", body).unwrap();
        assert_eq!(
            deliver(&bin, "abc", "repo::/work", "uncertain").unwrap_err(),
            "uncertain"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("orca.log")).unwrap(),
            format!("{body}uncertain")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
