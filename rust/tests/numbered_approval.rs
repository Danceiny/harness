//! Issue #561: numbered approval replies across repositories, with the real binary and a scratch
//! home. Two pending items from two repositories: item 1 a contract weakening (owner-decision,
//! contract origin), item 2 a tripwire-intercepted PR merge (shared-change, tripwire origin).
//! A trusted client lists them as one numbered list bound to the message, repository, request id
//! and action summary; one item is allowed and one refused; the first ask shows which entries
//! can answer; reordering, new requests, expiry, target change, quoted forwarding and duplicate
//! delivery never approve wrongly; stage and action result are shown apart.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const ASK: i32 = 3;
const DENY: i32 = 4;

struct Scratch {
    base: PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let base =
            std::env::temp_dir().join(format!("harness-numbered-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("home")).unwrap();
        fs::create_dir_all(base.join("harness")).unwrap();
        let scratch = Scratch {
            base: fs::canonicalize(&base).unwrap(),
        };
        scratch.run_in(
            &scratch.base.join("home"),
            &["setup", "--name", "Fixture", "--role", "tester"],
            0,
            None,
        );
        scratch
    }

    fn env_for(&self, cwd: &Path) -> Command {
        let mut command = Command::new(BIN);
        command
            .current_dir(cwd)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("home"))
            .env("HARNESS_HOME", self.base.join("harness"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null());
        command
    }

    fn run_in(
        &self,
        cwd: &Path,
        args: &[&str],
        expect: i32,
        env: Option<&[(&str, &str)]>,
    ) -> String {
        let mut command = self.env_for(cwd);
        command.args(args);
        if let Some(env) = env {
            for (key, value) in env {
                command.env(key, value);
            }
        }
        let out = command.output().unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            out.status.code(),
            Some(expect),
            "harness {} in {}\n{said}",
            args.join(" "),
            cwd.display()
        );
        said
    }

    fn host_in(&self, cwd: &Path, args: &[&str], expect: i32) -> String {
        self.run_in(
            cwd,
            args,
            expect,
            Some(&[("HARNESS_HUMAN_CHANNEL", "codex")]),
        )
    }

    fn hook_in(
        &self,
        cwd: &Path,
        event: &str,
        payload: Value,
        env: Option<&[(&str, &str)]>,
    ) -> (i32, String) {
        let mut command = self.env_for(cwd);
        command.args(["hook", event, "--agent", "codex"]);
        if let Some(env) = env {
            for (key, value) in env {
                command.env(key, value);
            }
        }
        command.env("HARNESS_SESSION", "");
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn repo(&self, name: &str) -> PathBuf {
        let repo = self.base.join(name);
        fs::create_dir_all(&repo).unwrap();
        assert!(Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TEMPLATE_DIR", "")
            .status()
            .unwrap()
            .success());
        self.run_in(
            &repo,
            &["init", "--id", &format!("{name}"), "--verify", "true"],
            0,
            None,
        );
        repo
    }

    fn request_id(text: &str) -> String {
        let start = text
            .find("R-")
            .unwrap_or_else(|| panic!("no request id in {text}"));
        let id: String = text[start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        id
    }

    fn list(&self, cwd: &Path) -> Value {
        let raw = self.host_in(cwd, &["auth", "codex-list"], ASK);
        serde_json::from_str(&raw).unwrap()
    }
}

/// Both repositories are registered (init does that), and the `codex` channel is listed.
fn two_repositories(name: &str) -> (Scratch, PathBuf, PathBuf, String, String, String) {
    let scratch = Scratch::new(name);
    let a = scratch.repo("shop-a");
    let b = scratch.repo("shop-b");
    let config = scratch.base.join("harness/engineers/default/engineer.toml");
    let mut text = fs::read_to_string(&config).unwrap_or_default();
    text.push_str("\n[auth]\nchannels = [\"codex\"]\n");
    fs::write(&config, text).unwrap();
    // Item 1: repository A weakens its contract (adds a gate part) — an owner-decision hold.
    scratch.run_in(
        &a,
        &[
            "task",
            "new",
            "contract change",
            "--due",
            "1d",
            "--dod",
            "x",
        ],
        0,
        None,
    );
    let toml_path = a.join(".harness/project.toml");
    let mut contract = fs::read_to_string(&toml_path).unwrap();
    contract
        .push_str("\n[[gates.part]]\nid = \"docs\"\nrun = \"make docs-check\"\nreads = [\"**\"]\n");
    fs::write(&toml_path, contract).unwrap();
    let held = scratch.run_in(&a, &["dod", "check", "--no-run"], 2, None);
    let contract_id = Scratch::request_id(&held);
    // Item 2: repository B intercepts a PR merge with the shared-change tripwire.
    let merge = json!({"session_id": "s1", "tool_name": "Bash",
        "tool_input": {"command": "gh pr merge 7 -R acme/b --squash"}, "tool_use_id": "u1"});
    let (code, blocked) = scratch.hook_in(&b, "pre-tool", merge.clone(), None);
    assert_eq!(code, 2, "{blocked}");
    let merge_id = Scratch::request_id(&blocked);
    (scratch, a, b, contract_id, merge_id, blocked)
}

/// The contract hold and the merge refusal both name the entries that can answer and the reason
/// for the form entry, at the first ask — before the human replies.
#[test]
fn the_first_ask_names_each_confirmation_entry_and_why_an_entry_is_closed() {
    let (scratch, a, b, _contract_id, merge_id, blocked) = two_repositories("first-ask");
    // The tripwire's refusal names both items still pending here and the entries.
    for expected in [
        "registered approval form: available",
        "chat: available",
        "approve R-",
        "A numbered reply is never an authorization",
    ] {
        assert!(
            blocked.contains(expected),
            "merge refusal lacks {expected:?}:\n{blocked}"
        );
    }
    // With the codex channel unlisted the form entry is closed with its reason, not discovered later.
    let config = scratch.base.join("harness/engineers/default/engineer.toml");
    let text = fs::read_to_string(&config)
        .unwrap()
        .replace("channels = [\"codex\"]", "channels = []");
    fs::write(&config, text).unwrap();
    let opened = scratch.run_in(&b, &["auth", "show", &merge_id], ASK, None);
    assert!(opened.contains("Stage: pending confirmation"), "{opened}");
    let listed = scratch.run_in(
        &b,
        &[
            "auth",
            "request",
            "owner-decision",
            "--what",
            "A synthetic decision",
            "--scope",
            "ask",
        ],
        ASK,
        None,
    );
    let _ = listed;
    let card = scratch.host_in(&b, &["auth", "codex", &merge_id], ASK);
    let card: Value = serde_json::from_str(&card).unwrap();
    let form = card["confirmations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["via"] == "form")
        .unwrap()
        .clone();
    assert_eq!(form["available"], false);
    assert_eq!(form["reason"], "channel_not_registered");
    assert!(
        card["confirmation"]
            .as_str()
            .unwrap()
            .contains("channel_not_registered"),
        "{card}"
    );
    // Restore the channel for the rest of this scratch world.
    fs::write(
        &config,
        fs::read_to_string(&config)
            .unwrap()
            .replace("channels = []", "channels = [\"codex\"]"),
    )
    .unwrap();
    // The contract hold's describe in repository A carries the confirmation line too.
    let held = scratch.run_in(&a, &["dod", "check", "--no-run"], 2, None);
    assert!(held.contains("Confirm R-"), "{held}");
}

/// The numbered list binds each item to its repository, request id, action summary and binding;
/// one allowed and one refused; replying to only one leaves the other pending; each is read back
/// in its own checkout; the used approval records the original action's result once.
#[test]
fn a_numbered_list_binds_each_item_and_records_one_allowed_one_refused_and_one_only() {
    let (scratch, a, b, contract_id, merge_id, _) = two_repositories("list");
    let list = scratch.list(&a);
    assert_eq!(list["version"], 1);
    assert_eq!(list["count"], 2);
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
    let items = list["items"].as_array().unwrap();
    let one = &items[0];
    let two = &items[1];
    assert_eq!(
        (one["number"].as_u64(), two["number"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(one["request"], contract_id.as_str());
    assert_eq!(two["request"], merge_id.as_str());
    assert!(
        one["repository"].as_str().unwrap().ends_with("shop-a"),
        "{one}"
    );
    assert!(
        two["repository"].as_str().unwrap().ends_with("shop-b"),
        "{two}"
    );
    assert!(
        one["what"].as_str().unwrap().contains("project contract"),
        "{one}"
    );
    assert_eq!(two["what"], "gh pr merge 7 -R acme/b --squash");
    // Each binding is the same binding the item's own card shows.
    let card_one: Value =
        serde_json::from_str(&scratch.host_in(&a, &["auth", "codex", &contract_id], ASK)).unwrap();
    let card_two: Value =
        serde_json::from_str(&scratch.host_in(&b, &["auth", "codex", &merge_id], ASK)).unwrap();
    assert_eq!(one["binding"], card_one["binding"]);
    assert_eq!(two["binding"], card_two["binding"]);
    for item in [one, two] {
        assert_eq!(item["confirmable"], true, "{item}");
        let entries = item["confirmations"].as_array().unwrap();
        assert_eq!(entries.len(), 3);
        for via in ["form", "chat", "terminal"] {
            let entry = entries.iter().find(|entry| entry["via"] == via).unwrap();
            assert_eq!(entry["available"], true, "{item}");
        }
        assert!(item["confirmation"]
            .as_str()
            .unwrap()
            .contains("registered approval form: available"));
    }
    // Showing the same list again keeps the same id and binding: it is the same message.
    assert_eq!(scratch.list(&a), list);
    // A typed numbered reply in chat is never an authorization, and explains what it refused.
    let (code, reply) = scratch.hook_in(
        &a,
        "prompt",
        json!({"session_id": "s1", "cwd": a, "prompt": "1. 允许\n2. 允许"}),
        None,
    );
    assert_eq!(code, 0, "{reply}");
    assert!(
        reply.contains("numbered reply has no trusted binding"),
        "{reply}"
    );
    assert!(reply.contains("Nothing changed"), "{reply}");
    assert!(reply.contains("Confirm R-"), "{reply}");
    let state_here = |scratch: &Scratch, repo: &Path, id: &str, expect: i32| -> String {
        let shown: Value = serde_json::from_str(&scratch.run_in(
            repo,
            &["auth", "show", "--json", id],
            expect,
            None,
        ))
        .unwrap();
        shown["request"]["state"].as_str().unwrap().to_string()
    };
    assert_eq!(state_here(&scratch, &a, &contract_id, ASK), "pending");
    assert_eq!(state_here(&scratch, &b, &merge_id, ASK), "pending");

    // Reply through the bound list: item 1 allowed, item 2 refused. The reply is made from the
    // pinned root of inventory (A) even for item 2 of another repository.
    let list_id = list["list"].as_str().unwrap().to_string();
    let list_binding = list["binding"].as_str().unwrap().to_string();
    let message = list["message"].as_str().unwrap().to_string();
    let reply_one = json_to_id(&scratch.host_in(
        &a,
        &[
            "auth",
            "codex-reply",
            &contract_id,
            "approve",
            "--binding",
            one["binding"].as_str().unwrap(),
            "--list",
            &list_id,
            "--list-binding",
            &list_binding,
            "--message",
            &message,
            "--number",
            "1",
        ],
        0,
    ));
    assert_eq!(reply_one["state"], "approved");
    assert_eq!(reply_one["stage"], "authorized");
    assert_eq!(reply_one["stage_text"], "approved, not yet used");
    assert_eq!(reply_one["once"], true);
    assert_eq!(reply_one["via"], "channel:codex");
    let reply_two = json_to_id(&scratch.host_in(
        &a,
        &[
            "auth",
            "codex-reply",
            &merge_id,
            "deny",
            "--binding",
            two["binding"].as_str().unwrap(),
            "--list",
            &list_id,
            "--list-binding",
            &list_binding,
            "--message",
            &message,
            "--number",
            "2",
        ],
        DENY,
    ));
    assert_eq!(reply_two["state"], "denied");
    // Read back in each item's own repository.
    let c1: Value =
        serde_json::from_str(&scratch.host_in(&a, &["auth", "codex", &contract_id], 0)).unwrap();
    let c2: Value =
        serde_json::from_str(&scratch.host_in(&b, &["auth", "codex", &merge_id], DENY)).unwrap();
    assert_eq!(c1["state"], "approved");
    assert_eq!(c2["state"], "denied");
    // The first decision is spent by the original action (the contract review in A), which records
    // the original action's result once; the request is used with that result.
    scratch.run_in(&a, &["dod", "check", "--no-run"], 2, None);
    let used: Value =
        serde_json::from_str(&scratch.host_in(&a, &["auth", "codex", &contract_id], DENY)).unwrap();
    assert_eq!(used["state"], "used");
    assert_eq!(used["stage_text"], "used; action result: ok (exit 0)");
    assert_eq!(used["result"]["ok"], true);
    // A duplicate call or a re-shown list never replays a used approval or re-offers the decided item:
    // both are settled, so the list is empty now and each item's own readback stands as recorded.
    let again: Value =
        serde_json::from_str(&scratch.host_in(&a, &["auth", "codex-list"], 0)).unwrap();
    assert_eq!(again["count"], 0, "{again}");
    assert_eq!(state_here(&scratch, &a, &contract_id, 0), "used");
    assert_eq!(state_here(&scratch, &b, &merge_id, DENY), "denied");
}

fn json_to_id(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("not JSON ({error}): {text}"))
}

/// Reordering, new requests, expiry, target change, quoted forwarding and a missing or wrong
/// binding never approve wrongly; an already-used approval is never replayed.
#[test]
fn reordering_new_requests_expiry_target_change_and_quoted_lists_never_approve() {
    let (scratch, a, b, contract_id, merge_id, _) = two_repositories("misses");
    let list = scratch.list(&a);
    let list_id = list["list"].as_str().unwrap().to_string();
    let list_binding = list["binding"].as_str().unwrap().to_string();
    let message = list["message"].as_str().unwrap().to_string();
    let items = list["items"].as_array().unwrap();
    let (one, two) = (&items[0], &items[1]);
    let one_binding = one["binding"].as_str().unwrap().to_string();
    let two_binding = two["binding"].as_str().unwrap().to_string();

    // New request added: the list is a new message with its own binding; the old list cannot
    // reach the new third item at all.
    scratch.run_in(
        &b,
        &[
            "auth",
            "request",
            "owner-decision",
            "--what",
            "A new synthetic decision",
            "--scope",
            "new",
        ],
        ASK,
        None,
    );
    let fresh = scratch.list(&a);
    assert_eq!(fresh["count"], 3);
    assert_ne!(fresh["binding"], list["binding"]);
    assert_ne!(fresh["message"], list["message"]);
    assert_ne!(fresh["list"], list["list"]);
    let third = fresh["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["number"] == 3)
        .unwrap()
        .clone();
    let forged = scratch.host_in(
        &a,
        &[
            "auth",
            "codex-reply",
            third["request"].as_str().unwrap(),
            "approve",
            "--binding",
            third["binding"].as_str().unwrap(),
            "--list",
            &list_id,
            "--list-binding",
            &list_binding,
            "--message",
            &message,
            "--number",
            "3",
        ],
        DENY,
    );
    assert!(
        forged.contains("numbered item no longer names")
            || forged.contains("number is not in the list that was shown"),
        "{forged}"
    );
    assert_eq!(
        request_state(&scratch, &b, third["request"].as_str().unwrap(), ASK, None),
        "pending"
    );

    // A number alone, a wrong list binding, or a number naming the other item: all refused.
    let bare = scratch.host_in(
        &b,
        &[
            "auth",
            "codex-reply",
            &merge_id,
            "approve",
            "--binding",
            &two_binding,
            "--number",
            "2",
        ],
        DENY,
    );
    assert!(
        bare.contains("list id, its binding and the message digest"),
        "{bare}"
    );
    let wrong = scratch.host_in(
        &a,
        &[
            "auth",
            "codex-reply",
            &merge_id,
            "approve",
            "--binding",
            &two_binding,
            "--list",
            &list_id,
            "--list-binding",
            &"f".repeat(64),
            "--message",
            &message,
            "--number",
            "2",
        ],
        DENY,
    );
    assert!(wrong.contains("stale numbered list binding"), "{wrong}");
    let swapped = scratch.host_in(
        &a,
        &[
            "auth",
            "codex-reply",
            &merge_id,
            "approve",
            "--binding",
            &two_binding,
            "--list",
            &list_id,
            "--list-binding",
            &list_binding,
            "--message",
            &message,
            "--number",
            "1",
        ],
        DENY,
    );
    assert!(
        swapped.contains("numbered item no longer names"),
        "{swapped}"
    );
    assert_eq!(request_state(&scratch, &b, &merge_id, ASK, None), "pending");

    // Quoted forwarding: a quoted list or numbered lines in a prompt are nobody's answer.
    let (code, quoted) = scratch.hook_in(
        &a,
        "prompt",
        json!({"session_id": "s1", "cwd": a,
        "prompt": "> 1. 允许\n> 2. 允许\n\napprove R-20261230-000000"}),
        None,
    );
    assert_eq!(code, 0, "{quoted}");
    assert_eq!(request_state(&scratch, &b, &merge_id, ASK, None), "pending");
    assert_eq!(
        request_state(&scratch, &a, &contract_id, ASK, None),
        "pending"
    );

    // Target change: repository A's contract file is rewritten so the item's binding no longer
    // matches; the old list's reply for it is refused, and nothing is approved.
    let toml_path = a.join(".harness/project.toml");
    let changed = fs::read_to_string(&toml_path)
        .unwrap()
        .replace("make docs-check", "other gate");
    fs::write(&toml_path, changed).unwrap();
    let stale = scratch.host_in(
        &a,
        &[
            "auth",
            "codex-reply",
            &contract_id,
            "approve",
            "--binding",
            &one_binding,
            "--list",
            &list_id,
            "--list-binding",
            &list_binding,
            "--message",
            &message,
            "--number",
            "1",
        ],
        DENY,
    );
    assert!(
        stale.contains("numbered item no longer names")
            || stale.contains("Contract changed or no longer pending"),
        "{stale}"
    );
    // The request is still pending in the ledger (the target change does not approve it).
    let pending_now: Value = serde_json::from_str(&scratch.run_in(
        &a,
        &["auth", "list", "--everywhere", "--json"],
        0,
        None,
    ))
    .unwrap();
    assert!(
        pending_now["requests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == contract_id.as_str() && r["state"] == "pending"),
        "{pending_now}"
    );

    // Expiry: after the list's TTL a reply is refused; the list is no longer live.
    let lists: Value = serde_json::from_str(
        &fs::read_to_string(
            scratch
                .base
                .join("harness/engineers/default/auth-lists.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let created = lists["lists"][list_id.as_str()]["created"]
        .as_str()
        .unwrap()
        .to_string();
    let parsed = chrono::DateTime::parse_from_rfc3339(&created).unwrap();
    let later = parsed + chrono::TimeDelta::hours(6);
    let after = later.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let expired = scratch.run_in(
        &a,
        &[
            "auth",
            "codex-reply",
            &merge_id,
            "approve",
            "--binding",
            &two_binding,
            "--list",
            &list_id,
            "--list-binding",
            &list_binding,
            "--message",
            &message,
            "--number",
            "2",
        ],
        DENY,
        Some(&[("HARNESS_HUMAN_CHANNEL", "codex"), ("HARNESS_NOW", &after)]),
    );
    assert!(expired.contains("no longer live"), "{expired}");
    assert_eq!(request_state(&scratch, &b, &merge_id, ASK, None), "pending");

    // An already-used approval is never replayed: after the live list decides and the action
    // spends it, any later reply reports the used state and changes nothing.
    let fresh_now = scratch.list(&a);
    let fresh_id = fresh_now["list"].as_str().unwrap().to_string();
    let fresh_binding = fresh_now["binding"].as_str().unwrap().to_string();
    let fresh_message = fresh_now["message"].as_str().unwrap().to_string();
    let active = fresh_now["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["request"] == merge_id.as_str())
        .unwrap()
        .clone();
    let approved = scratch.host_in(
        &a,
        &[
            "auth",
            "codex-reply",
            &merge_id,
            "approve",
            "--binding",
            active["binding"].as_str().unwrap(),
            "--list",
            &fresh_id,
            "--list-binding",
            &fresh_binding,
            "--message",
            &fresh_message,
            "--number",
            &active["number"].as_u64().unwrap().to_string(),
        ],
        0,
    );
    assert_eq!(json_to_id(&approved)["state"], "approved");
    let _ = (fresh_id.as_str(), fresh_binding.as_str());
    let merge = json!({"session_id": "s1", "tool_name": "Bash",
        "tool_input": {"command": "gh pr merge 7 -R acme/b --squash"}, "tool_use_id": "u2"});
    let (code, ran) = scratch.hook_in(&b, "pre-tool", merge.clone(), None);
    assert_eq!(code, 0, "{ran}");
    let (code, after_ok) = scratch.hook_in(
        &b,
        "post-tool",
        json!({"session_id": "s1", "tool_name": "Bash",
            "tool_input": {"command": "gh pr merge 7 -R acme/b --squash"}, "tool_use_id": "u2",
            "tool_response": {"stdout": "merged", "exit_code": 0}}),
        None,
    );
    assert_eq!(code, 0, "{after_ok}");
    let replay = scratch.host_in(
        &b,
        &[
            "auth",
            "codex-reply",
            &merge_id,
            "approve",
            "--binding",
            active["binding"].as_str().unwrap(),
        ],
        DENY,
    );
    let replay: Value = json_to_id(&replay);
    assert_eq!(replay["state"], "used");
    assert_eq!(replay["result"]["ok"], true);
    assert_eq!(replay["stage_text"], "used; action result: ok (exit 0)");
    // The used approval records its result once; a later failure never rewrites it.
    let (code, _) = scratch.hook_in(
        &b,
        "post-tool-failure",
        json!({"session_id": "s1", "tool_name": "Bash",
            "tool_input": {"command": "gh pr merge 7 -R acme/b --squash"}, "tool_use_id": "u2",
            "error": "later failure"}),
        None,
    );
    assert_eq!(code, 0);
    let kept: Value =
        serde_json::from_str(&scratch.host_in(&b, &["auth", "codex", &merge_id], DENY)).unwrap();
    assert_eq!(kept["result"]["ok"], true);
    // A non-native (tripwire) pending request is never confirmed by a post-tool event alone.
    let other = scratch.run_in(
        &b,
        &[
            "auth",
            "request",
            "owner-decision",
            "--what",
            "Another synthetic ask",
            "--scope",
            "ask2",
        ],
        ASK,
        None,
    );
    let other_id = Scratch::request_id(&other);
    let (code, _) = scratch.hook_in(
        &b,
        "post-tool",
        json!({"session_id": "s1", "tool_name": "Bash",
        "tool_input": {"command": "true"}, "tool_use_id": "u9", "tool_response": {"exit_code": 0}}),
        None,
    );
    assert_eq!(code, 0);
    assert_eq!(request_state(&scratch, &b, &other_id, ASK, None), "pending");
}

fn request_state(
    scratch: &Scratch,
    repo: &Path,
    id: &str,
    expect: i32,
    env: Option<&[(&str, &str)]>,
) -> String {
    let shown: Value =
        serde_json::from_str(&scratch.run_in(repo, &["auth", "show", "--json", id], expect, env))
            .unwrap();
    shown["request"]["state"].as_str().unwrap().to_string()
}
