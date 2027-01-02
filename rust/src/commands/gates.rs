//! The commands that decide and that prove: authorization, evidence, the report and its
//! companions, lessons, retro, leases — and the 0.3 adds (`ask`, `tool note`, `bootstrap`).
//!
//! Ported in wave 4 from `src/harness/commands.py` by the `gates` lane; this file is that lane's.
//! Every command here that decides something calls [`crate::commands::human`] first. The Python
//! messages are the specification: wording, exit codes and error text match byte for byte.
//!
//! The commands that drive an agent tool or remember (`route`, `delegate`, `drive`, `memory *`,
//! `playbook`, `template`, `loopx *`) are ported too, each in the file named after it: a thin
//! bridge to the tool that does the work, not a second implementation of it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command as ChildCommand;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};

use crate::asks;
use crate::audit;
use crate::auth::{self, Outcome};
use crate::bail;
use crate::catalogue;
use crate::cli::Args;
use crate::commands::{maybe_project, project, say, task_arg, EXIT_ERROR, EXIT_NOT_DONE, EXIT_OK};
use crate::config::{self, Approval, AuthConfig};
use crate::economics;
use crate::evidence::{self, CommandSpec};
use crate::footprint::{Meter, Reading, Tally};
use crate::hooks;
use crate::inbox;
use crate::integrations;
use crate::journal;
use crate::leases::{self, Due};
use crate::paths::{self, Project};
use crate::retro;
use crate::rsi;
use crate::seal::{self, Standing};
use crate::shell;
use crate::snapshot;
use crate::tasks::{self, Task};
use crate::tools;
use crate::util::{self, HarnessError, Result};

// --- small shared pieces ----------------------------------------------------------------------

/// The words after a REMAINDER option, or the bare positionals when the parser put them there.
/// What followed `--` (or the first bare word): only that, never the named positionals in front
/// of it — `harness x hello` passes no argument to `hello`.
fn remainder(args: &Args, name: &str) -> Vec<String> {
    args.list(name)
}

/// `value[key]`, or `""` where the Python used `.get(key, "")`.
fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The way Python's `%r` shows a string: single quotes, unless it holds one and no double quote.
fn repr(text: &str) -> String {
    if text.contains('\'') && !text.contains('"') {
        format!("\"{}\"", text)
    } else {
        format!("'{}'", text)
    }
}

/// A JSON number the way Python's `str()` would print it: `1.0` keeps its decimal point.
fn py_number(value: &Value) -> String {
    match value {
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(int), _) if number.is_i64() => int.to_string(),
            (_, Some(float)) => py_float(float),
            _ => number.to_string(),
        },
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn py_float(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{:.1}", value)
    } else {
        format!("{}", value)
    }
}

fn word_character() -> &'static Regex {
    static WORD: OnceLock<Regex> = OnceLock::new();
    WORD.get_or_init(|| Regex::new(r"\w").expect("a one-class pattern"))
}

/// The task a command is about: `--task`, or the task in hand.
fn task_ref(args: &Args) -> Result<Task> {
    tasks::resolve(args.given("task").unwrap_or_default())
}

fn source_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

/// `HARNESS_SESSION`, as the Python read it for every request it filed.
pub(crate) fn session() -> String {
    std::env::var("HARNESS_SESSION").unwrap_or_default()
}

fn file_request(
    project: Option<&Project>,
    scenario: &str,
    scope: &str,
    what: &str,
    command: &str,
    rule: &str,
    origin: &str,
    task: &str,
    session: &str,
) -> Result<(Value, String)> {
    auth::file_request(
        project, scenario, scope, what, command, rule, origin, task, session, "", "", "",
    )
}

// --- authorization ----------------------------------------------------------------------------

fn request_line(request: &Value) -> String {
    request_within(request, 90)
}

/// One request on a line, with as much of what it asks as fits in `width` characters.
fn request_within(request: &Value, width: usize) -> String {
    let base = format!(
        "{} ({}) [{}] {}/{}",
        util::one_line(&text_of(request, "what"), width),
        text_of(request, "id"),
        text_of(request, "state"),
        text_of(request, "scenario"),
        text_of(request, "scope")
    );
    // An answered request names the approver it recorded; a record from before approvers were
    // kept, or one whose channel names nobody, reads as unverified (#234).
    let via = text_of(request, "via");
    if request["merge_unknown"] == true {
        return format!("{base} — GitHub status unknown");
    }
    if request["external_merge_observation"] == true {
        return format!("{base} — {}", text_of(request, "note"));
    }
    if request["implicit_denial"] == true {
        return format!("{base} — terminal default");
    }
    if via.is_empty() || via == "asker" {
        return base;
    }
    format!("{} — answered by {}", base, approver_text(request))
}

/// Who answered a request, as its record says: the name, or `unverified (未核实)`.
fn approver_text(request: &Value) -> String {
    let by = text_of(request, "by");
    if by.is_empty() || by == auth::UNVERIFIED {
        "unverified (未核实)".to_string()
    } else {
        by
    }
}

/// One document for another program: its schema first, then its fields.
fn say_json(schema: &str, fields: Vec<(&str, Value)>) -> Result<i32> {
    let mut all = vec![("schema", Value::String(schema.to_string()))];
    all.extend(fields);
    say(&auth::python_json(
        &util::object(all),
        false,
        false,
        Some(2),
    ));
    Ok(EXIT_OK)
}

pub fn cmd_auth_list(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let states: &[&str] = if args.flag("all") {
        &[]
    } else {
        &[auth::PENDING, auth::NEEDS_PLAN]
    };
    let listed = auth::refreshed_requests(
        if args.flag("everywhere") {
            None
        } else {
            project.as_ref()
        },
        states,
    )?;
    // What waits is a list of questions; everything asked is a record, and a record leaves nothing out.
    if args.flag("json") {
        let requests = if args.flag("all") {
            listed.iter().map(snapshot::request).collect()
        } else {
            snapshot::questions(listed)
        };
        return say_json(
            snapshot::REQUESTS,
            vec![("requests", Value::Array(requests))],
        );
    }
    if listed.is_empty() {
        say(&format!(
            "No {}requests.",
            if args.flag("all") { "" } else { "pending " }
        ));
    }
    let shown = if args.flag("all") {
        listed
            .into_iter()
            .map(|request| (request, Vec::new()))
            .collect()
    } else {
        auth::questions(listed)
    };
    for (request, also) in &shown {
        say(&format!(
            "{} — covers {}{}",
            request_line(request),
            auth::request_reach(request),
            auth::asked_by(also)
        ));
    }
    Ok(EXIT_OK)
}

// A binding identifies the displayed action. It is public, never a credential.
// A reply must arrive independently from the registered human-side host.
fn codex_card(request: &Value, project: &Project) -> Result<Value> {
    let key = auth::project_key(Some(project));
    if request["project"] != key {
        return Err(HarnessError::refused(
            "Codex decision belongs to another project",
        ));
    }
    // The host pins the repository (its project key names the place, shared by the main checkout
    // and every linked worktree). The stored checkout names the worktree that filed the request;
    // it is shown in the card and bound into its digest. A request filed before checkouts were
    // recorded belongs to the main checkout, as in `auth::in_checkout`: the pinned root may
    // present it only when it is that checkout.
    let checkout = match request.get("checkout") {
        Some(Value::String(checkout)) if !checkout.is_empty() => {
            if paths::checkout_root(project, checkout).is_none() {
                return Err(HarnessError::refused(
                    "Codex decision belongs to another checkout",
                ));
            }
            checkout.clone()
        }
        None | Some(Value::Null) | Some(Value::String(_)) => {
            if !paths::is_main_checkout(&project.root) {
                return Err(HarnessError::refused(
                    "Codex decision belongs to the main checkout; read it there",
                ));
            }
            paths::checkout(&project.root)
        }
        Some(_) => {
            return Err(HarnessError::refused(
                "Codex decision has no valid checkout",
            ));
        }
    };
    let mut action = json!({
        "id": request["id"], "project":request["project"], "checkout":checkout,
        "scenario":request["scenario"], "scope":request["scope"],
        "what":request["what"], "command":request["command"],
        "fingerprint":request["fingerprint"], "created":request["created"],
        "task":request["task"], "session":request["session"], "origin":request["origin"],
    });
    if auth::red(request) {
        action["level"] = json!(auth::RED);
        action["target"] = json!(auth::target_of(request));
    }
    if auth::red(request) || !auth::remote_of(request).is_empty() {
        action["plan"] = json!(auth::plan_lines(request));
    }
    let contract = request["origin"] == "contract";
    if contract
        && matches!(
            request["state"].as_str(),
            Some("pending" | "approved" | "denied")
        )
    {
        let root = paths::checkout_root(project, &checkout)
            .ok_or_else(|| HarnessError::refused("Cannot locate the requesting checkout"))?;
        // The recorded one-line summary may be truncated. Bind the full changes.
        if let Some(changes) = crate::contract::decision_changes(&root, request) {
            action["changes"] = json!(changes);
        } else if request["state"] != "denied" {
            return Err(HarnessError::refused(
                "Contract changed or no longer pending. Check the requesting checkout again.",
            ));
        }
    }
    let binding = util::digest(&action.to_string(), 64);
    let config = config::load_engineer()?;
    let pending = request["state"] == "pending";
    // Never present a clipped command or a summary as a complete action.
    let command = request["command"].as_str().unwrap_or_default();
    let intercepted = request["origin"] == "tripwire"
        && !auth::red(request)
        && !command.trim().is_empty()
        && !command.ends_with('…')
        && request["fingerprint"] == auth::fingerprint(command);
    let unavailable = host_unavailable(request, &config.auth, intercepted);
    let next = if !pending {
        if request["state"] == auth::NEEDS_PLAN {
            "plan"
        } else if request["state"] == "approved" {
            "retry_exact_action"
        } else {
            "stop"
        }
    } else if unavailable.is_none() {
        "host_choice"
    } else {
        "no_trusted_host"
    };
    let mut card = json!({
        "version":1,"action":action,"binding":binding,"state":request["state"],
        "via":request["via"],"decided":request["decided"],"once":request["once"],
        "next":next,"unavailable":unavailable,"choices":if next=="host_choice" {vec!["approve","deny"]} else {vec![]},
        "action_result":auth::action_result(request),
    });
    // The ways the human can confirm this request, each with the reason when it is not open: the
    // host that may present it, the chat that reads their answer, and their own terminal. The
    // reason is told with the first ask, not after the human answered a way that never was.
    let id = text_of(request, "id");
    let here = auth::project_key(Some(project));
    card["entries"] = json!(card_entries(
        request,
        &config.auth,
        &here,
        intercepted,
        Some((
            format!("harness auth codex-reply {id} approve --binding {binding}"),
            format!("harness auth codex-reply {id} deny --binding {binding}"),
        )),
    ));
    // Only the user can submit one of these as a new chat message. A selection on
    // a model-authored question never becomes a callback or a signed receipt.
    if request["state"] == "approved" {
        card["expires"] = json!(auth::approval_deadline(request));
    }
    if (contract || intercepted)
        && matches!(
            unavailable,
            Some("channel_not_registered" | "outside_trusted_host")
        )
        && !auth::red(request)
    {
        if let Some(warning) = crate::integrations::codex_prompt_warning() {
            card["guidance"] = json!(warning);
            // The chat entry is not open when Codex's prompt submission is untrusted; say so.
            if let Some(entry) = card["entries"]
                .as_array_mut()
                .and_then(|entries| entries.iter_mut().find(|entry| entry["via"] == "chat"))
            {
                entry["available"] = json!(false);
                entry["reason"] =
                    json!("Codex hook trust is missing: review /hooks before replying in chat");
            }
            return Ok(card);
        }
        card["chat"] = json!({
            "approve":format!("approve {id} once"),
            "deny":format!("deny {id}"),
            "instruction":"Show the change in the current client. The human sends one line alone. Read the receipt before retrying.",
        });
    }
    Ok(card)
}

/// Whether a tripwire request names the exact command that tripped the wire, complete and unclipped.
fn intercepted_command(request: &Value) -> bool {
    let command = request["command"].as_str().unwrap_or_default();
    request["origin"] == "tripwire"
        && !auth::red(request)
        && !command.trim().is_empty()
        && !command.ends_with('…')
        && request["fingerprint"] == auth::fingerprint(command)
}

/// Why no registered Codex host may present this request, or `None` when one may.
fn host_unavailable(
    request: &Value,
    config: &AuthConfig,
    intercepted: bool,
) -> Option<&'static str> {
    if request["state"] != "pending" {
        return None;
    }
    let contract = request["origin"] == "contract";
    if !config.chat_approval {
        Some("chat_disabled")
    } else if request["origin"] != "declared" && !contract && !intercepted {
        Some("unsupported_origin")
    } else if crate::commands::is_agent() {
        Some("program_driven")
    } else if !config.channels.iter().any(|name| name == "codex") {
        Some("channel_not_registered")
    } else if auth::human_channel() != "channel:codex" {
        Some("outside_trusted_host")
    } else {
        None
    }
}

/// Why a chat answer is not taken from the checkout `here`, or "" when it is.
fn chat_unavailable_reason(request: &Value, config: &AuthConfig, here: &str) -> &'static str {
    let project = text_of(request, "project");
    if !config.chat_approval {
        "chat approval is switched off for this engineer"
    } else if crate::commands::is_agent() {
        "this session is driven by a program, so its prompts are not the human's decisions"
    } else if request["origin"] == "contract" && here != project {
        "the terms of a contract change are confirmed in the repository that filed them"
    } else if !here.is_empty() && project != here && project != auth::NO_PROJECT {
        "a chat answers only the requests of the repository it is typed in: answer this one in its own repository or a terminal"
    } else {
        ""
    }
}

/// The ways the human can confirm a request, each with the reason when it is not open: the host
/// that may present it, the chat that reads their answer, and their own terminal.
fn card_entries(
    request: &Value,
    config: &AuthConfig,
    here: &str,
    intercepted: bool,
    host: Option<(String, String)>,
) -> Vec<Value> {
    let id = text_of(request, "id");
    let pending = request["state"] == "pending";
    let unavailable = host_unavailable(request, config, intercepted);
    let chat_reason = chat_unavailable_reason(request, config, here);
    let mut entries = Vec::new();
    if let Some((approve, deny)) = host {
        entries.push(json!({
            "via":"host","available":pending && unavailable.is_none(),
            "reason":if pending { unavailable.unwrap_or_default() } else { "" },
            "approve":approve,"deny":deny,
        }));
    }
    entries.push(json!({
        "via":"chat","available":pending && chat_reason.is_empty(),"reason":chat_reason,
        "approve":format!("{} once", auth::answer_for(request)),
        "deny":format!("deny {id}"),
    }));
    entries.push(json!({
        "via":"terminal","available":pending,"reason":"",
        "approve":format!("harness auth {}", auth::answer_for(request)),
        "deny":format!("harness auth deny {id}"),
    }));
    entries
}

/// The list as the human and a trusted client meet it: every option with the repository it
/// belongs to, the action it is about, the binding that names it, and the ways it can be
/// confirmed. An option that is answered shows what it became; one that was used shows that its
/// approval is spent and what became of the original action.
fn list_card(record: &Value, here: &str) -> Result<Value> {
    let config = config::load_engineer()?;
    let list_id = text_of(record, "id");
    let mut options = Vec::new();
    let mut waits = false;
    let mut granted = false;
    for option in record["options"].as_array().into_iter().flatten() {
        let id = text_of(option, "id");
        let number = option["number"].as_u64().unwrap_or_default();
        let request = match auth::get_request(&id) {
            Ok(request) => request,
            // A request that is gone is not waiting, and nothing can answer it.
            Err(_) => {
                options.push(json!({
                    "number":number,"id":id,"project":option["project"],
                    "binding":option["binding"],"state":"gone","next":"stop","entries":[],
                }));
                continue;
            }
        };
        let state = text_of(&request, "state");
        let intercepted = intercepted_command(&request);
        let unavailable = host_unavailable(&request, &config.auth, intercepted);
        let red = auth::red(&request);
        let next = match state.as_str() {
            "pending" => {
                waits = true;
                if unavailable.is_none() && !red {
                    "host_choice"
                } else {
                    "no_trusted_host"
                }
            }
            "needs-plan" => "plan",
            "approved" => {
                granted = true;
                "retry_exact_action"
            }
            "used" => {
                granted = true;
                "no_replay"
            }
            _ => "stop",
        };
        let mut entries = card_entries(
            &request,
            &config.auth,
            here,
            intercepted,
            Some((
                format!("harness auth codex-reply-list {list_id} --answer {number}=approve --binding {}", text_of(option, "binding")),
                format!("harness auth codex-reply-list {list_id} --answer {number}=deny --binding {}", text_of(option, "binding")),
            )),
        );
        // A red line takes its target typed in its own card: a list entry cannot name it for the human.
        if red {
            if let Some(host) = entries.iter_mut().find(|entry| entry["via"] == "host") {
                host["available"] = json!(false);
                host["reason"] = json!("a red line is approved in its own card `harness auth codex <id>`, by typing its target");
            }
        }
        let mut item = json!({
            "number":number,"id":id,"project":option["project"],
            "repository":text_of(option, "project").split_once('@').map(|(_, place)| place.to_string()).unwrap_or_default(),
            "scenario":request["scenario"],"scope":request["scope"],
            "what":request["what"],"command":request["command"],
            "binding":option["binding"],"state":state,"next":next,
            "decided":request["decided"],"via":request["via"],"once":request["once"],
            "unavailable":unavailable,"entries":entries,
            "action_result":auth::action_result(&request),
            "summary":format!("{} — {}: {}", auth::project_name(&text_of(option, "project")), text_of(&request, "scenario"), text_of(&request, "what")),
        });
        if let Some(expires) = auth::approval_deadline(&request) {
            item["expires"] = json!(expires);
        }
        if auth::red(&request) {
            item["level"] = json!(auth::RED);
            item["target"] = json!(auth::target_of(&request));
        }
        options.push(item);
    }
    let mut card = json!({
        "version":1,"list":list_id,"binding":record["binding"],"created":record["created"],
        "options":options,
    });
    // What is still unhandled: the options that wait for an answer nobody gave yet.
    let unhandled: Vec<Value> = card["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["state"] == "pending")
        .map(|item| json!({"number":item["number"],"id":item["id"]}))
        .collect();
    card["unhandled"] = json!(unhandled);
    card["waits"] = json!(waits);
    card["granted"] = json!(granted);
    Ok(card)
}

/// The exit code of a list: it waits while an option waits, and it has nothing to grant when
/// every option was answered.
fn list_exit(card: &Value) -> i32 {
    if card["waits"].as_bool().unwrap_or(false) {
        auth::EXIT_ASK
    } else if card["granted"].as_bool().unwrap_or(false) {
        auth::EXIT_ALLOW
    } else {
        auth::EXIT_DENY
    }
}

/// The list of what waits, as a trusted client reads it: every pending request of every
/// repository, numbered and bound to the action it shows. A list already read keeps the
/// numbers, repositories and bindings it was shown with; reading it again reports what
/// happened to each option since.
fn cmd_auth_codex_list(args: &Args) -> Result<i32> {
    let id = args.first("");
    let here_opt = maybe_project();
    let here = here_opt
        .as_ref()
        .map(|project| auth::project_key(Some(project)))
        .unwrap_or_default();
    let record = if id.is_empty() {
        auth::record_list()?
    } else {
        auth::list(&id)?
    };
    let card = list_card(&record, &here)?;
    say(&card.to_string());
    Ok(list_exit(&card))
}

/// The human's answer to one numbered option of a list, bound to the option that was shown. A
/// registered host only: an agent cannot answer its own question.
fn cmd_auth_codex_reply_list(args: &Args) -> Result<i32> {
    let via = crate::commands::human("Answering an approval list")?;
    let list_id = args.first("");
    let answer = args.opt("answer");
    let (number, choice) = answer.split_once('=').ok_or_else(|| {
        HarnessError::refused(
            "an answer names one option of the list: <number>=approve or <number>=deny",
        )
    })?;
    let number: u64 = number
        .trim()
        .parse()
        .map_err(|_| HarnessError::refused(format!("{answer} is not an option of the list")))?;
    let approve = match choice.trim() {
        "approve" => true,
        "deny" => false,
        other => {
            return Err(HarnessError::refused(format!(
                "{other} is neither approve nor deny"
            )))
        }
    };
    let record = auth::list(&list_id)?;
    let option = record["options"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|option| option["number"].as_u64() == Some(number))
        .cloned()
        .ok_or_else(|| HarnessError::refused(format!("list {list_id} has no option {number}")))?;
    if via != "channel:codex" || text_of(&option, "binding") != args.opt("binding") {
        return Err(HarnessError::refused(
            "untrusted Codex host or stale action binding",
        ));
    }
    let result = auth::answer_list_item(
        &list_id,
        number,
        args.opt("binding"),
        approve,
        &via,
        args.opt("target"),
    );
    let here_opt = maybe_project();
    let here = here_opt
        .as_ref()
        .map(|project| auth::project_key(Some(project)))
        .unwrap_or_default();
    let card = list_card(&auth::list(&list_id)?, &here)?;
    // A concurrent delivery may already have resolved the option: then the receipt is the answer.
    let state = card["options"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["number"].as_u64() == Some(number))
        .map(|item| text_of(item, "state"))
        .unwrap_or_default();
    if state == "pending" {
        result?;
    }
    say(&card.to_string());
    Ok(match state.as_str() {
        "approved" | "used" => auth::EXIT_ALLOW,
        "pending" | "needs-plan" => auth::EXIT_ASK,
        _ => auth::EXIT_DENY,
    })
}

fn publication_prompt(action: &Value, head: &str) -> Result<String> {
    let what = action["what"].as_str().unwrap_or_default();
    if action["origin"] != "declared"
        || action["scenario"] != "publish"
        || !matches!(action["command"].as_str(), None | Some(""))
        || what.trim().is_empty()
        || what.len() > 300
        || !what.bytes().all(|b| (32..=126).contains(&b))
        || head.len() != 40
        || !head.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(HarnessError::refused("Unsupported desktop publication"));
    }
    Ok(format!(
        "仅批准一次发布？\n{}\n\n{}\n\n{}\n\nHEAD {}\n项目 {}\n\n输入目标名以确认：{}",
        action["id"].as_str().unwrap_or_default(),
        what,
        action["plan"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        head,
        action["project"].as_str().unwrap_or_default(),
        action["target"].as_str().unwrap_or_default()
    ))
}

// The caller can request a prompt, never supply the decision. Keep untrusted
// request text out of AppleScript source and never interpret a cancelled dialog.
fn desktop_publication(action: &Value, root: &std::path::Path) -> Result<Option<(String, String)>> {
    if !cfg!(target_os = "macos")
        || !config::load_engineer()?.auth.chat_approval
        || crate::commands::is_agent()
    {
        return Err(HarnessError::refused(
            "No interactive macOS approval available",
        ));
    }
    let output = std::process::Command::new("/usr/bin/git")
        .current_dir(root)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()?;
    if !output.status.success() {
        return Err(HarnessError::refused("Cannot read HEAD"));
    }
    let head = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let message = publication_prompt(action, &head)?;
    let script = r#"on run argv
        set reply to display dialog (item 1 of argv) with title "Harness · Codex" default answer "" buttons {"取消", "批准一次"} default button 1 cancel button 1 giving up after 180
        if not (gave up of reply) and (button returned of reply is "批准一次") then return "accepted " & (text returned of reply)
        return "dismissed"
    end run"#;
    let answer = std::process::Command::new("/usr/bin/osascript")
        .env_clear()
        .args(["-e", script, &message])
        .output()?;
    if !answer.status.success() && !String::from_utf8_lossy(&answer.stderr).contains("(-128)") {
        return Err(HarnessError::refused("macOS dialog unavailable"));
    }
    let said = String::from_utf8_lossy(&answer.stdout).into_owned();
    Ok(said
        .strip_prefix("accepted ")
        .filter(|_| answer.status.success())
        .map(|typed| (head, typed.trim().to_string())))
}

fn cmd_auth_codex(args: &Args) -> Result<i32> {
    let here = project()?;
    let id = args.first("");
    let displayed = auth::get_request(&id)?;
    let mut card = codex_card(&displayed, &here)?;
    if args.path == "auth codex-dialog" && card["state"] == "pending" {
        // The dialog names the HEAD of the checkout that filed the request, never the pinned
        // root's: pushing another worktree's commit would not be the commit shown.
        let checkout = card["action"]["checkout"].as_str().unwrap_or_default();
        let root = paths::checkout_root(&here, checkout)
            .ok_or_else(|| HarnessError::refused("Cannot locate the requesting checkout"))?;
        if let Some((head, typed)) = desktop_publication(&card["action"], &root)? {
            auth::decide_checked(
                &id,
                true,
                "macos-dialog",
                true,
                &format!("HEAD {head}"),
                false,
                &auth::project_key(Some(&here)),
                &typed,
                Some(&displayed),
            )?;
            card = codex_card(&auth::get_request(&id)?, &here)?;
            card["displayed_head"] = json!(head);
        }
    }
    if args.path == "auth codex-reply" {
        let via = crate::commands::human("Answering a Codex card")?;
        if via != "channel:codex" || card["binding"] != args.opt("binding") {
            return Err(HarnessError::refused(
                "untrusted Codex host or stale action binding",
            ));
        }
        if card["next"] == "host_choice" {
            let approve = args.given("choice") == Some("approve");
            let result = auth::decide_checked(
                &id,
                approve,
                &via,
                true,
                "",
                false,
                &auth::project_key(Some(&here)),
                args.opt("target"),
                Some(&displayed),
            );
            // A concurrent delivery may already have resolved the request.
            card = codex_card(&auth::get_request(&id)?, &here)?;
            if card["state"] == "pending" {
                result?;
            }
        }
    }
    say(&card.to_string());
    Ok(match card["state"].as_str() {
        Some("approved") => auth::EXIT_ALLOW,
        Some(auth::PENDING | auth::NEEDS_PLAN) => auth::EXIT_ASK,
        _ => auth::EXIT_DENY,
    })
}

pub fn cmd_auth_show(args: &Args) -> Result<i32> {
    let request = auth::get_request(&args.first(""))?;
    if args.flag("json") {
        say_json(
            snapshot::REQUEST,
            vec![("request", snapshot::request(&request))],
        )?;
        return Ok(auth::exit_code(&text_of(&request, "state")));
    }
    say(&request_within(&request, usize::MAX));
    let task = text_of(&request, "task");
    say(&format!(
        "Project: {}{}",
        auth::project_name(&text_of(&request, "project")),
        if task.is_empty() {
            String::new()
        } else if !text_of(&request, "assistance").is_empty() {
            format!(
                "  assistance: {}",
                crate::team::features::receiver::describe(&crate::paths::home(), &task)
            )
        } else {
            format!("  task: {}", tasks::named_reference(&task))
        }
    ));
    let reason = auth::reason_of(&request);
    if !reason.is_empty() {
        say(&format!("Why it asks: {}", reason));
    }
    let command = text_of(&request, "command");
    if !command.is_empty() {
        say(&format!("Command: {}", command));
    }
    for line in auth::plan_lines(&request)
        .into_iter()
        .chain(auth::in_full(&request))
    {
        say(&line);
    }
    say(&format!(
        "Asked: {}  ({})",
        text_of(&request, "created"),
        text_of(&request, "origin")
    ));
    let decided = text_of(&request, "decided");
    if !decided.is_empty() && request["external_merge_observation"] == true {
        say(&format!("Observed: {decided}"));
    } else if !decided.is_empty() && request["implicit_denial"] == true {
        say(&format!("Stopped: {decided} (terminal default)"));
    } else if !decided.is_empty() {
        say(&format!(
            "Answered: {} via {}{}",
            decided,
            if text_of(&request, "via").is_empty() {
                "?".to_string()
            } else {
                text_of(&request, "via")
            },
            if field_is_true(&request, "once") {
                " (once)"
            } else {
                ""
            }
        ));
        let via = text_of(&request, "via");
        if !via.is_empty() && via != "asker" {
            say(&format!("Answered by: {}", approver_text(&request)));
        }
    }
    let note = text_of(&request, "note");
    if !note.is_empty() {
        say(&format!("Note: {}", note));
    }
    if text_of(&request, "state") == "expired" {
        say(expiry_guidance(&request));
    }
    Ok(auth::exit_code(&text_of(&request, "state")))
}

fn field_is_true(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .map(|found| !found.is_null() && found.as_bool() != Some(false))
        .unwrap_or(false)
}

fn plan_help(request: &Value) {
    if auth::remote_of(request).is_empty() {
        say(&format!(
            "On a red line, and the human has not been asked yet: {}",
            request_line(request)
        ));
        say("  first say what it affects and how it is undone:");
    } else {
        say(&format!(
            "{} {}",
            request_line(request),
            crate::hooks::plan_first(request)
        ));
    }
    say(&format!("  {}", crate::hooks::plan_command(request)));
}

pub(crate) fn approval_route(answer: &str) {
    if crate::hooks::chat_unavailable().is_none() {
        if std::env::var_os("CODEX_THREAD_ID").is_some() {
            if let Some(warning) = crate::integrations::codex_prompt_warning() {
                say(&format!(
                    "  Use a registered approval form if available. {warning}"
                ));
                return;
            }
        }
        say(&format!("  Use a registered approval form if available. Otherwise ask the human to send only the following line. Show it on its own line without backticks:\n{answer}"));
    } else {
        say(&format!(
            "  Chat unavailable. The human can run `harness auth {answer}` in their own terminal."
        ));
    }
}

pub(crate) fn approval_help(request: &Value) {
    if text_of(request, "state") == auth::NEEDS_PLAN {
        return plan_help(request);
    }
    say(&format!("Waiting for the human: {}", request_line(request)));
    if request["origin"] == "contract" {
        if let Some(through) = maybe_project().and_then(|p| auth::shared_notice(&p, request)) {
            say(&crate::contract::shared_wait(
                &text_of(request, "id"),
                through,
            ));
            return;
        }
    }
    if approval_agent() {
        if let Some(project) = maybe_project() {
            if let Some(hint) = crate::distillation::approval::quiet_wait(&project, request) {
                say(&hint);
                return;
            }
            if request["state"] == auth::PENDING && request["origin"] == "declared" {
                let command = text_of(request, "command");
                let local = request["project"] == auth::project_key(Some(&project))
                    && request["checkout"] == paths::checkout(&project.root)
                    && request["fingerprint"] == auth::fingerprint(&command);
                if let Some(hint) = crate::distillation::approval::advice(
                    &project,
                    &text_of(request, "scenario"),
                    &text_of(request, "scope"),
                    &text_of(request, "task"),
                    if local { &command } else { "" },
                    &text_of(request, "fingerprint"),
                    None,
                ) {
                    say(&hint);
                }
            }
        }
    }
    if !field_is_true(request, "notified") && text_of(request, "origin") != "native" {
        say("  nobody was notified (no notification channel is set up): say in your reply that it is waiting");
    }
    let id = text_of(request, "id");
    let answer = auth::answer_for(request);
    if request["origin"] == "contract" {
        if crate::hooks::chat_approval_enabled() {
            say(&format!("  Use present_request in the current client if available. Otherwise read `harness auth codex {id}` for the chat reply. Verify the receipt before retrying."));
        } else {
            say(&format!("  Read `harness auth codex {id}` for the available decision route. Verify the receipt before retrying."));
        }
        return;
    } else if std::env::var_os("CODEX_THREAD_ID").is_some() && crate::hooks::chat_approval_enabled()
    {
        say(&format!("  {}", crate::hooks::codex_form_first(&id)));
    }
    approval_route(&answer);
    say("  then do exactly what was asked about; until then continue with work that does not need it");
    say(&format!(
        "  `harness auth wait {id} --timeout 15m` blocks until they answer"
    ));
}

fn expiry_guidance(request: &Value) -> &'static str {
    match text_of(request,"via").as_str(){
        "" | "asker" => "Nobody answered in time. Still needed? Ask again; otherwise take the route that can be undone.",
        _ => "The approval expired. Check the result before asking again. This receipt grants no further action.",
    }
}

fn report_wait(request: &Value) -> i32 {
    let id = request_line(request);
    let state = text_of(request, "state");
    match state.as_str() {
        auth::NEEDS_PLAN => plan_help(request),
        "approved" => say(&format!(
            "Approved: {}. {}",
            id,
            auth::retry_guidance(request)
        )),
        "denied" | "unconfirmed" => say(&format!(
            "Denied: {}. Do not do it; take another route.",
            id
        )),
        "pending" => say(&format!(
            "Still waiting: {}. Continue with other work or take the route that can be undone.",
            id
        )),
        "used" => say(&format!(
            "Already used: {id}. Check the execution result. This receipt cannot be reused."
        )),
        "expired" => say(&format!("{id}. {}", expiry_guidance(request))),
        other => say(&format!(
            "{} is {}: there is no approval to act on. Ask again if it is still needed.",
            id, other
        )),
    }
    auth::exit_code(&state)
}

// Advice is scoped to the agent's plain text output. Never append it to a
// request record, notification, decision card or machine-readable answer.
fn approval_agent() -> bool {
    crate::commands::is_agent() || !auth::agent_origin().is_empty()
}

fn cmd_auth_replay(args: &Args) -> Result<i32> {
    let report = crate::distillation::approval::report(&project()?, args.flag("everywhere"))?;
    say(&util::json_text(&report)?);
    Ok(EXIT_OK)
}

pub fn cmd_auth_request(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let scenario = args.first("");
    let label = args.opt("scope").trim().to_string();
    if !label.is_empty()
        && (label.contains('*')
            || label.contains('#')
            || label.chars().count() > 80
            || !word_character().is_match(&label))
    {
        bail!(
            "--scope is a short name for what is targeted (a host, a recipient, a package), without \
             `*` or `#`. How wide an approval reaches is the human's to say."
        );
    }
    let mut task = task_arg(args)?;
    if task.is_empty() {
        let focus = project
            .as_ref()
            .and_then(|project| tasks::focused_in(&project.root));
        task = focus.map(|task| task.id).unwrap_or_default();
    }
    let scope = {
        use regex::Regex as StdRegex;
        static SPACES: OnceLock<StdRegex> = OnceLock::new();
        SPACES
            .get_or_init(|| StdRegex::new(r"\s+").expect("a whitespace pattern"))
            .replace_all(&label, "-")
            .into_owned()
    };
    let what = util::one_line(args.opt("what"), 300);
    let mut prepared = None;
    let agent = approval_agent();
    if scenario == "shared-change" && !args.opt("command").is_empty() && agent {
        if let Some(project) = project.as_ref() {
            prepared = auth::prepare_merge(
                project,
                &scope,
                args.opt("command"),
                &what,
                &task,
                &session(),
                !args.opt("wait").is_empty(),
            )?;
        }
    }
    let (request, status) = match prepared {
        Some((request, status)) if status == "preflight" => {
            say(&text_of(&request, "hint"));
            return Ok(auth::EXIT_ASK);
        }
        Some((request, status)) if status == "approved" => {
            if !args.opt("wait").is_empty() {
                return wait_for(&text_of(&request, "id"), args.opt("wait"));
            }
            say(&format!(
                "The existing receipt ({}) is reserved for the tool gate. Do not ask again. {}",
                text_of(&request, "id"),
                auth::retry_guidance(&request)
            ));
            return Ok(auth::EXIT_ASK);
        }
        Some(pair) => pair,
        // The tripwires read the command an agent names before anyone is asked.
        None if agent && !args.opt("command").trim().is_empty() => {
            match auth::declared_command(&scenario, args.opt("command")) {
                Some(pair) => pair,
                None => auth::agent_declaration(
                    project.as_ref(),
                    &scenario,
                    &scope,
                    &what,
                    args.opt("command"),
                    &task,
                    &session(),
                )?,
            }
        }
        None if agent => auth::agent_declaration(
            project.as_ref(),
            &scenario,
            &scope,
            &what,
            args.opt("command"),
            &task,
            &session(),
        )?,
        None => file_request(
            project.as_ref(),
            &scenario,
            &scope,
            &what,
            args.opt("command"),
            "",
            "declared",
            &task,
            &session(),
        )?,
    };
    if status == "unchecked" {
        say(&text_of(&request, "hint"));
        return Ok(match text_of(&request, "action").as_str() {
            auth::ALLOW => auth::EXIT_ALLOW,
            auth::DENY => auth::EXIT_DENY,
            _ => auth::EXIT_ASK,
        });
    }
    if status == auth::DENY {
        say(&text_of(&request, "reason"));
        return Ok(auth::EXIT_DENY);
    }
    if status == "granted" {
        say(&format!(
            "Go: a standing grant ({}) covers {}/{}.",
            text_of(&request, "grant"),
            text_of(&request, "scenario"),
            text_of(&request, "scope")
        ));
        return Ok(auth::EXIT_ALLOW);
    }
    if status == "approved" {
        if request["left_for_command"] == true {
            say(&format!(
                "Go: the human already approved this merge ({}). Run the command: the tool gate \
                 spends that approval.",
                text_of(&request, "id")
            ));
        } else {
            say(&format!(
                "Go: the human approved this ({}). The approval is now used.",
                text_of(&request, "id")
            ));
        }
        return Ok(auth::EXIT_ALLOW);
    }
    if !args.opt("wait").is_empty() {
        return wait_for(&text_of(&request, "id"), args.opt("wait"));
    }
    approval_help(&request);
    Ok(auth::EXIT_ASK)
}

pub fn cmd_auth_audit(args: &Args) -> Result<i32> {
    let project = project()?;
    let switch = args.first("");
    if !switch.is_empty() {
        audit::switch(&project, &switch, &crate::commands::work::human_word(args)?)?;
    }
    let state = match (audit::on(&project), audit::said(&project)) {
        (on, Some((_, by))) => {
            format!(
                "{} (switched {})",
                if on { "on" } else { "off" },
                if by.is_empty() { "by the agent" } else { &by }
            )
        }
        (true, None) => "on (project policy)".to_string(),
        (false, None) => {
            "off. `harness auth audit on`, or `[audit] on = true` in project.toml, starts it"
                .to_string()
        }
    };
    if !switch.is_empty() {
        say(&format!("Audit: {state}"));
        return Ok(EXIT_OK);
    }
    let task = if args.opt("task").is_empty() {
        String::new()
    } else {
        tasks::resolve(args.opt("task"))?.id
    };
    let mut entries = audit::entries(&project, &task);
    if !args.opt("reason").is_empty() {
        entries.retain(|entry| entry["reason"] == args.opt("reason"));
    }
    if args.flag("json") {
        say(&util::json_text(&json!(entries))?);
        return Ok(EXIT_OK);
    }
    say(&format!("Audit: {state}"));
    if let Some((count, at, why)) = audit::failed(&project) {
        say(&format!(
            "! {count} entries could not be written, last {at}: {why}"
        ));
    }
    let mut heading = String::new();
    for (reason, what, times, last) in audit::grouped(&entries) {
        if reason != heading {
            say(&match reason.as_str() {
                "unmatched" => "unmatched: no rule knows this program".to_string(),
                "judged" => {
                    "judged: a rule knows the program and does not ask about this use".to_string()
                }
                "exempt" => "exempt: let through by a rule of the human's".to_string(),
                "granted" => "granted: a standing grant covered it".to_string(),
                "approved" => "approved: the human said yes to it".to_string(),
                other => other.to_string(),
            });
            heading = reason;
        }
        say(&format!("  {times:>4}x  {what}  (last {last})"));
    }
    Ok(EXIT_OK)
}

pub fn cmd_auth_wait(args: &Args) -> Result<i32> {
    wait_for(&args.first(""), args.opt("timeout"))
}

/// Wait for the answer to a request: as long as asked for, and an agent no longer than its time mode allows
/// from when the request was filed.
fn wait_for(id: &str, asked: &str) -> Result<i32> {
    let project = maybe_project();
    let left = crate::waits::left(project.as_ref(), &auth::get_request(id)?)?;
    let zero = util::time_delta(0)?;
    let asked = if asked.is_empty() {
        left
    } else {
        util::parse_duration(asked)?.max(zero)
    };
    let capped = asked > left && !auth::agent_origin().is_empty();
    let span = if capped { left } else { asked };
    let request = auth::wait(id, span.to_std().unwrap_or_default(), 2.0)?;
    let code = report_wait(&request);
    if capped && text_of(&request, "state") == auth::PENDING {
        say(&format!(
            "The time to wait is over. {}",
            crate::waits::way_out(&request)
        ));
    }
    Ok(code)
}

fn announce(outcome: &Outcome) {
    let request = &outcome.request;
    let emergency = text_of(request, "emergency");
    if !emergency.is_empty() {
        let freeze = request
            .get("freeze")
            .and_then(|marker| marker.get("sentence"))
            .and_then(Value::as_str)
            .unwrap_or("change freeze");
        say(&format!(
            "Emergency exception during {}: recorded with reason \"{}\". It is single-use and does not count towards a standing grant.",
            freeze, emergency
        ));
    }
    if !outcome.also.is_empty() {
        say(&outcome.also_text());
    }
    if outcome.grant.is_object() {
        let grant = &outcome.grant;
        say(&format!(
            "Standing grant {}: {} / {} in project {} no longer asks ({}). It covers {}:",
            text_of(grant, "id"),
            text_of(grant, "scenario"),
            text_of(grant, "scope"),
            auth::project_name(&text_of(grant, "project")),
            text_of(grant, "note"),
            auth::reach(grant)
        ));
        say(&format!(
            "  {}",
            util::one_line(&text_of(grant, "what"), 160)
        ));
        say(&format!(
            "Revoke: `harness auth revoke {}`.",
            text_of(grant, "id")
        ));
    } else if outcome.threshold != 0 && !field_is_true(request, "once") {
        say(&format!(
            "{} of {} approvals in a row of the same thing ({} / {}); at {} it becomes a standing \
             grant covering {} (approve with --once to keep it out of the count).",
            outcome.streak,
            outcome.threshold,
            text_of(request, "scenario"),
            text_of(request, "scope"),
            outcome.threshold,
            auth::scope_reach(&text_of(request, "scenario"), &text_of(request, "scope"))
        ));
    }
}

pub fn cmd_auth_plan(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let evidence = args.opt("evidence").trim().to_string();
    if !evidence.is_empty() {
        let Some(project) = project.as_ref() else {
            bail!("--evidence names a check of a project, and this is not one");
        };
        crate::evidence::load_anywhere(project, &evidence)?;
    }
    let rehearsal = match args.opt("rehearsal").trim() {
        "" => None,
        run => Some(crate::far::rehearsal(
            project.as_ref(),
            &auth::get_request(&args.first(""))?,
            run,
        )?),
    };
    let request = auth::plan(
        project.as_ref(),
        &args.first(""),
        args.opt("impact"),
        args.opt("rollback"),
        args.opt("no_rollback"),
        &evidence,
        rehearsal,
        args.opt("no_rehearsal"),
    )?;
    for line in auth::plan_lines(&request) {
        say(&line);
    }
    approval_help(&request);
    Ok(auth::EXIT_ASK)
}

/// The request `--shown` names, or none without the option. An answer given on a screen is an answer
/// to what the screen said, and to nothing else that has the same id by now.
fn as_shown(args: &Args) -> Result<Option<Value>> {
    let digest = args.opt("shown");
    if digest.is_empty() {
        return Ok(None);
    }
    let request = auth::get_request(&args.first(""))?;
    if text_of(&request, "state") != auth::PENDING
        || snapshot::request(&request)["digest"] != digest
    {
        return Err(HarnessError::refused(
            "the request is not the one that was shown any more; read it again",
        ));
    }
    Ok(Some(request))
}

/// Desktop may request this system prompt but cannot answer it. No caller-supplied
/// script, button labels, channel name, or stdin response participates in enrollment.
pub fn enable_desktop_channel() -> Result<()> {
    if crate::commands::is_agent() || !auth::agent_origin().is_empty() {
        return Err(HarnessError::refused(
            "only the person using this Mac can enable Desktop",
        ));
    }
    #[cfg(target_os = "macos")]
    {
        let reply = ChildCommand::new("/usr/bin/osascript")
            .args(["-e", r#"button returned of (display dialog "允许 Harness Desktop 代表你提交审批、验收和团队操作？同一用户下的本地程序也可能使用此通道。此操作不会批准任何待办。\n\nAllow Desktop to relay your approvals, acceptance and team actions? Other programs running as you may also use this channel. No pending action will be approved." with title "Harness Desktop" buttons {"取消 / Cancel", "允许 / Allow"} default button 1 cancel button 1 with icon caution giving up after 45)"#])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|error| HarnessError::new(error.to_string()))?;
        if !reply.status.success() || reply.stdout != "允许 / Allow\n".as_bytes() {
            return Err(HarnessError::refused("Desktop authorization cancelled"));
        }
        let mut names = config::load_engineer()?.auth.channels;
        if !names.iter().any(|name| name == "desktop") {
            names.push("desktop".to_string());
            config::set_value(&paths::engineer_config(), "auth", "channels", &json!(names))?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    Err(HarnessError::refused(
        "native enrollment currently requires macOS",
    ))
}

/// Who may pass on the human's answers. Only their own terminal says so: a channel cannot vouch for
/// another one.
pub fn cmd_auth_channel(args: &Args) -> Result<i32> {
    if crate::commands::human("Choosing who may pass on your answers")? != "tty" {
        return Err(HarnessError::refused("run this in your own terminal"));
    }
    let name = args.first("").trim().to_string();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("a channel's name is letters, digits, - and _");
    }
    let mut names = config::load_engineer()?.auth.channels;
    names.retain(|known| *known != name);
    if !args.flag("remove") {
        names.push(name.clone());
    }
    config::set_value(&paths::engineer_config(), "auth", "channels", &json!(names))?;
    say(&if args.flag("remove") {
        format!("Answers through {name} no longer count.")
    } else {
        format!(
            "Answers through {name} count as yours from now on. Undo: `harness auth channel {name} --remove`."
        )
    });
    Ok(EXIT_OK)
}

pub fn cmd_auth_approve(args: &Args) -> Result<i32> {
    let via = crate::commands::human("Approving")?;
    if args.flag("once") && args.flag("always") {
        bail!("--once and --always contradict each other");
    }
    let reconsider = args.flag("reconsider");
    let shown = if reconsider {
        if via != "tty" || args.flag("always") || !args.opt("shown").is_empty() {
            return Err(HarnessError::refused(
                "reconsider only in your own terminal, without --always or --shown",
            ));
        }
        let old = auth::get_request(&args.first(""))?;
        if old["state"] != "denied" || args.positionals.get(1).is_none() {
            bail!("--reconsider requires a denied request and its target");
        }
        Some(old)
    } else {
        as_shown(args)?
    };
    let outcome = auth::decide_checked(
        &args.first(""),
        true,
        &via,
        reconsider || args.flag("once"),
        args.opt("note"),
        args.flag("always"),
        "",
        args.positionals.get(1).map(String::as_str).unwrap_or(""),
        shown.as_ref(),
    )?;
    say(&format!(
        "Approved {} ({})",
        util::one_line(&text_of(&outcome.request, "what"), 100),
        args.first("")
    ));
    say(&format!(
        "It covers {} (scope {}).",
        auth::request_reach(&outcome.request),
        text_of(&outcome.request, "scope")
    ));
    say(&auth::retry_guidance(&outcome.request));
    announce(&outcome);
    Ok(EXIT_OK)
}

pub fn cmd_auth_deny(args: &Args) -> Result<i32> {
    let via = crate::commands::human("Denying")?;
    let shown = as_shown(args)?;
    let outcome = auth::decide_checked(
        &args.first(""),
        false,
        &via,
        false,
        args.opt("note"),
        false,
        "",
        "",
        shown.as_ref(),
    )?;
    say(&format!(
        "Denied {} ({})",
        util::one_line(&text_of(&outcome.request, "what"), 100),
        args.first("")
    ));
    if !outcome.also.is_empty() {
        say(&outcome.also_text());
    }
    Ok(EXIT_OK)
}

/// The agent takes its own request back. No human gate: the Python deliberately leaves this to
/// whoever asked (see `tests/test_auth.py::WithdrawTest`), and the golden `auth/withdraw` cases
/// record it.
pub fn cmd_auth_withdraw(args: &Args) -> Result<i32> {
    let request = auth::withdraw(&args.first(""), args.opt("why"))?;
    say(&format!(
        "Withdrawn {} ({})",
        util::one_line(&text_of(&request, "what"), 100),
        args.first("")
    ));
    if !text_of(&request, "overtime").is_empty() && request.get("told") == Some(&json!(false)) {
        say("No notification channel is set up: tell the human in your reply that nobody answered, and what you did instead.");
    }
    say("Record the route you took in the handoff: `harness checkpoint -m \"...\"`.");
    Ok(EXIT_OK)
}

pub fn cmd_auth_grants(_args: &Args) -> Result<i32> {
    let listed = auth::grants(None)?;
    if listed.is_empty() {
        let auto_after = auth::load_policy(None, false).auto_after;
        say(&format!(
            "No standing grants. They appear after {} approvals in a row of exactly the same thing, \
             or with `harness auth grant`.",
            if auto_after == 0 {
                "no number of".to_string()
            } else {
                auto_after.to_string()
            }
        ));
    }
    let policy = auth::load_policy(maybe_project().as_ref(), false);
    for grant in &listed {
        let reach = if !policy.honours(grant) {
            "not honoured: a red line asks every time".to_string()
        } else if auth::for_incident(grant) {
            format!(
                "exactly this, only while an incident is declared ({})",
                auth::reach(grant)
            )
        } else {
            auth::reach(grant)
        };
        let suspended = crate::freeze::active(
            &policy.freezes,
            util::now(),
            &text_of(grant, "scenario"),
            &text_of(grant, "scope"),
        );
        let reach = match suspended {
            Some(window) => format!("suspended by {}", window.sentence()),
            None => reach.to_string(),
        };
        let note = text_of(grant, "note");
        let expires = text_of(grant, "expires");
        say(&format!(
            "{} {}/{} project={} [{}: {}] used {} time(s){}{}",
            text_of(grant, "id"),
            text_of(grant, "scenario"),
            if text_of(grant, "scope").is_empty() {
                auth::WILDCARD.to_string()
            } else {
                text_of(grant, "scope")
            },
            auth::project_name(&if text_of(grant, "project").is_empty() {
                auth::WILDCARD.to_string()
            } else {
                text_of(grant, "project")
            }),
            text_of(grant, "source"),
            reach,
            py_number(&field_or_zero(grant, "uses")),
            if note.is_empty() {
                String::new()
            } else {
                format!(" — {}", note)
            },
            if expires.is_empty() {
                String::new()
            } else {
                format!(" — expires {}", expires)
            }
        ));
        let what = text_of(grant, "what");
        if !what.is_empty() {
            say(&format!("      {}", util::one_line(&what, 160)));
        }
    }
    let pending = auth::streaks()?;
    let mut keys: Vec<&String> = pending.keys().collect();
    keys.sort();
    for key in keys {
        let count = &pending[key];
        let mut parts = key.splitn(3, '|');
        let scenario = parts.next().unwrap_or_default();
        let project_id = parts.next().unwrap_or_default();
        let scope = parts.next().unwrap_or_default();
        say(&format!(
            "   in progress: {}/{} project={} — {} approval(s) in a row",
            scenario,
            scope,
            auth::project_name(project_id),
            count.as_i64().unwrap_or(0)
        ));
    }
    Ok(EXIT_OK)
}

fn field_or_zero(value: &Value, key: &str) -> Value {
    let found = value.get(key).cloned().unwrap_or(Value::Null);
    if found.is_null() {
        json!(0)
    } else {
        found
    }
}

pub fn cmd_auth_grant(args: &Args) -> Result<i32> {
    crate::commands::human("Granting")?;
    let project = maybe_project();
    let expires = if args.opt("expires").is_empty() {
        String::new()
    } else {
        util::iso(util::parse_when(args.opt("expires"), None)?)
    };
    let like = args.opt("like");
    let grant = if !like.is_empty() {
        if !args.opt("scenario").is_empty()
            || !args.opt("scope").is_empty()
            || !args.opt("project").is_empty()
            || args.flag("all_projects")
        {
            bail!(
                "--like copies what one request asked for; it takes no scenario, --scope or --project"
            );
        }
        auth::add_grant_for(
            "",
            "",
            "",
            args.opt("note"),
            &expires,
            like,
            args.flag("incident"),
        )?
    } else {
        let scenario = args.opt("scenario");
        if scenario.is_empty() {
            bail!(
                "name the scenario (`harness auth policy` lists them), or copy a request with --like \
                 <request id>"
            );
        }
        let where_holds = if args.flag("all_projects") {
            auth::WILDCARD.to_string()
        } else if !args.opt("project").is_empty() {
            args.opt("project").to_string() // a project by name: every checkout that calls itself that
        } else if let Some(project) = project.as_ref() {
            auth::project_key(Some(project))
        } else {
            bail!(
                "this directory is not an adopted repository: say where the grant holds with \
                 --project <id> or --all-projects"
            );
        };
        auth::add_grant_for(
            scenario,
            if args.opt("scope").is_empty() {
                auth::WILDCARD
            } else {
                args.opt("scope")
            },
            &where_holds,
            args.opt("note"),
            &expires,
            "",
            args.flag("incident"),
        )?
    };
    say(&format!(
        "Standing grant {}: {}/{} project={}{}",
        text_of(&grant, "id"),
        text_of(&grant, "scenario"),
        text_of(&grant, "scope"),
        auth::project_name(&text_of(&grant, "project")),
        if expires.is_empty() {
            String::new()
        } else {
            format!(" until {}", expires)
        }
    ));
    say(&format!("It covers {}.", auth::reach(&grant)));
    if text_of(&grant, "source") == "manual" {
        say("`harness auth grants` shows what has used it.");
    }
    Ok(EXIT_OK)
}

pub fn cmd_auth_revoke(args: &Args) -> Result<i32> {
    crate::commands::human("Revoking")?;
    let grant = auth::revoke(&args.first(""))?;
    say(&format!(
        "Revoked {} ({}/{}): it asks again from now on.",
        text_of(&grant, "id"),
        text_of(&grant, "scenario"),
        text_of(&grant, "scope")
    ));
    Ok(EXIT_OK)
}

/// `shlex.split`: words separated by spaces, quotes held together.
fn shlex_split(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                for inner in chars.by_ref() {
                    if inner == '\'' {
                        break;
                    }
                    current.push(inner);
                }
            }
            '"' => {
                in_word = true;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some(next) if matches!(next, '"' | '\\' | '$' | '`') => {
                                current.push(*next);
                                chars.next();
                            }
                            _ => current.push('\\'),
                        },
                        _ => current.push(inner),
                    }
                }
            }
            '\\' => {
                if let Some(inner) = chars.next() {
                    current.push(inner);
                }
                in_word = true;
            }
            _ => {
                current.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(current);
    }
    words
}

/// `harness auth packs list|show|apply`: scenario rule packs (issue #233). Listing and showing
/// write nothing; applying is the human's decision and only tightens `.harness/project.toml`.
pub fn cmd_auth_packs(args: &Args) -> Result<i32> {
    let action = args
        .positionals
        .first()
        .cloned()
        .unwrap_or_else(|| "list".to_string());
    match action.as_str() {
        "list" | "" => {
            let project = maybe_project();
            let root = project.as_ref().map(|project| project.root.clone());
            let suggestions = root
                .as_deref()
                .map(crate::packs::recommend)
                .unwrap_or_default();
            say("Rule packs (readable TOML of [[auth.rule]]; nothing is enabled until you run `harness auth packs apply <name>` yourself in your own terminal):");
            for pack in crate::packs::all() {
                let red = pack
                    .rules
                    .iter()
                    .filter(|rule| rule.level == auth::RED)
                    .count();
                say(&format!(
                    "  {:<9} {} rule(s), {} red line(s) — {}",
                    pack.name,
                    pack.rules.len(),
                    red,
                    pack.title
                ));
                if let Some(found) = suggestions.iter().find(|found| found.pack == pack.name) {
                    say(&format!("            {}", found.line()));
                }
            }
            say("");
            say("  `harness auth packs show <name>` prints the rules; `harness auth packs apply <name>` adds them (human only).");
            Ok(EXIT_OK)
        }
        "show" => {
            let name = args.positionals.get(1).cloned().unwrap_or_default();
            let Some(text) = crate::packs::render(&name) else {
                bail!(
                    "no rule pack named {} (have: {})",
                    if name.is_empty() { "''" } else { name.as_str() },
                    crate::packs::PACKS
                        .iter()
                        .map(|(name, _)| *name)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            };
            say(&text.trim_end().to_string());
            Ok(EXIT_OK)
        }
        "apply" => {
            crate::commands::human("Adding rule pack rules to .harness/project.toml")?;
            let name = args.positionals.get(1).cloned().unwrap_or_default();
            let project = crate::commands::maybe_project().ok_or_else(|| {
                crate::util::HarnessError::new(
                    "not inside an adopted repository: cd into one and run `harness init` first",
                )
            })?;
            let (added, message) = crate::packs::apply(&project, &name)?;
            say(&message);
            if !added.is_empty() {
                say("Next: review .harness/project.toml and commit it; `harness auth check -- <command>` shows what now asks.");
            }
            Ok(EXIT_OK)
        }
        other => bail!("unknown action '{other}' (use list, show <name> or apply <name>)"),
    }
}

pub fn cmd_auth_policy(args: &Args) -> Result<i32> {
    let mut code = 0;
    if args.flag("edit") {
        crate::commands::human("Editing the policy")?;
        let path = paths::policy_file();
        if !path.is_file() {
            util::atomic_write(&path, auth::POLICY_TEMPLATE, util::PRIVATE_MODE)?;
        }
        let editor = ["VISUAL", "EDITOR"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
            .unwrap_or_else(|| "vi".to_string());
        let words = shlex_split(&editor);
        if words.is_empty() {
            bail!("no editor to run: set VISUAL or EDITOR");
        }
        match ChildCommand::new(&words[0])
            .args(&words[1..])
            .arg(&path)
            .status()
        {
            Ok(status) => code = status.code().unwrap_or(1),
            Err(error) => bail!("{}: {}", words[0], error),
        }
        // The Python printed what is wrong with what was edited, and stopped there.
        let policy = auth::load_policy(maybe_project().as_ref(), true);
        for problem in &policy.problems {
            say(&format!("problem: {}", problem));
        }
        return Ok(code);
    }
    let project = maybe_project();
    let policy = auth::load_policy(project.as_ref(), true);
    say("What can be undone, and reaches nobody else meanwhile, is never asked about. Scenarios that are:");
    let mut names: Vec<&String> = policy.scenarios.keys().collect();
    names.sort();
    for name in names {
        let scenario = policy.scenario(name);
        let threshold = policy.threshold(name);
        let mode = policy.mode(name);
        let outcome = match mode.as_str() {
            auth::DENY => "never allowed".to_string(),
            auth::ALLOW => "never asked".to_string(),
            _ if policy.level_of(name, "", "") == auth::RED => {
                "a red line, asks every time".to_string()
            }
            _ => {
                if threshold != 0 {
                    format!("standing after {} approvals", threshold)
                } else {
                    "always asks (auto_after=0, approvals do not accumulate)".to_string()
                }
            }
        };
        let title = scenario
            .and_then(|table| table.get("title"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        say(&format!(
            "  {:<17} {:<5} {} — {}",
            name, mode, title, outcome
        ));
    }
    say(
        "Tripwires (a command must be covered for every one it trips; a standing grant made by \
         counting covers the same command, the same target or the whole rule, as marked):",
    );
    for rule in &policy.rules {
        let effect = auth::effect_of(&policy, rule);
        let scope = if rule.decision == auth::ALLOW {
            String::new()
        } else {
            format!("scope={} per {}", rule.scope, rule.standing)
        };
        let scenario = if rule.scenario.is_empty() {
            "-".to_string()
        } else {
            rule.scenario.clone()
        };
        say(&format!(
            "  {:<38} {:<17} {:<6} {}  [{}]",
            rule.id, scenario, effect, scope, rule.source
        ));
    }
    for entry in policy.reclassified() {
        say(&format!(
            "Off the red line: {} on {} — {}",
            entry.rule, entry.target, entry.reason
        ));
    }
    for window in &policy.freezes {
        let now = util::now();
        let state = if window.active_at(now) {
            "in force"
        } else if now >= window.until {
            "over"
        } else {
            "scheduled"
        };
        say(&format!(
            "Change freeze {} ({}): {} .. {} — {}",
            state,
            window.mode,
            util::iso(window.from),
            util::iso(window.until),
            window.reason
        ));
    }
    for problem in &policy.problems {
        say(&format!("problem: {}", problem));
    }
    say(&format!(
        "Tune it: `harness auth policy --edit` ({}).",
        paths::policy_file().display()
    ));
    Ok(code)
}

pub fn cmd_auth_check(args: &Args) -> Result<i32> {
    let mut words = remainder(args, "command");
    if words.first().map(String::as_str) == Some("--") {
        words.remove(0);
    }
    // One argument is a command line as it would be typed; several are the words of one command.
    let command = if words.len() == 1 {
        words[0].clone()
    } else {
        words
            .iter()
            .map(|word| shell::quote(word))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let tool = args.opt("tool");
    let path = args.opt("path");
    if command.is_empty() && path.is_empty() && tool.is_empty() {
        bail!("give a command after `--`, or --tool / --path");
    }
    let mut project = maybe_project();
    config::lenient(true); // a settings file that does not parse must not turn "would this ask?" into an error
    if let Some(project) = project.as_mut() {
        project.lenient = true;
    }
    let cwd = std::env::current_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default();
    let decision = auth::inspect(project.as_ref(), tool, &command, path, None, &cwd, None);
    let mut troubles: Vec<String> = Vec::new();
    if let Some(project) = project.as_ref() {
        let problem = project.problem();
        if !problem.is_empty() {
            troubles.push(problem);
        }
    }
    let problem = config::problem();
    if !problem.is_empty() {
        troubles.push(problem);
    }
    for trouble in troubles {
        eprintln!(
            "harness: cannot read {} — the accepted contract or the defaults were used",
            trouble
        );
    }
    if args.flag("json") {
        say(&auth::python_json(
            &decision.as_dict(),
            false,
            true,
            Some(2),
        ));
    } else if decision.action == auth::ALLOW {
        say(&format!(
            "allow — {}",
            if decision.reason.is_empty() {
                "nothing irreversible detected: no approval needed"
            } else {
                &decision.reason
            }
        ));
    } else if decision.action == auth::ASK {
        say(&format!(
            "ask — {} (scenario {}, scope {}, rule {})",
            decision.reason, decision.scenario, decision.scope, decision.rule
        ));
        if approval_agent() {
            if let Some(project) = project.as_ref() {
                // The tripwire mark can include the actual commits a push will rewrite.
                use crate::distillation::approval;
                if let Some(hint) = approval::advice(
                    project,
                    &decision.scenario,
                    &decision.scope,
                    "",
                    &command,
                    &decision.mark,
                    Some(&decision),
                ) {
                    say(&hint);
                }
            }
        }
    } else {
        let guidance = (decision.rule == "self-approval" && approval_agent())
            .then(|| auth::agent_guard_guidance(&decision.reason))
            .flatten();
        say(&format!(
            "deny — {}",
            guidance.as_deref().unwrap_or(&decision.reason)
        ));
    }
    Ok(match decision.action.as_str() {
        action if action == auth::ALLOW => auth::EXIT_ALLOW,
        action if action == auth::ASK => auth::EXIT_ASK,
        _ => auth::EXIT_DENY,
    })
}

// --- verification and evidence ------------------------------------------------------------------

const MARKS: [(&str, &str); 5] = [
    ("pass", "PASS"),
    ("fail", "FAIL"),
    ("skip", "SKIP"),
    ("waived", "WAIVE"),
    (tasks::NOT_RUN, "NOT RUN"),
];

fn mark_of(status: &str) -> &'static str {
    MARKS
        .iter()
        .find(|(name, _)| *name == status)
        .map(|(_, mark)| *mark)
        .unwrap_or("")
}

/// The workspace a task's checks run in: the task's own root, else the repository this is.
fn workspace_of(task: Option<&Task>, project: &Project) -> PathBuf {
    match task {
        Some(task) if !task.root.is_empty() => PathBuf::from(&task.root),
        _ => project.root.clone(),
    }
}

pub fn cmd_verify(args: &Args) -> Result<i32> {
    let part = args.given("part");
    if part.is_some()
        && (args.flag("whole") || args.flag("publishable") || !args.opt("workspace").is_empty())
    {
        bail!(
            "--part is for local development only, without --whole, --workspace or --publishable"
        );
    }
    let named = args
        .given("task")
        .filter(|task| !task.is_empty())
        .map(tasks::resolve)
        .transpose()?;
    if let Some(workspace) = args.given("workspace").filter(|name| !name.is_empty()) {
        let task = named.map(|task| task.id);
        let verify = if args.flag("publishable") {
            tasks::verify_publishable
        } else {
            tasks::verify_workspace
        };
        let (result, note) = verify(workspace, task.as_deref(), args.flag("whole"))?;
        let code = say_verdict(&result);
        say(&format!("  {}", result.text));
        if !note.is_empty() {
            say(&format!("  {note}"));
        }
        return Ok(code);
    }
    let project = project()?;
    let mut task = named;
    if task.is_none() && !tasks::get_focus_in(&project.root).is_empty() {
        task = tasks::focused();
    }
    let root = workspace_of(task.as_ref(), &project);
    if let Some(id) = part {
        let result = tasks::check_part(&root, task.as_ref(), id)?;
        return Ok(say_verdict(&result));
    }
    let result = tasks::run_verify(&root, task.as_ref(), args.flag("whole"))?;
    let mut code = say_verdict(&result);
    if args.flag("publishable") && result.status == "pass" {
        match tasks::push_command(&root) {
            Ok(command) => say(&format!("  to publish it: {command}")),
            Err(why) => {
                say(&format!(
                    "  verified, and cannot be published: {}",
                    why.message
                ));
                code = EXIT_NOT_DONE;
            }
        }
    }
    if let Some(why) = Project::new(&root)
        .config()
        .ok()
        .and_then(|config| config.gates.parts().err())
    {
        say(&format!(
            "  the whole gate ran, no part of it is used: {why}"
        ));
    }
    Ok(code)
}

/// Say what the gate answered, with the end of its output when it failed; the exit code to leave with.
fn say_verdict(result: &tasks::ItemResult) -> i32 {
    let evidence = if result.evidence.is_empty() {
        String::new()
    } else {
        format!("[{}] ", result.evidence)
    };
    let label = if result.id.starts_with("development:") {
        "check"
    } else {
        "verify"
    };
    say(&format!(
        "{} {label} {}{}",
        mark_of(&result.status),
        evidence,
        result.detail.split('\n').next().unwrap_or("")
    ));
    if result.status != "pass" {
        let mut parts = result.detail.splitn(2, '\n');
        let _first = parts.next();
        if let Some(rest) = parts.next() {
            if !rest.trim().is_empty() {
                say(rest);
            }
        }
        return EXIT_NOT_DONE;
    }
    EXIT_OK
}

pub fn cmd_prove(args: &Args) -> Result<i32> {
    let project = project()?;
    let mut command = remainder(args, "command");
    if command.first().map(String::as_str) == Some("--") {
        command.remove(0);
    }
    let checks = args.list("check");
    if checks.is_empty() && args.given("jobs").is_some() {
        bail!("--jobs requires --check");
    }
    if command.is_empty() && checks.is_empty() {
        bail!("give the command after `--`: harness prove -- <command> [args]");
    }
    let mut task_id = task_arg(args)?;
    if task_id.is_empty() {
        task_id = tasks::get_focus_in(&project.root);
    }
    let timeout = args
        .number("timeout")
        .filter(|minutes| *minutes != 0.0)
        .map(|minutes| minutes * 60.0);
    let artifacts = args.list("artifact");
    if !checks.is_empty() {
        if !command.is_empty() || !artifacts.is_empty() || !args.list("on_read").is_empty() {
            bail!("use --check without a trailing command, --artifact or --on-read");
        }
        if checks.iter().any(|check| check.trim().is_empty()) {
            bail!("--check needs a nonempty command");
        }
        let Ok(jobs @ 1..=8) = args.given("jobs").unwrap_or("1").parse::<usize>() else {
            bail!("--jobs must be between 1 and 8");
        };
        let under_test = evidence::under_test(&project.root, &args.list("on"), &[])?;
        let root = &project.root;
        let label = args.opt("label");
        return Ok(run_checks(&checks, jobs, |spec| {
            tasks::prove_with_output(
                &Project::new(root),
                spec,
                label,
                &task_id,
                timeout,
                &[],
                &under_test,
                false,
            )
        }));
    }
    let artifact_refs: Vec<&str> = artifacts.iter().map(String::as_str).collect();
    let spec = if command.len() == 1 {
        CommandSpec::Shell(command[0].clone())
    } else {
        CommandSpec::Args(command.clone())
    };
    let under_test = evidence::under_test(&project.root, &args.list("on"), &args.list("on_read"))?;
    let meta = tasks::prove_on(
        &project,
        &spec,
        args.opt("label"),
        &task_id,
        timeout,
        &artifact_refs,
        &under_test,
    )?;
    Ok(say_proof(&meta))
}

// Only explicitly independent commands enter this pool. Each keeps its own log.
// Report in declaration order so the exit code never depends on scheduling.
fn run_checks(
    checks: &[String],
    jobs: usize,
    run: impl Fn(&CommandSpec) -> Result<evidence::Evidence> + Sync,
) -> i32 {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let (send, results) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(checks.len()) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(command) = checks.get(index) else {
                    break;
                };
                let result = run(&CommandSpec::Shell(command.clone()));
                send.send((index, result))
                    .expect("receiver lives until all checks finish");
            });
        }
    });
    drop(send);
    let mut ordered: Vec<_> = results.into_iter().collect();
    ordered.sort_by_key(|(index, _)| *index);
    let mut code = EXIT_OK;
    for (index, result) in ordered {
        let status = match result {
            Ok(meta) => say_proof(&meta),
            Err(error) => {
                say(&format!("check {}: {error}", index + 1));
                EXIT_ERROR
            }
        };
        if code == EXIT_OK {
            code = status;
        }
    }
    code
}

fn say_proof(meta: &evidence::Evidence) -> i32 {
    say("");
    say(&evidence::receipt(meta));
    if let Some(told) = meta.unknown.as_ref() {
        say(told);
    }
    say_not_kept(meta);
    if (0..=255).contains(&meta.exit_code) {
        meta.exit_code
    } else {
        EXIT_ERROR
    }
}

fn say_not_kept(meta: &evidence::Evidence) {
    for lost in &meta.artifacts_not_kept {
        say(&format!("artifact NOT kept: {} — {}", lost.path, lost.why));
    }
}

fn say_evidence_row(project: Option<&str>, entry: &Value) {
    let prefix = project.map(|name| format!("{name} — ")).unwrap_or_default();
    say(&format!(
        "{prefix}{} — {} ({}) {} exit={} {}s @{}",
        text_of(entry, "label"),
        text_of(entry, "command"),
        text_of(entry, "id"),
        text_of(entry, "at"),
        py_number(&field_or_zero(entry, "exit_code")),
        py_number(&field_or_zero(entry, "duration_s")),
        if text_of(entry, "head").is_empty() {
            "-".to_string()
        } else {
            text_of(entry, "head")
        }
    ));
}

/// Show a record whose `meta.json` cannot be read, or whose directory is gone, when the chain says
/// it was sealed: altered, with the files that differ or the line that is missing.
fn say_unreadable(
    directory: &Path,
    engineer: Option<&str>,
    _id: &str,
    wrong: &[String],
    as_json: bool,
) -> Result<i32> {
    if as_json {
        say_json(
            snapshot::EVIDENCE,
            vec![
                ("evidence", Value::Null),
                ("integrity", json!({"state": "altered", "problems": wrong})),
                (
                    "recorded_by",
                    engineer
                        .map(|name| Value::String(name.to_string()))
                        .unwrap_or(Value::Null),
                ),
                ("output", Value::Null),
                ("output_complete", Value::Bool(false)),
            ],
        )?;
        return Ok(EXIT_NOT_DONE);
    }
    say("ALTERED since it was recorded — do not rely on what follows:");
    for one in wrong {
        say(&format!("  {one}"));
    }
    if let Some(name) = engineer {
        say(&format!(
            "recorded by: {name} (another engineer on this machine — read-only)"
        ));
    }
    say(&format!("kept in: {}", directory.display()));
    Ok(EXIT_NOT_DONE)
}

pub fn cmd_evidence_list(args: &Args) -> Result<i32> {
    let limit = match args.number("limit") {
        Some(limit) if limit > 0.0 => limit as usize,
        _ => 20,
    };
    let named = args.given("task").unwrap_or_default();
    let known = if named.is_empty() {
        None
    } else {
        tasks::find(named)?
    };
    let task = known.as_ref().map_or(named, |task| &task.id);
    // A task handed to another engineer takes its record along and leaves its evidence here, still found by its whole
    // id. With nothing kept under it in any project, the name is wrong.
    let left_behind = known.is_none() && !named.is_empty();
    let keeps = |project: &String| !evidence::entries_by_id(project, 1, named).is_empty();
    if left_behind && !evidence::store_dirs().iter().any(keeps) {
        tasks::resolve(named)?;
    }
    let note = |listed: &[Value]| {
        let found = if listed.is_empty() {
            format!("`harness evidence list --all --task {named}` shows what other projects keep under that name.")
        } else {
            "This is what was recorded under that name.".to_string()
        };
        left_behind.then(|| format!("No task here is {named}. {found}"))
    };
    if args.flag("all") {
        // Every project this engineer has evidence for, across the engineer home.
        let mut stores: Vec<String> = evidence::store_dirs();
        stores.sort();
        let mut rows: Vec<Value> = Vec::new();
        for project_id in &stores {
            for mut row in evidence::entries_by_id(project_id, 0, task) {
                if let Some(object) = row.as_object_mut() {
                    object.insert("project".to_string(), Value::String(project_id.clone()));
                }
                rows.push(row);
            }
        }
        rows.sort_by(|a, b| text_of(a, "at").cmp(&text_of(b, "at")));
        if limit > 0 && rows.len() > limit {
            rows.drain(..rows.len() - limit);
        }
        let note = note(&rows);
        if args.flag("json") {
            let mut fields = vec![("evidence", Value::Array(rows))];
            fields.extend(note.map(|note| ("note", Value::String(note))));
            return say_json(snapshot::EVIDENCE_LIST, fields);
        }
        if let Some(note) = note {
            say(&note);
        }
        if rows.is_empty() {
            say("No evidence recorded yet. `harness verify` and `harness prove -- <command>` record it.");
        }
        for entry in &rows {
            say_evidence_row(Some(&text_of(entry, "project")), entry);
        }
        return Ok(EXIT_OK);
    }
    let resolved = crate::projects::resolution();
    let Some(project_id) = resolved
        .project
        .as_ref()
        .map(|_| resolved.project_id.clone())
        .filter(|id| !id.is_empty())
    else {
        // No repository in the working directory and no usable current project: say so, list what
        // there is, and exit 0 with an empty listing.
        let mut hint = crate::projects::no_project_hint();
        if let Some(note) = note(&[]) {
            hint = format!("{note}\n{hint}");
        }
        if args.flag("json") {
            return say_json(
                snapshot::EVIDENCE_LIST,
                vec![
                    ("evidence", Value::Array(Vec::new())),
                    ("project", Value::Null),
                    ("note", Value::String(hint)),
                ],
            );
        }
        for line in hint.lines() {
            say(line);
        }
        return Ok(EXIT_OK);
    };
    let listed = evidence::entries_by_id(&project_id, limit, task);
    let note = note(&listed);
    if args.flag("json") {
        let mut fields = vec![
            ("evidence", Value::Array(listed)),
            ("project", Value::String(project_id.clone())),
        ];
        fields.extend(note.map(|note| ("note", Value::String(note))));
        return say_json(snapshot::EVIDENCE_LIST, fields);
    }
    // The project is named only when it was selected rather than found from the working directory,
    // so a `-C`/`HARNESS_PROJECT` run prints exactly what it always printed.
    if matches!(
        resolved.source,
        crate::projects::Source::Chosen | crate::projects::Source::Current
    ) {
        say(&format!(
            "Project: {} ({})",
            project_id,
            if resolved.source == crate::projects::Source::Chosen {
                "selected with --project"
            } else {
                "current project"
            }
        ));
    }
    match note {
        Some(note) => say(&note),
        None if listed.is_empty() => say("No evidence recorded yet. `harness verify` and `harness prove -- <command>` record it."),
        None => {}
    }
    for entry in &listed {
        say_evidence_row(None, entry);
    }
    Ok(EXIT_OK)
}

pub fn cmd_evidence_show(args: &Args) -> Result<i32> {
    let resolved = crate::projects::resolution();
    let id = args.first("");
    // Which store the id is read from: the checkout in hand, the project named by id (`--project`,
    // the registry's current project), or every project this engineer has when there is none.
    // `store_id` is that project's id, so a record the chain sealed but cannot be read is still
    // reported as altered below; it is empty only when no project applies at all.
    let (loaded, store_id) = match resolved.project.as_ref() {
        Some(project)
            if resolved.source == crate::projects::Source::CwdRepo
                || resolved.source == crate::projects::Source::Env =>
        {
            (evidence::load_anywhere(project, &id), project.id())
        }
        Some(_) => (
            evidence::load_anywhere_by_id(&resolved.project_id, &id),
            resolved.project_id.clone(),
        ),
        None => {
            let prefer = crate::commands::read_project()
                .map(|(_, id)| id)
                .unwrap_or_default();
            (evidence::load_somewhere(&id, &prefer), prefer)
        }
    };
    let found = match loaded {
        Ok(found) => found,
        Err(error) => {
            // An unreadable or missing record that the chain sealed is altered, not unknown.
            if store_id.is_empty() {
                return Err(error);
            }
            if let Some((directory, engineer)) = evidence::locate_anywhere_by_id(&store_id, &id) {
                let mut wrong = Vec::new();
                if let crate::seal::Standing::Altered(more) = seal::standing_at(&directory) {
                    wrong.extend(more);
                }
                if let Err(why) = std::fs::read_to_string(directory.join("meta.json"))
                    .map_err(|error| error.to_string())
                    .and_then(|text| {
                        serde_json::from_str::<Value>(&text).map_err(|error| error.to_string())
                    })
                {
                    wrong.push(format!(
                        "meta.json cannot be read ({})",
                        util::one_line(&why, 200)
                    ));
                }
                if wrong.is_empty() {
                    return Err(error);
                }
                return say_unreadable(
                    &directory,
                    engineer.as_deref(),
                    &id,
                    &wrong,
                    args.flag("json"),
                );
            }
            if let Some(why) = seal::sealed_record(&paths::evidence_dir(&store_id), &id) {
                return say_unreadable(
                    &paths::evidence_dir(&store_id).join(&id),
                    None,
                    &id,
                    &[why],
                    args.flag("json"),
                );
            }
            return Err(error);
        }
    };
    let meta = &found.evidence;
    let standing = seal::standing(meta);
    // A changed record is shown, and never as a success.
    let code = match standing {
        Standing::Altered(_) => EXIT_NOT_DONE,
        _ => EXIT_OK,
    };
    if args.flag("json") {
        let record =
            serde_json::to_value(meta).map_err(|error| HarnessError::new(error.to_string()))?;
        let log = Path::new(&meta.path.clone().unwrap_or_default()).join("output.log");
        let output = if args.flag("log") {
            std::fs::read(&log)
                .map(|bytes| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
                .unwrap_or(Value::Null) // no log is not an empty log
        } else if log.is_file() {
            Value::String(evidence::tail(&log, evidence::TAIL_LINES_FAIL))
        } else {
            Value::Null
        };
        let mut integrity = json!({"state": standing.word()});
        match &standing {
            Standing::Verified(seal) => integrity["seal"] = json!(seal),
            Standing::Altered(wrong) => integrity["problems"] = json!(wrong),
            Standing::Unverified => {}
            Standing::Omitted => {
                if let Some(omitted) = &meta.log_omitted {
                    integrity["log_omitted"] = json!({
                        "sha256": omitted.sha256,
                        "size": omitted.size,
                        "reason": omitted.reason,
                    });
                }
            }
        }
        say_json(
            snapshot::EVIDENCE,
            vec![
                ("evidence", record),
                ("integrity", integrity),
                (
                    "recorded_by",
                    found
                        .engineer
                        .clone()
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                ),
                ("output", output),
                ("output_complete", Value::Bool(args.flag("log"))),
            ],
        )?;
        return Ok(code);
    }
    if let Standing::Altered(wrong) = &standing {
        say("ALTERED since it was recorded — do not rely on what follows:");
        for one in wrong {
            say(&format!("  {one}"));
        }
    }
    say(&evidence::receipt(meta));
    for key in [
        "label", "task", "cwd", "started", "branch", "engineer", "platform",
    ] {
        let value = text_of(&serde_json::to_value(meta).unwrap_or_default(), key);
        if !value.is_empty() {
            say(&format!("{}: {}", key, value));
        }
    }
    if let Some(engineer) = &found.engineer {
        say(&format!(
            "recorded by: {} (another engineer on this machine — read-only)",
            engineer
        ));
    }
    for (key, got) in &meta.under_test {
        say(&format!("on: {}", got.describe(key)));
    }
    // The inner commands a run carried inside it (#458): what a reader needs when two records
    // differ only here, such as `cargo test -q` against `cargo test`. Absent from records made
    // before there were any, so older records print as they did.
    for (index, words) in meta.argv.iter().enumerate() {
        let label = if meta.argv.len() == 1 {
            "argv".to_string()
        } else {
            format!("argv[{}]", index + 1)
        };
        say(&format!("{label}: {}", evidence::argv_text(words)));
    }
    if let Some(record) = &meta.testbed {
        say(&format!("environment: {}", record.spec));
        if !record.provider.is_empty() {
            let instance = if record.instance.is_empty() {
                String::new()
            } else {
                format!(", instance {}", record.instance)
            };
            say(&format!("provider: {}{instance}", record.provider));
        }
        for (key, value) in &record.cell {
            say(&format!("cell: {key}={value}"));
        }
        for (key, fact) in &record.fingerprint {
            if !fact.version.is_empty() {
                say(&format!("version: {key} at {}", fact.version));
            }
        }
        if let Some(validation) = &record.validation {
            if validation.holds() {
                say("validated: nothing it read changed during the run");
            }
            for drift in &validation.drifted {
                say(&format!(
                    "changed during the run: {} {} → {}",
                    drift.key, drift.before, drift.after
                ));
            }
            if !validation.unversioned.is_empty() {
                say(&format!(
                    "no version, compared by value: {}",
                    validation.unversioned.join(", ")
                ));
            }
        }
        for window in &record.windows {
            let verdict = if window.satisfied {
                "seen"
            } else if window.timed_out {
                "not yet"
            } else {
                "failed"
            };
            say(&format!(
                "window: {} within {}s — {verdict}, {} samples",
                window.until,
                window.within_s,
                window.samples.len()
            ));
        }
    }
    if !meta.artifacts.is_empty() {
        say(&format!("artifacts: {}", meta.artifacts.join(", ")));
    }
    say_not_kept(meta);
    match &standing {
        Standing::Verified(seal) => say(&format!("unchanged since it was recorded; seal: {seal}")),
        Standing::Unverified => say("not verified: recorded before harness kept digests"),
        Standing::Omitted => match &meta.log_omitted {
            Some(omitted) => say(&format!(
                "raw output not carried ({}): log sha256 {} ({} byte(s)) — omitted, not verified",
                if omitted.reason.is_empty() {
                    "bundle exported without logs"
                } else {
                    &omitted.reason
                },
                omitted.sha256,
                omitted.size
            )),
            None => say("raw output not carried: omitted, not verified"),
        },
        Standing::Altered(_) => {}
    }
    let directory = meta
        .path
        .clone()
        .ok_or_else(|| HarnessError::new("the evidence record names no directory"))?;
    say(&format!("kept in: {}", directory));
    let log = Path::new(&directory).join("output.log");
    say("");
    if matches!(standing, Standing::Omitted) || !log.is_file() && meta.log_omitted.is_some() {
        say("(the raw output is not carried with this record; only its SHA-256 and size are)");
        return Ok(code);
    }
    if args.flag("log") {
        match std::fs::read_to_string(&log) {
            Ok(text) => say(text.trim_end_matches('\n')),
            Err(error) => say(&format!("(no log: {})", error)),
        }
    } else {
        let shown = evidence::tail(&log, evidence::TAIL_LINES_FAIL);
        if shown.is_empty() {
            say("(the command printed nothing)");
        } else {
            say(&shown);
        }
        say(&format!(
            "(the end of the output; `harness evidence show {} --log` prints all of it)",
            meta.id
        ));
    }
    Ok(code)
}

// --- mirroring off this machine (#181) ----------------------------------------------------------

pub fn cmd_evidence_mirror(args: &Args) -> Result<i32> {
    let project = project()?;
    let config = config::load_engineer()?.mirror;
    let target = if args.opt("to").trim().is_empty() {
        config.target.trim().to_string()
    } else {
        args.opt("to").trim().to_string()
    };
    let id = args.first("");
    if args.flag("verify") {
        let Some(root) = crate::mirror::local_root(&target) else {
            bail!("`evidence mirror --verify` needs a local directory: --to dir:/path (or a path), or [mirror] target");
        };
        let (checked, problems) = crate::mirror::verify_root(&root);
        if args.flag("json") {
            say_json(
                "harness.evidence.mirror.verify/v1",
                vec![
                    ("target", Value::String(root.to_string_lossy().into_owned())),
                    ("checked", Value::from(checked)),
                    ("problems", json!(problems)),
                ],
            )?;
            return Ok(if problems.is_empty() {
                EXIT_OK
            } else {
                EXIT_NOT_DONE
            });
        }
        for problem in &problems {
            say(&format!("ALTERED in mirror: {problem}"));
        }
        say(&format!(
            "{checked} mirrored record(s) checked; {} problem(s)",
            problems.len()
        ));
        return Ok(if problems.is_empty() {
            EXIT_OK
        } else {
            EXIT_NOT_DONE
        });
    }
    if args.flag("flush") {
        if target.is_empty() {
            bail!("no mirror target: set [mirror] target in engineer.toml, or pass --to");
        }
        let mut mirror = config.clone();
        mirror.target = target.clone();
        let (sent, left) = crate::mirror::flush(&mirror)?;
        if args.flag("json") {
            say_json(
                "harness.evidence.mirror/v1",
                vec![
                    ("target", Value::String(target)),
                    ("sent", Value::from(sent)),
                    ("pending", Value::from(left)),
                ],
            )?;
        } else {
            say(&format!(
                "mirrored {sent} queued record(s); {left} still pending"
            ));
        }
        return Ok(if left == 0 { EXIT_OK } else { EXIT_NOT_DONE });
    }
    if id.is_empty() {
        let pending = crate::mirror::pending_count();
        if args.flag("json") {
            say_json(
                "harness.evidence.mirror/v1",
                vec![
                    ("target", Value::String(target)),
                    ("pending", Value::from(pending)),
                ],
            )?;
        } else if target.is_empty() {
            say("Mirroring is off. Set [mirror] target in engineer.toml, or pass --to.");
        } else {
            say(&format!(
                "mirror target: {target}; {pending} record(s) queued"
            ));
        }
        return Ok(EXIT_OK);
    }
    if target.is_empty() {
        bail!("no mirror target: set [mirror] target in engineer.toml, or pass --to");
    }
    let directory = evidence::locate(&project, &id).ok_or_else(|| {
        HarnessError::new(format!("no evidence {id} for project {}", project.id()))
    })?;
    let meta = evidence::read_at(&directory)?;
    let standing = seal::standing(&meta);
    if let Standing::Altered(wrong) = &standing {
        bail!(
            "evidence {id} is not what was written when it ran ({}): refusing to mirror it",
            wrong.join("; ")
        );
    }
    let seal = standing.seal().unwrap_or_default();
    let mut mirror = config.clone();
    mirror.target = target.clone();
    let (ok, note) = crate::mirror::mirror_record(&mirror, &project, &directory, &seal);
    if args.flag("json") {
        say_json(
            "harness.evidence.mirror/v1",
            vec![
                ("target", Value::String(target)),
                ("id", Value::String(id.clone())),
                ("mirrored", Value::Bool(ok)),
                ("note", Value::String(note.clone())),
                ("pending", Value::from(crate::mirror::pending_count())),
            ],
        )?;
    } else if ok {
        say(&format!("mirrored {id} to {target} ({note})"));
    } else {
        say(&format!(
            "mirror failed for {id}: {note} (queued; the local record is untouched)"
        ));
    }
    Ok(if ok { EXIT_OK } else { EXIT_NOT_DONE })
}

// --- the organization's operations ----------------------------------------------------------------

pub fn cmd_tools(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let (found, problems) = catalogue::entries(project.as_ref())?;
    if args.flag("json") {
        let list: Vec<Value> = found
            .values()
            .map(|entry| {
                let tool = &entry.tool;
                json!({
                    "name": entry.name, "about": tool.about, "kind": tool.kind, "run": tool.run, "args": tool.args,
                    "needs": entry.scenarios(), "dry_run": tool.dry_run, "rollback": tool.rollback,
                    "source": entry.source, "hides": entry.hides, "warnings": entry.warnings,
                })
            })
            .collect();
        say(&util::json_text(
            &json!({"operations": list, "problems": problems}),
        )?);
        return Ok(EXIT_OK);
    }
    for problem in &problems {
        say(&format!("! {problem}"));
    }
    if found.is_empty() {
        say("No operations registered. Add them to .harness/project.toml (or engineer.toml):");
        say("  [tools.deploy-staging]");
        say("  run = \"make deploy-staging\"");
        say("  about = \"Deploy the current commit to staging\"");
        return Ok(EXIT_OK);
    }
    let width = found
        .keys()
        .map(|name| name.chars().count())
        .max()
        .unwrap_or(0);
    for (name, entry) in &found {
        let tool = &entry.tool;
        let about = if tool.about.is_empty() {
            &tool.run
        } else {
            &tool.about
        };
        let mut notes = String::new();
        if !tool.kind.is_empty() {
            notes.push_str(&format!(" [{}]", tool.kind));
        }
        if !entry.needs.is_empty() {
            notes.push_str(&format!(
                " [needs approval: {}]",
                entry.scenarios().join(", ")
            ));
        }
        if entry.source != catalogue::PROJECT {
            notes.push_str(&format!(" [{}]", entry.source));
        }
        if !entry.hides.is_empty() {
            notes.push_str(&format!(
                " [instead of the {}'s]",
                entry.hides.join("'s and the ")
            ));
        }
        say(&format!("{name:<width$}  {about}{notes}"));
        let args = if tool.args.is_empty() {
            String::new()
        } else {
            format!(" {}", tool.args)
        };
        say(&format!("{:<width$}  $ {}{args}", "", tool.run));
        if !tool.dry_run.is_empty() {
            say(&format!(
                "{:<width$}  rehearse: harness x --dry-run {name}",
                ""
            ));
        }
        if !tool.rollback.is_empty() {
            say(&format!(
                "{:<width$}  undo: harness x {}",
                "", tool.rollback
            ));
        }
        for warning in &entry.warnings {
            say(&format!("{:<width$}  ! {warning}", ""));
        }
    }
    say("");
    say("Run one with `harness x <name> [args]`: it is authorized, recorded as evidence, and returns its exit code.");
    Ok(EXIT_OK)
}

/// Whether `harness x` can put its question to a person in this terminal.
pub(crate) fn asks_at_the_keyboard() -> bool {
    auth::human_channel() == "tty"
        && std::env::var("HARNESS_DELEGATED")
            .unwrap_or_default()
            .is_empty()
}

/// One requirement of an operation. `None`: the human said yes, go on; else the exit code to stop with.
/// The requests [`ask_for_operation`] files, filed without asking at the keyboard: for a check that
/// acts on its environment during `harness dod check`, and needs a yes for each operation. Every
/// request is filed; a yes is spent only once all of them have one, so approving them one by one
/// never asks for ever. Each request is `(scenario, scope, what, command, rule)`. Empty when the check
/// may go ahead now; otherwise one line per request still waiting, saying how the person answers.
pub(crate) fn authorized_quietly(
    project: &Project,
    requests: &[[String; 5]],
    focus: &str,
) -> Result<Vec<String>> {
    let mut waiting = Vec::new();
    for [scenario, scope, what, command, rule] in requests {
        let (request, status) = auth::file_unspent(
            Some(project),
            scenario,
            scope,
            what,
            command,
            rule,
            "declared",
            focus,
            &session(),
        )?;
        if status == auth::PENDING || status == auth::NEEDS_PLAN {
            waiting.push(format!(
                "{} ({} / {}): the person answers `harness auth {}`",
                text_of(&request, "id"),
                text_of(&request, "scenario"),
                text_of(&request, "scope"),
                auth::answer_for(&request)
            ));
        }
    }
    if waiting.is_empty() {
        for [scenario, scope, what, command, rule] in requests {
            file_request(
                Some(project),
                scenario,
                scope,
                what,
                command,
                rule,
                "declared",
                focus,
                &session(),
            )?;
        }
    }
    Ok(waiting)
}

pub(crate) fn ask_for_operation(
    project: Option<&Project>,
    scenario: &str,
    scope: &str,
    what: &str,
    command: &str,
    rule: &str,
    focus: &str,
) -> Result<Option<i32>> {
    let (request, status) = file_request(
        project,
        scenario,
        scope,
        what,
        command,
        rule,
        "declared",
        focus,
        &session(),
    )?;
    if status == auth::PENDING || status == auth::NEEDS_PLAN {
        // The Python asked the person at the keyboard; in a session that prints and waits,
        // the question is on the record instead.
        if asks_at_the_keyboard() {
            let shared = text_of(&request, "scenario") == auth::SHARED_CHANGE;
            say(&format!(
                "{} ({} / {}): {}",
                if shared {
                    "Other people use this"
                } else {
                    "This cannot be undone"
                },
                text_of(&request, "scenario"),
                text_of(&request, "scope"),
                command
            ));
            let red = auth::red(&request);
            let target = auth::target_of(&request);
            say(&if red {
                format!("A red line. Type `{target}` to approve it once; anything else does not run it.")
            } else {
                "Approve? [y/N/once]".to_string()
            });
            let mut answer = String::new();
            std::io::stdin()
                .read_line(&mut answer)
                .map_err(|error| HarnessError::new(error.to_string()))?;
            let answer = answer.trim().to_lowercase();
            let yes = if red {
                answer == target.to_lowercase()
            } else {
                answer == "y" || answer == "yes" || answer == "once"
            };
            if yes {
                // The request as it stands, so that a plan nobody needs to write for themselves
                // is not asked for: see `own_hands` in `auth::decide_checked`.
                let shown = auth::get_request(&text_of(&request, "id"))?;
                announce(&auth::decide_checked(
                    &text_of(&request, "id"),
                    true,
                    "tty",
                    answer == "once",
                    "",
                    false,
                    "",
                    if red { &answer } else { "" },
                    Some(&shown),
                )?);
                // Under the rule it was asked under: a filing with no rule of its own could be
                // answered by a yes given to something else that reads the same.
                file_request(
                    project,
                    &text_of(&request, "scenario"),
                    &text_of(&request, "scope"),
                    &text_of(&request, "what"),
                    command,
                    rule,
                    "declared",
                    "",
                    "",
                )?;
            } else {
                auth::decline_at_keyboard(&text_of(&request, "id"), &answer)?;
                say("Not run.");
                return Ok(Some(auth::EXIT_DENY));
            }
        } else {
            approval_help(&request);
            return Ok(Some(auth::EXIT_ASK));
        }
    }
    Ok(None)
}

pub fn cmd_x(args: &Args) -> Result<i32> {
    let project = project()?;
    let (found, _) = catalogue::entries(Some(&project))?;
    let name = args.first("");
    let Some(entry) = found.get(&name) else {
        bail!("no operation named {} (see `harness tools`)", repr(&name));
    };
    let tool = &entry.tool;
    let rehearsal = args.flag("dry-run");
    if rehearsal && tool.dry_run.trim().is_empty() {
        bail!("{name} declares no `dry_run`, so it cannot be rehearsed. Nothing ran");
    }
    let mut extra = remainder(args, "args");
    if extra.first().map(String::as_str) == Some("--") {
        extra.remove(0);
    }
    let mut command = if rehearsal {
        tool.dry_run.clone()
    } else {
        tool.run.clone()
    };
    for part in &extra {
        command.push(' ');
        command.push_str(&shell::quote(part));
    }
    let focus = tasks::get_focus_in(&project.root);
    let root = project.root.to_string_lossy();
    let input = json!({"command": command});
    // Run by its name, an operation asks for what it declares below; its tripwires are for the command typed directly.
    // Its rehearsal is let through by those tripwires, or asks like any command.
    let at_the_gate = if rehearsal {
        format!("rehearse:{name}")
    } else {
        catalogue::called(&name)
    };
    let seen = auth::inspect(
        Some(&project),
        &at_the_gate,
        &command,
        "",
        Some(&input),
        &root,
        None,
    );
    if seen.action == auth::DENY || rehearsal || entry.needs.is_empty() {
        let decision = auth::gate(
            Some(&project),
            &at_the_gate,
            &command,
            "",
            &session(),
            &focus,
            "",
            false,
            Some(&input),
            &root,
            None,
            Some(seen),
        )?;
        if decision.action == auth::DENY {
            say(&format!("Not run: {}", decision.reason));
            return Ok(auth::EXIT_DENY);
        }
        if decision.action == auth::ASK {
            approval_help(&decision.request);
            return Ok(auth::EXIT_ASK);
        }
    } else {
        let what = util::one_line(
            if tool.about.is_empty() {
                &command
            } else {
                &tool.about
            },
            200,
        );
        let mut requires: Vec<(Approval, String)> = entry
            .needs
            .iter()
            .map(|need| (need.clone(), format!("tool:{name}")))
            .collect();
        // A milder declaration does not hide what the command is known to do.
        let policy = auth::load_policy(Some(&project), false);
        let told = |need: &Approval| {
            need.scenario == seen.scenario
                && policy.level_of(&need.scenario, "", &need.scope) == seen.level
        };
        if seen.action == auth::ASK && !entry.needs.iter().any(told) {
            requires.push((
                Approval {
                    scenario: seen.scenario,
                    scope: seen.scope,
                },
                seen.rule,
            ));
        }
        if requires.len() > 1 && !asks_at_the_keyboard() {
            // All the questions at once, and no yes spent until every one of them is there.
            let mut waiting = false;
            for (Approval { scenario, scope }, rule) in &requires {
                let (request, status) = auth::file_unspent(
                    Some(&project),
                    scenario,
                    scope,
                    &what,
                    &command,
                    rule,
                    "declared",
                    &focus,
                    &session(),
                )?;
                if status == auth::PENDING || status == auth::NEEDS_PLAN {
                    approval_help(&request);
                    waiting = true;
                }
            }
            if waiting {
                return Ok(auth::EXIT_ASK);
            }
        }
        for (Approval { scenario, scope }, rule) in &requires {
            if let Some(code) = ask_for_operation(
                Some(&project),
                scenario,
                scope,
                &what,
                &command,
                rule,
                &focus,
            )? {
                return Ok(code);
            }
        }
    }
    let timeout = tool
        .rest
        .get("timeout_minutes")
        .and_then(Value::as_f64)
        .map(|minutes| minutes * 60.0);
    let meta = evidence::run_recorded(
        &project,
        &CommandSpec::Shell(command),
        &format!("{}-{name}", if rehearsal { "rehearse" } else { "x" }),
        &focus,
        timeout,
        &[],
        true,
        None,
    )?;
    say("");
    say(&evidence::receipt(&meta));
    if let Some(told) = meta.unknown.as_ref() {
        say(told);
    }
    Ok(if (0..=255).contains(&meta.exit_code) {
        meta.exit_code
    } else {
        EXIT_ERROR
    })
}

// --- reports -------------------------------------------------------------------------------------

fn report_facts(
    project: &Project,
    task: &Task,
    results: &[tasks::ItemResult],
) -> Result<crate::report::Facts> {
    let recent = evidence::entries(project, 6, &task.id);
    let mut facts = crate::report::Facts {
        task: Some(crate::report::TaskFacts {
            id: task.id.clone(),
            title: task.title.clone(),
            state: task.state.clone(),
            goal: task.goal.clone(),
            summary: task.summary.clone(),
        }),
        results: results
            .iter()
            .map(|result| crate::report::DoDFacts {
                id: result.id.clone(),
                status: result.status.clone(),
                text: result.text.clone(),
                evidence: result.evidence.clone(),
                detail: result.detail.clone(),
            })
            .collect(),
        evidence: recent
            .iter()
            .map(|entry| crate::report::EvidenceFacts {
                id: text_of(entry, "id"),
                exit_code: entry.get("exit_code").and_then(Value::as_i64),
                label: text_of(entry, "label"),
                command: text_of(entry, "command"),
            })
            .collect(),
        change: None,
        record: crate::requirements::record(task),
    };
    facts.record.extend(crate::requirements::waiting(task));
    let mut stats = Vec::new();
    for piece in crate::own_change::raw_pieces(&project.root, task)
        .iter()
        .filter(|piece| !piece.from.is_empty())
    {
        let reference = format!("{}...{}", piece.from, piece.to.as_deref().unwrap_or("HEAD"));
        let paths = piece.paths();
        let words = ["diff", "--shortstat", &reference, "--"]
            .into_iter()
            .chain(paths.iter().map(String::as_str));
        let (code, stat, _err) = util::git(&project.root, &words.collect::<Vec<_>>());
        if code == 0 && !stat.trim().is_empty() {
            stats.push(stat.trim().to_string());
        }
    }
    facts.change = (!stats.is_empty()).then(|| stats.join("; "));
    Ok(facts)
}

/// Judge each file for its reader; several files are versions of one report, and are compared too.
fn report_lint(args: &Args, cfg: &config::ReportConfig, asked: &[&'static str]) -> Result<i32> {
    let mut files: Vec<String> = args.positionals.iter().skip(1).cloned().collect();
    if files.is_empty() {
        files.push("-".to_string());
    }
    if asked.len() > 1 && asked.len() != files.len() {
        bail!(
            "--for names {} readers for {} file(s): name one for each file, in the same order",
            asked.len(),
            files.len()
        );
    }
    let task = if args.flag("pr") {
        None
    } else if args.opt("task").is_empty() {
        crate::tasks::focused()
    } else {
        Some(task_ref(args)?)
    };
    let usual = crate::readers::of(task.as_ref(), cfg);
    let mut versions = Vec::new();
    let mut found = Vec::new();
    for (at, file) in files.iter().enumerate() {
        let text = if file == "-" {
            let mut raw = String::new();
            std::io::stdin()
                .read_to_string(&mut raw)
                .map_err(|error| HarnessError::new(error.to_string()))?;
            raw
        } else {
            std::fs::read_to_string(file)
                .map_err(|error| HarnessError::new(format!("{}: {}", file, error)))?
        };
        if args.flag("pr") {
            found.extend(
                crate::report::lint_measurements(&text)
                    .into_iter()
                    .map(|problem| format!("{file}: {problem}")),
            );
            continue;
        }
        let addressed = crate::readers::addressed(&text);
        let named = asked
            .get(at)
            .or(asked.first())
            .copied()
            .or(addressed.map(|(reader, _)| reader));
        let text = addressed.map_or(text.clone(), |(_, rest)| rest.to_string());
        let reader = named.or(usual.map(|(reader, _)| reader));
        let mut problems = match reader {
            Some(reader) => crate::readers::lint(&text, cfg, reader)?,
            None => crate::report::lint(&text, Some(cfg), None)?,
        };
        problems.extend(crate::hypotheses::problem(&text, task.as_ref()));
        if let (false, None, Some((reader, from))) = (problems.is_empty(), named, usual) {
            problems.push(crate::readers::whose(reader, from));
        }
        let before = if files.len() > 1 {
            format!("{file}: ")
        } else {
            String::new()
        };
        found.extend(
            problems
                .into_iter()
                .map(|problem| format!("{before}{problem}")),
        );
        versions.push((file.clone(), text));
    }
    if versions.len() > 1 {
        let open = task
            .as_ref()
            .map(|task| open_items(task))
            .transpose()?
            .unwrap_or_default();
        found.extend(crate::readers::compare(&versions, &open));
        if let Some(project) = maybe_project() {
            for (file, text) in &versions {
                for id in crate::readers::runs(text)
                    .into_iter()
                    .filter(|id| evidence::locate(&project, id).is_none())
                {
                    found.push(format!(
                        "{file} cites {id}, and no such run is on record here"
                    ));
                }
            }
        }
    }
    if !found.is_empty() {
        found
            .iter()
            .for_each(|problem| say(&format!("- {problem}")));
        return Ok(EXIT_NOT_DONE);
    }
    if args.flag("pr") {
        say("Before / After fields present. Review comparability and figures separately.");
        return Ok(EXIT_OK);
    }
    say("A pyramid: conclusion first, key points marked, inside the budget.");
    if versions.len() > 1 {
        say("The versions agree on their numbers and on what is open, and every run they cite is on record. Whether they mean the same is for you to read.");
    }
    Ok(EXIT_OK)
}

/// The task's own acceptance items that are not met, by what is on record: nothing is run.
fn open_items(task: &Task) -> Result<Vec<(String, String)>> {
    let results = tasks::evaluate(Path::new(&task.root), task, false)?;
    Ok(tasks::gaps(&results)
        .into_iter()
        .filter(|item| task.dod.iter().any(|own| own.id == item.id))
        .map(|item| (item.id.clone(), item.text.clone()))
        .collect())
}

pub fn cmd_report(args: &Args) -> Result<i32> {
    let action = args.first("");
    if action == "test" {
        if args.flag("pr") || !args.opt("audience").is_empty() || !args.opt("task").is_empty() {
            bail!("use report test without --pr, --for or --task");
        }
        return super::test_report::run(&args.positionals[1..]);
    }
    if action != "" && action != "lint" {
        bail!(
            "`harness report --for <audience>` prints a skeleton; `harness report lint <file>` \
             checks a draft (got {})",
            repr(&action)
        );
    }
    if args.flag("pr") {
        if !args.opt("audience").is_empty() || !args.opt("task").is_empty() {
            bail!("use --pr without --for or --task");
        }
        if action.is_empty() {
            say(crate::report::PR_MEASUREMENTS);
            return Ok(EXIT_OK);
        }
    }
    let cfg = config::load_engineer()?.report;
    let asked = crate::readers::list(args.opt("audience"))?;
    if action == "lint" {
        return report_lint(args, &cfg, &asked);
    }
    let task = if args.opt("task").is_empty() {
        tasks::focused()
    } else {
        Some(task_ref(args)?)
    };
    let position = crate::position::current().map(|known| known.reader);
    let readers = if !asked.is_empty() {
        asked
    } else {
        crate::readers::of(task.as_ref(), &cfg)
            .map(|(reader, _)| reader)
            .or(position)
            .into_iter()
            .collect()
    };
    if readers.is_empty() {
        say("Who reads it decides what goes in. `harness report --for <audience>`:");
        for (name, audience) in crate::report::AUDIENCES {
            say(&format!(
                "  {:<15} {} — {} (≤ {} characters)",
                name, audience.who, audience.need, audience.budget
            ));
        }
        say("Check any text with `harness report lint <file>`.");
        return Ok(EXIT_OK);
    }
    let project = maybe_project();
    let mut facts: Option<crate::report::Facts> = None;
    if let (Some(project), Some(task)) = (project.as_ref(), task.as_ref()) {
        let attempted = || -> Result<crate::report::Facts> {
            let root = workspace_of(Some(task), project);
            let results = tasks::evaluate(&root, task, false)?;
            report_facts(project, task, &results)
        };
        if let Ok(built) = attempted() {
            facts = Some(built);
        }
    }
    say(&crate::report::skeletons(&readers, facts.as_ref())?);
    Ok(EXIT_OK)
}

// --- lessons ---------------------------------------------------------------------------------------

pub fn cmd_lesson_add(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let project_id = match project.as_ref() {
        Some(project) if !args.flag("everywhere") => project.id(),
        _ => crate::memory::EVERYWHERE.to_string(),
    };
    let focus = project
        .as_ref()
        .map(|project| tasks::get_focus_in(&project.root))
        .unwrap_or_default();
    let text = args.positionals.join(" ").trim().to_string();
    let (lesson, recurred) = crate::memory::learn(&text, &project_id, args.opt("same"), &focus)?;
    if recurred {
        say(&format!(
            "{} came back (seen {} times).",
            lesson.id, lesson.count
        ));
        for step in lesson.advice() {
            say(&format!("  {step}"));
        }
    } else {
        say(&format!(
            "{} noted. If it happens again: `harness lesson add --same {}`.",
            lesson.id, lesson.id
        ));
    }
    // The store keeps a lesson to a fixed length and the cut takes the end, which is where this
    // command's own help puts the rule. Reporting a plain success for half a lesson is the defect.
    if let Some(whole) = crate::memory::lesson_cut(&text) {
        say(&format!(
            "  Kept to {} of {whole} characters: the end was cut, and the rule this asks for is what a lesson ends with.",
            crate::memory::LESSON_CHARS
        ));
        say("  Read it back (`harness lesson list`) and, if the rule is gone, re-add it with the rule first.");
    }
    Ok(EXIT_OK)
}

pub fn cmd_lesson_list(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let project_id: Option<String> = if args.flag("all") {
        None
    } else {
        project.as_ref().map(|project| project.id())
    };
    let listed = crate::memory::lessons(project_id.as_deref(), true);
    if listed.is_empty() {
        say(
            "No lessons yet. `harness lesson add \"<what went wrong; the rule that prevents it>\"`",
        );
    }
    for lesson in &listed {
        let state = if !lesson.promoted.is_empty() {
            format!("check: {}", lesson.promoted)
        } else {
            format!("seen {}×", lesson.count)
        };
        let from = lesson
            .from
            .as_ref()
            .map(|from| format!(" (from {}, shown by {})", from.engineer, from.run))
            .unwrap_or_default();
        say(&format!(
            "{:<5} {:<16} {}{from}",
            lesson.id, state, lesson.text
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_lesson_promote(args: &Args) -> Result<i32> {
    let project = project()?;
    let item = crate::memory::promote(
        &project,
        &args.first(""),
        args.opt("check"),
        args.opt("item"),
        args.opt("text"),
        &args.list("when"),
    )?;
    say(&format!(
        "{} is now the Definition-of-Done item `{}` in {}: `{}`",
        args.first(""),
        item.id,
        project.relative(&project.config_path()),
        item.run
    ));
    say("Commit the project contract so every engineer here runs the check.");
    Ok(EXIT_OK)
}

pub fn cmd_lesson_share(args: &Args) -> Result<i32> {
    let by = super::work::human_word(args)?;
    let project = maybe_project()
        .unwrap_or_else(|| Project::new(std::env::current_dir().unwrap_or_else(|_| ".".into())));
    for line in crate::share::share(
        &project,
        &args.first(""),
        args.opt("to"),
        args.opt("run"),
        &by,
    )? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_lesson_shared(_args: &Args) -> Result<i32> {
    say(&crate::share::page()?);
    Ok(EXIT_OK)
}

pub fn cmd_lesson_withdraw(args: &Args) -> Result<i32> {
    for line in crate::share::withdraw(&args.first(""))? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_lesson_rm(args: &Args) -> Result<i32> {
    crate::memory::unlearn(&args.first(""))?;
    say(&format!("Removed {}.", args.first("")));
    Ok(EXIT_OK)
}

// --- retro ---------------------------------------------------------------------------------------

pub fn cmd_growth(args: &Args) -> Result<i32> {
    let days = args.number("days").unwrap_or(180.0) as i64;
    let page = if args.flag("gaps") || !args.opt("layer").is_empty() {
        crate::growth::gaps(days, args.opt("layer"))?
    } else {
        crate::growth::draft(days)?
    };
    if args.opt("out").is_empty() {
        say(&page);
    } else {
        say(&format!(
            "Written to {}, readable by you alone.",
            crate::growth::write(args.opt("out"), &page)?.display()
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_estimate(args: &Args) -> Result<i32> {
    say(&crate::estimate::page(
        args.number("days")
            .map_or(crate::estimate::DAYS, |days| days as i64),
    )?);
    Ok(EXIT_OK)
}

pub fn cmd_retro(args: &Args) -> Result<i32> {
    if !args.opt("task").is_empty() {
        say(&crate::lifecycle::retro(&tasks::resolve(
            args.opt("task"),
        )?)?);
        return Ok(EXIT_OK);
    }
    let days = args.number("days").unwrap_or(7.0) as i64;
    let project = if args.flag("all") {
        None
    } else {
        maybe_project()
    };
    let lines = if args.flag("hygiene") {
        retro::hygiene(days, project.as_ref())?
    } else {
        retro::summarize(days, project.as_ref())?
    };
    for line in lines {
        say(&line);
    }
    Ok(EXIT_OK)
}

/// Prepare a task for independent review or follow its delivery through recipient feedback.
pub fn cmd_delivery(args: &Args) -> Result<i32> {
    crate::deliveries::live::command(args)
}

/// `harness record`: the engineer's closure record, read-only. Per project, the current period
/// against the previous equal-length one — closed tasks (exposure), per-closed-task counts of
/// corrections, stop-gate blocks, unsupported claims and decisions, each kept check's hits, and
/// authorization usage. No composite score; nothing is relaxed. A period with fewer than three
/// closed tasks is not comparable; periods crossing a model change are reported per model.
pub fn cmd_record(args: &Args) -> Result<i32> {
    let file = args.opt("deliveries");
    if !file.is_empty() {
        if !args.opt("project").is_empty() || args.opt("period") != crate::record::DEFAULT_PERIOD {
            bail!("--deliveries takes its projects and time window from the input file");
        }
        let output =
            crate::deliveries::render(file, args.flag("json")).map_err(HarnessError::new)?;
        say(&output);
        return Ok(EXIT_OK);
    }
    let period = args.opt("period");
    let filter = args.opt("project");
    let report = crate::record::report(
        period,
        if filter.is_empty() {
            None
        } else {
            Some(filter)
        },
        util::now(),
    )?;
    if args.flag("json") {
        let text = serde_json::to_string_pretty(&report)
            .map_err(|error| HarnessError::new(error.to_string()))?;
        say(&text);
    } else {
        for line in crate::record::render(&report) {
            say(&line);
        }
    }
    Ok(EXIT_OK)
}

// --- RSI adapter ---------------------------------------------------------------------------------

pub fn cmd_rsi_check(args: &Args) -> Result<i32> {
    let dir = args.first("");
    if dir.is_empty() {
        bail!("usage: harness rsi check <dir> [--manifest NAME]");
    }
    let checked = rsi::check_any(Path::new(&dir), args.opt("manifest"))?;
    let candidate = checked.candidate();
    say(&format!(
        "ok {} host={} targets={} bad={} good={}",
        candidate.id,
        candidate.host,
        candidate.targets.len(),
        candidate.bad_evidence.len(),
        candidate.good_evidence.len()
    ));
    if let Some(source) = checked.source() {
        say(&format!(
            "source base={} candidate={} diff={} round={} files={} allowed={}",
            source.base_sha,
            source.candidate_sha,
            source.diff_sha256,
            source.round_id,
            source.changed_files.len(),
            source.allowed_paths.join(",")
        ));
        say(&format!(
            "base branch {} at {}; main checkout untouched",
            source.base_ref, source.base_ref_sha
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_rsi_adopt(args: &Args) -> Result<i32> {
    let dir = args.first("");
    if dir.is_empty() {
        bail!(
            "usage: harness rsi adopt <dir> [--manifest NAME] [--baseline PATH] [--reverify PATH] \
             [--store DIR] [--require-independent-store] [--json]"
        );
    }
    let project = project()?;
    let checked = rsi::check_any(Path::new(&dir), args.opt("manifest"))?;
    let baseline = args
        .given("baseline")
        .filter(|path| !path.is_empty())
        .map(Path::new);
    let reverify = args
        .given("reverify")
        .filter(|path| !path.is_empty())
        .map(Path::new);
    let gate = rsi::StoreGate {
        store: args
            .given("store")
            .filter(|path| !path.is_empty())
            .map(Path::new),
        require_independent: args.flag("require_independent_store"),
    };
    let report = rsi::adopt_checked(&project, &checked, baseline, reverify, &gate)?;
    crate::mission::event(
        &project.root,
        if report.needs_owner {
            "rsi_needs_owner"
        } else {
            "rsi_prepared"
        },
    );
    if args.flag("json") {
        say(&auth::python_json(
            &adopt_json(&report),
            false,
            false,
            Some(2),
        ));
        return Ok(if report.needs_owner {
            EXIT_NOT_DONE
        } else {
            EXIT_OK
        });
    }
    say(&format!("adopted prep for {}", report.candidate_id));
    for step in &report.steps {
        say(&format!("  · {step}"));
    }
    if report.needs_owner {
        if checked.source().is_some() {
            say("owner decision still required — harness did not write the base branch and did not merge");
        } else {
            say("owner decision still required — harness did not write playbooks/tools/config");
        }
        return Ok(EXIT_NOT_DONE);
    }
    Ok(EXIT_OK)
}

/// What `harness rsi adopt --json` prints: the steps, and — for a source candidate — the accept
/// it rests on, down to the kind of store that held the measurement up.
fn adopt_json(report: &rsi::AdoptReport) -> Value {
    let mut out = serde_json::Map::new();
    out.insert(
        "schema".to_string(),
        Value::String(rsi::ADOPT_SCHEMA.to_string()),
    );
    out.insert(
        "candidate".to_string(),
        Value::String(report.candidate_id.clone()),
    );
    out.insert("needs_owner".to_string(), Value::Bool(report.needs_owner));
    out.insert(
        "steps".to_string(),
        Value::Array(report.steps.iter().cloned().map(Value::String).collect()),
    );
    if let Some(accepted) = report.accepted.as_ref() {
        let store = &accepted.backing.store;
        out.insert(
            "reverify".to_string(),
            json!({
                "report": accepted.path,
                "verifier": accepted.verifier,
                "author": accepted.author,
                "fold": accepted.fold,
                "repeats": accepted.repeats,
                "min_gain": accepted.min_gain,
                "mean_delta": accepted.mean_delta,
                "rollback_restored": accepted.rollback_restored,
                "evidence": accepted.evidence,
            }),
        );
        out.insert(
            "backing".to_string(),
            json!({
                "home": accepted.backing.home,
                "records": accepted.backing.records,
                "points": accepted.backing.points,
                "repeats": accepted.backing.repeats,
                "mean_delta": accepted.backing.mean_delta,
                "store": {
                    "kind": store.kind(),
                    "found": store.found,
                    "writable": store.writable,
                    "opening": store.opening,
                    "refused": store.refused,
                    "probed": store.probed,
                    "owned_here": store.owned_here,
                },
            }),
        );
    }
    Value::Object(out)
}

pub fn cmd_rsi_sample(args: &Args) -> Result<i32> {
    let dir = args.first("");
    if dir.is_empty() {
        bail!("usage: harness rsi sample <dir>");
    }
    let report = rsi::make_sample(Path::new(&dir))?;
    say(&format!(
        "sample source candidate in {}",
        report.dir.display()
    ));
    say(&format!("  repo: {}", report.repo.display()));
    say(&format!(
        "  candidate worktree: {}",
        report.worktree.display()
    ));
    say(&format!("  manifest: {}", report.manifest.display()));
    say(&format!(
        "  base={} candidate={} diff={} round_sha256={}",
        report.base_sha, report.candidate_sha, report.diff_sha256, report.round_sha256
    ));
    say(&format!("next: harness rsi check {}", report.dir.display()));
    Ok(EXIT_OK)
}

pub fn cmd_rsi_pr(args: &Args) -> Result<i32> {
    let dir = args.first("");
    if dir.is_empty() {
        bail!("usage: harness rsi pr <dir> [--manifest NAME] [--out PATH]");
    }
    let draft = rsi::pr_draft(Path::new(&dir), args.opt("manifest"))?;
    let out = args.opt("out").trim();
    if out.is_empty() {
        for line in draft.trim_end().split('\n') {
            say(line);
        }
    } else {
        util::atomic_write(Path::new(out), &draft, util::DEFAULT_MODE)?;
        say(&format!("wrote PR draft {out} — review it, then push and open a PR by hand; harness did not merge"));
    }
    Ok(EXIT_OK)
}

pub fn cmd_rsi_rollback(args: &Args) -> Result<i32> {
    let dir = args.first("");
    if dir.is_empty() {
        bail!("usage: harness rsi rollback <dir> [--manifest NAME]");
    }
    let report = rsi::rollback_demo(Path::new(&dir), args.opt("manifest"))?;
    say(&format!("rollback demo for {}", report.candidate_id));
    say(&format!("  rollback instruction: {}", report.rollback));
    for step in &report.steps {
        say(&format!("  · {step}"));
    }
    say(&format!(
        "base tree {} / reverted tree {} — {}",
        report.base_tree,
        if report.reverted_tree.is_empty() {
            "(none)"
        } else {
            &report.reverted_tree
        },
        if report.restored {
            "restored (identical)"
        } else {
            "NOT restored"
        }
    ));
    if !report.base_ref_unchanged {
        bail!(
            "base branch {} moved during the rollback demonstration ({})",
            report.base_ref,
            report.base_ref_sha
        );
    }
    if !report.restored {
        say(&format!(
            "rollback did not restore the base tree: {}",
            report.problem
        ));
        return Ok(EXIT_NOT_DONE);
    }
    Ok(EXIT_OK)
}

/// `harness rsi seeds`: validate the replay-seed catalog, write the blind generator bundle,
/// verify that each seed's start tree fails and fix tree passes, or print the splits and gaps.
pub fn cmd_rsi_seeds(args: &Args) -> Result<i32> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let dir = crate::rsi_seeds::locate_rsi(args.opt("dir"), &cwd)?;
    let (manifest, joined) = crate::rsi_seeds::validate_catalog(&dir)?;
    let gaps = crate::rsi_seeds::load_gaps(&dir)?;
    let mut failed = false;

    let blind = args.opt("blind");
    if !blind.is_empty() {
        let split = if args.opt("split").is_empty() {
            "exploration"
        } else {
            args.opt("split")
        };
        let out = paths::expand_user(blind);
        let bundle = crate::rsi_seeds::write_blind(&out, &joined, split)?;
        say(&format!(
            "blind bundle: {} task(s) for {} in {} (no reference fix, no hidden assertions)",
            bundle.tasks.len(),
            bundle.split,
            out.display()
        ));
        for task in &bundle.tasks {
            say(&format!(
                "  {} start={} — {}",
                task.blind_id,
                &task.card.start_sha[..12],
                task.card.task.title
            ));
        }
        // For whoever runs this, not for the generator: the bundle itself carries only the count.
        for (seed, why) in &bundle.withheld {
            say(&format!("  held back: {seed} — {why}"));
        }
    }

    if args.flag("verify") {
        let repo = crate::rsi_seeds::locate_repo(args.opt("repo"), &dir, &cwd)?;
        let target = if args.opt("target_dir").is_empty() {
            crate::paths::home().join("scratch").join("rsi-seed-target")
        } else {
            paths::expand_user(args.opt("target_dir"))
        };
        let outcomes = crate::rsi_seeds::verify_catalog(&repo, &dir, args.opt("only"), &target)?;
        for outcome in &outcomes {
            say(&outcome.line());
            if !outcome.holds() {
                failed = true;
            }
        }
        let verified = outcomes.iter().filter(|outcome| outcome.holds()).count();
        say(&format!(
            "rsi seeds --verify: {verified} of {} seed(s) verified (base fails, fix passes)",
            outcomes.len()
        ));
    }

    if args.flag("json") {
        let payload = crate::rsi_seeds::catalog_json(&manifest, &joined, gaps.as_ref())?;
        say(&auth::python_json(&payload, false, false, Some(2)));
    } else if args.flag("report") || (blind.is_empty() && !args.flag("verify")) {
        for line in crate::rsi_seeds::report(&manifest, &joined, gaps.as_ref()) {
            say(&line);
        }
    }
    Ok(if failed { EXIT_NOT_DONE } else { EXIT_OK })
}

/// `harness rsi compare`: run a baseline and a candidate harness binary on the same task (same
/// fixture, model, budget and timeout), each in its own scratch HOME, HARNESS_HOME and workdir,
/// and write the item-by-item JSON diff report. Nothing is adopted; unstable results are marked
/// 待复验 and exit 2.
pub fn cmd_rsi_compare(args: &Args) -> Result<i32> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let explicit = args.opt("plan");
    let plan_path = if !explicit.is_empty() {
        paths::expand_user(explicit)
    } else {
        let default = cwd.join("examples/rsi-compare-plan.json");
        if default.is_file() {
            default
        } else {
            bail!(
                "no comparison plan: pass --plan <PATH> (a harness.rsi.compare.plan/v1 JSON file; see examples/rsi-compare-plan.json)"
            );
        }
    };
    let mut plan = crate::rsi_compare::load_plan(&plan_path)?;
    let only = args.given("only").unwrap_or("");
    if !only.is_empty() {
        let wanted: Vec<crate::rsi_compare::Comparison> = plan
            .comparisons
            .iter()
            .filter(|comparison| comparison.id == only)
            .cloned()
            .collect();
        if wanted.is_empty() {
            bail!(
                "no comparison {only:?} in {} (comparisons: {})",
                plan_path.display(),
                plan.comparisons
                    .iter()
                    .map(|comparison| comparison.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        // Keep only the arms the chosen comparison needs, in plan order.
        let labels: Vec<&str> = wanted
            .iter()
            .flat_map(|comparison| [comparison.baseline.as_str(), comparison.candidate.as_str()])
            .collect();
        plan.arms.retain(|arm| labels.contains(&arm.label.as_str()));
        plan.comparisons = wanted;
        crate::rsi_compare::validate_plan(&plan)?;
    }
    let out = if args.opt("out").is_empty() {
        paths::home()
            .join("projects")
            .join("rsi-compare")
            .join(util::slugify(&plan.id, 40))
    } else {
        paths::expand_user(args.opt("out"))
    };
    let bins = if args.opt("bins").is_empty() {
        out.join("bin")
    } else {
        paths::expand_user(args.opt("bins"))
    };
    if args.flag("dry_run") {
        say(&format!(
            "plan {} — {} arm(s) × {} run(s), {} comparison(s)",
            plan.id,
            plan.arms.len(),
            plan.runs,
            plan.comparisons.len()
        ));
        for arm in &plan.arms {
            say(&format!(
                "  arm {}: binary {} ({})",
                arm.label,
                arm.binary,
                if arm.variant.is_empty() {
                    "no variant note"
                } else {
                    &arm.variant
                }
            ));
        }
        for comparison in &plan.comparisons {
            say(&format!(
                "  comparison {} ({}): {} → {}",
                comparison.id, comparison.kind, comparison.baseline, comparison.candidate
            ));
        }
        say(&format!(
            "would run {} time(s), each ≤ {}s, model {} on {}",
            plan.arms.len() * plan.runs,
            plan.runner.timeout_s,
            plan.runner.model,
            plan.runner.cli
        ));
        say(&format!("out: {}", out.display()));
        return Ok(EXIT_OK);
    }
    let plan_text = std::fs::read_to_string(&plan_path).unwrap_or_default();
    let report = crate::rsi_compare::run_plan(
        &plan,
        &plan_path,
        &crate::util::digest(&plan_text, 64),
        &out,
        &bins,
        &mut |line| say(line),
    )?;
    say(&format!("report: {}", out.join("report.json").display()));
    if args.flag("json") {
        say(&auth::python_json(
            &report.to_json()?,
            false,
            false,
            Some(2),
        ));
    } else {
        for line in report.render_lines() {
            say(&line);
        }
    }
    Ok(if report.ok() { EXIT_OK } else { EXIT_NOT_DONE })
}

/// `harness rsi reverify <dir> --spec <holdout.json>`: independent reverification of a source
/// candidate against the verifier's frozen holdout fold. Exit 0 = accept, 2 = reject or
/// insufficient evidence, 1 = usage/input error.
pub fn cmd_rsi_reverify(args: &Args) -> Result<i32> {
    let dir = args.first("");
    if dir.is_empty() {
        bail!("usage: harness rsi reverify <dir> --spec <holdout.json> [--repeats N] [--out DIR] [--json] [--candidate-bin PATH]");
    }
    let spec = args.opt("spec").trim();
    if spec.is_empty() {
        bail!("rsi reverify needs the verifier's holdout spec: --spec <holdout.json>");
    }
    let repeats = args
        .number("repeats")
        .map(|n| n.max(0.0) as usize)
        .unwrap_or(0);
    let options = crate::rsi_reverify::ReverifyOptions {
        repeats,
        out_dir: args.opt("out").to_string(),
        force_fold: args.opt("fold").to_string(),
        rsi_dir: args.opt("rsi").to_string(),
        target_dir: args.opt("target_dir").to_string(),
        candidate_binary: args.opt("candidate_bin").to_string(),
    };
    let report = crate::rsi_reverify::reverify(
        Path::new(&dir),
        args.opt("manifest"),
        Path::new(&paths::expand_user(spec)),
        &options,
    )?;
    if args.flag("json") {
        let json = report.to_json();
        say(&auth::python_json(&json, false, false, Some(2)));
    } else {
        for line in crate::rsi_reverify::render_report(&report) {
            say(&line);
        }
    }
    Ok(match report.decision.as_str() {
        "accept" => EXIT_OK,
        _ => EXIT_NOT_DONE,
    })
}

// --- economics (evaluation) ----------------------------------------------------------------------

pub fn cmd_economics(args: &Args) -> Result<i32> {
    if let Some(layer) = args.given("layer").filter(|layer| !layer.is_empty()) {
        let scored = economics::layer_score(layer, None)?;
        if args.flag("json") {
            say(&auth::python_json(
                &scored.to_json()?,
                false,
                false,
                Some(2),
            ));
        } else {
            for line in scored.render_lines() {
                say(&line);
            }
        }
        return Ok(if scored.reward_ok() {
            EXIT_OK
        } else {
            EXIT_NOT_DONE
        });
    }
    let task = task_ref(args)?;
    let scored = economics::score(&task, None)?;
    if args.flag("json") {
        say(&auth::python_json(
            &scored.to_json()?,
            false,
            false,
            Some(2),
        ));
    } else {
        for line in scored.render_lines() {
            say(&line);
        }
    }
    Ok(if scored.reward_ok() {
        EXIT_OK
    } else {
        EXIT_NOT_DONE
    })
}

pub fn cmd_economics_usage(args: &Args) -> Result<i32> {
    let project = maybe_project()
        .ok_or_else(|| HarnessError::new("not inside a project: usage is read by project"))?;
    let days = args.number("days").unwrap_or(30.0) as i64;
    let only = if args.opt("task").is_empty() {
        String::new()
    } else {
        task_ref(args)?.id
    };
    let prices = match args.opt("pricing") {
        "" => None,
        file => {
            let text = std::fs::read_to_string(file)
                .map_err(|error| HarnessError::new(format!("{file}: {error}")))?;
            Some(economics::ledger::parse_pricing(&text, file)?)
        }
    };
    let report = crate::usage::report(&project, days, &only, prices.as_ref())?;
    if !only.is_empty() {
        crate::mission::usage_observed(&project.root, &report.rows);
    }
    if args.flag("json") {
        let value =
            serde_json::to_value(&report).map_err(|error| HarnessError::new(error.to_string()))?;
        say(&auth::python_json(&value, false, false, Some(2)));
    } else {
        crate::usage::render(&report)
            .iter()
            .for_each(|line| say(line));
    }
    Ok(EXIT_OK)
}

pub fn cmd_economics_diff(args: &Args) -> Result<i32> {
    let before_path = args.opt("before");
    let after_path = args.opt("after");
    if before_path.is_empty() || after_path.is_empty() {
        bail!(
            "compare two Score JSON files: `harness economics diff --before <path> --after <path>` \
             (write them with `harness economics score --json`)"
        );
    }
    let before = economics::load_score(Path::new(before_path))?;
    let after = economics::load_score(Path::new(after_path))?;
    let delta = economics::diff(&before, &after);
    if args.flag("json") {
        say(&auth::python_json(&delta.to_json()?, false, false, Some(2)));
    } else {
        for line in delta.render_lines() {
            say(&line);
        }
    }
    Ok(if delta.allow_keep {
        EXIT_OK
    } else {
        EXIT_NOT_DONE
    })
}

// --- economics round budgets (reserve · settle · reconcile) ---------------------------------------

fn usd_micro(text: &str, what: &str) -> Result<i64> {
    let raw = text.trim().trim_start_matches('$').replace('_', "");
    let value: f64 = raw
        .parse()
        .map_err(|_| HarnessError::new(format!("{what}: {:?} is not an amount in USD", text)))?;
    if !(value >= 0.0) || !value.is_finite() {
        bail!("{what}: {:?} is not an amount in USD", text);
    }
    Ok((value * economics::ledger::MICRO as f64).round() as i64)
}

fn read_event_text(source: &str) -> Result<String> {
    if source == "-" {
        let mut raw = String::new();
        std::io::stdin()
            .read_to_string(&mut raw)
            .map_err(|error| HarnessError::new(error.to_string()))?;
        return Ok(raw);
    }
    let trimmed = source.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return Ok(source.to_string());
    }
    let path = Path::new(source);
    if path.is_file() {
        return std::fs::read_to_string(path)
            .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())));
    }
    Ok(source.to_string())
}

/// The identity flags shared by `reserve` and `settle`: they override what the event base said.
fn apply_identity_flags(args: &Args, event: &mut economics::ledger::Event) {
    if let Some(value) = args.given("call").filter(|v| !v.is_empty()) {
        event.call_id = value.to_string();
    }
    if let Some(value) = args.given("reservation").filter(|v| !v.is_empty()) {
        event.reservation = value.to_string();
    }
    if let Some(value) = args.given("session").filter(|v| !v.is_empty()) {
        event.session = value.to_string();
    }
    if let Some(value) = args.given("run").filter(|v| !v.is_empty()) {
        event.run = value.to_string();
    }
    if let Some(value) = args.given("candidate").filter(|v| !v.is_empty()) {
        event.candidate = value.to_string();
    }
    if let Some(value) = args.given("mainline").filter(|v| !v.is_empty()) {
        event.mainline = value.to_string();
    }
    if let Some(value) = args.given("model").filter(|v| !v.is_empty()) {
        event.model = value.to_string();
    }
}

/// The event `reserve` reads from its flags: identity, the token upper bound and an optional cost
/// upper bound.
fn reserve_event_from_args(args: &Args) -> Result<economics::ledger::Event> {
    let mut event = economics::ledger::Event::default();
    apply_identity_flags(args, &mut event);
    let tokens = args.number("tokens").unwrap_or(0.0) as i64;
    if tokens > 0 {
        // The upper bound is counted as input tokens unless the caller passes `--event`-style
        // breakdown; `reserve` takes a whole-token bound.
        event.usage = Some(economics::ledger::Usage {
            input: tokens,
            ..economics::ledger::Usage::default()
        });
        event.usage_unknown = false;
    }
    if let Some(text) = args.given("cost").filter(|text| !text.trim().is_empty()) {
        event.actual_cost_micro = Some(usd_micro(text, "--cost")?);
    }
    Ok(event)
}

/// The settle flags applied over an event base (from `--event` JSON or an empty event).
fn apply_settle_flags(
    args: &Args,
    base: economics::ledger::Event,
) -> Result<economics::ledger::Event> {
    let mut event = base;
    apply_identity_flags(args, &mut event);
    if let Some(value) = args.given("event_id").filter(|v| !v.is_empty()) {
        event.event_id = value.to_string();
    }
    if let Some(value) = args.given("note").filter(|v| !v.is_empty()) {
        event.note = value.to_string();
    }
    if let Some(attempt) = args.number("attempt").filter(|n| *n > 0.0) {
        event.attempt = attempt as i64;
    }
    let input = args.number("input").unwrap_or(0.0) as i64;
    let output = args.number("output").unwrap_or(0.0) as i64;
    let cache_read = args.number("cache_read").unwrap_or(0.0) as i64;
    let cache_write = args.number("cache_write").unwrap_or(0.0) as i64;
    if input + output + cache_read + cache_write > 0 {
        event.usage = Some(economics::ledger::Usage {
            input,
            output,
            cache_read,
            cache_write,
        });
        event.usage_unknown = false;
    }
    if args.flag("usage_unknown") {
        event.usage = None;
        event.usage_unknown = true;
    }
    if let Some(text) = args
        .given("actual_cost")
        .filter(|text| !text.trim().is_empty())
    {
        event.actual_cost_micro = Some(usd_micro(text, "--actual-cost")?);
    }
    Ok(event)
}

/// Build one settle event from flags, with `--event` JSON as the base when given.
fn settle_event_from_args(args: &Args) -> Result<economics::ledger::Event> {
    let base = if let Some(source) = args.given("event").filter(|text| !text.trim().is_empty()) {
        let text = read_event_text(source)?;
        let events = economics::ledger::parse_events_text(&text, "event")?;
        match events.into_iter().next() {
            Some(first) => first,
            None => bail!("--event holds no usage event"),
        }
    } else {
        economics::ledger::Event::default()
    };
    apply_settle_flags(args, base)
}

pub fn cmd_economics_round(args: &Args) -> Result<i32> {
    for delivery in args.list("effective") {
        let id = args.opt("id");
        if id.is_empty() {
            bail!("--effective needs --id <round>");
        }
        economics::ledger::mark_effective(id, &delivery)?;
        say(&format!("Effective delivery recorded: {delivery}"));
    }
    if args.flag("list") {
        let budgets: Vec<Value> = economics::ledger::list_rounds()?
            .into_iter()
            .map(|id| {
                let budget = economics::ledger::load_budget(&id)?;
                serde_json::to_value(&budget).map_err(|error| HarnessError::new(error.to_string()))
            })
            .collect::<Result<Vec<_>>>()?;
        if args.flag("json") {
            say(&auth::python_json(
                &Value::Array(budgets),
                false,
                false,
                Some(2),
            ));
        } else if budgets.is_empty() {
            say("No rounds yet. Start one: `harness economics round --id round-1 --tokens <n> --cost <usd>`");
        } else {
            for value in &budgets {
                say(&format!(
                    "{} · pricing {} · cap {} token(s) / {}",
                    value["id"].as_str().unwrap_or(""),
                    value["pricing_version"].as_str().unwrap_or(""),
                    value["token_cap"]
                        .as_i64()
                        .map(|t| t.to_string())
                        .unwrap_or_else(|| "none".into()),
                    value["cost_ceiling_micro"]
                        .as_i64()
                        .map(economics::ledger::usd)
                        .unwrap_or_else(|| "none".into())
                ));
            }
        }
        return Ok(EXIT_OK);
    }
    let id = args.opt("id");
    if id.is_empty() {
        bail!("name a round: `harness economics round --id <id> --tokens <n> --cost <usd>`, `--id <id>` to show it, or `--list`");
    }
    let tokens_given = args.given("tokens").filter(|text| !text.is_empty());
    let cost_given = args.given("cost").filter(|text| !text.is_empty());
    let pricing_given = args.given("pricing").filter(|text| !text.is_empty());
    let marked_only = !args.list("effective").is_empty();
    let uncapped = args.flag("uncapped");
    if !uncapped && tokens_given.is_none() && cost_given.is_none() && pricing_given.is_none() {
        if marked_only && !args.flag("json") {
            return Ok(EXIT_OK);
        }
        let budget = economics::ledger::load_budget(id)?;
        if args.flag("json") {
            let value = serde_json::to_value(&budget)
                .map_err(|error| HarnessError::new(error.to_string()))?;
            say(&auth::python_json(&value, false, false, Some(2)));
        } else {
            for line in economics::ledger::budget_lines(&budget) {
                say(&line);
            }
        }
        return Ok(EXIT_OK);
    }
    let token_cap = match tokens_given {
        Some(text) => {
            let n: i64 = text.trim().replace('_', "").parse().map_err(|_| {
                HarnessError::new(format!("--tokens: {:?} is not a whole number", text))
            })?;
            if n <= 0 {
                bail!("--tokens must be positive: a cap of zero dispatches nothing (omit it for no token cap)");
            }
            Some(n)
        }
        None => None,
    };
    let cost_usd = match cost_given {
        Some(text) => {
            let raw = text.trim().trim_start_matches('$').replace('_', "");
            let value: f64 = raw.parse().map_err(|_| {
                HarnessError::new(format!("--cost: {:?} is not an amount in USD", text))
            })?;
            if !(value > 0.0) || !value.is_finite() {
                bail!("--cost must be positive: a ceiling of zero dispatches nothing (omit it for no cost cap)");
            }
            Some(value)
        }
        None => None,
    };
    if uncapped && (token_cap.is_some() || cost_usd.is_some()) {
        bail!("--uncapped cannot be combined with --tokens or --cost: a cap makes a round dispatchable");
    }
    let pricing = pricing_given.map(Path::new);
    let budget = economics::ledger::create_round(id, token_cap, cost_usd, pricing, None)?;
    if args.flag("json") {
        let value =
            serde_json::to_value(&budget).map_err(|error| HarnessError::new(error.to_string()))?;
        say(&auth::python_json(&value, false, false, Some(2)));
    } else {
        for line in economics::ledger::budget_lines(&budget) {
            say(&line);
        }
        if !budget.capped {
            say("Uncapped: replay-only — nothing is dispatched against it.");
        }
    }
    Ok(EXIT_OK)
}

pub fn cmd_economics_reserve(args: &Args) -> Result<i32> {
    let round = args.opt("round");
    let event = reserve_event_from_args(args)?;
    let outcome = if args.flag("no_write") {
        economics::ledger::reserve_dry(round, &event, None)?
    } else {
        economics::ledger::reserve(round, &event, None)?
    };
    emit_reserve(&outcome, args.flag("json"))?;
    Ok(if outcome.ok { EXIT_OK } else { EXIT_NOT_DONE })
}

fn emit_reserve(outcome: &economics::ledger::ReserveOutcome, json: bool) -> Result<()> {
    if json {
        let value =
            serde_json::to_value(outcome).map_err(|error| HarnessError::new(error.to_string()))?;
        say(&auth::python_json(&value, false, false, Some(2)));
    } else {
        for line in outcome.render_lines() {
            say(&line);
        }
    }
    Ok(())
}

pub fn cmd_economics_settle(args: &Args) -> Result<i32> {
    let round = args.opt("round");
    // `--event` may hold one event or a batch; flags apply to every event in it.
    let mut events = Vec::new();
    if let Some(source) = args.given("event").filter(|text| !text.trim().is_empty()) {
        let text = read_event_text(source)?;
        events = economics::ledger::parse_events_text(&text, "event")?;
    }
    if events.is_empty() {
        let event = settle_event_from_args(args)?;
        let outcome = economics::ledger::settle(round, &event, None)?;
        emit_settle(&outcome, args.flag("json"))?;
        return Ok(if outcome.ok { EXIT_OK } else { EXIT_NOT_DONE });
    }
    let mut all_ok = true;
    for base in events {
        let event = apply_settle_flags(args, base)?;
        let outcome = economics::ledger::settle(round, &event, None)?;
        all_ok &= outcome.ok;
        emit_settle(&outcome, args.flag("json"))?;
    }
    Ok(if all_ok { EXIT_OK } else { EXIT_NOT_DONE })
}

fn emit_settle(outcome: &economics::ledger::SettleOutcome, json: bool) -> Result<()> {
    if json {
        let value =
            serde_json::to_value(outcome).map_err(|error| HarnessError::new(error.to_string()))?;
        say(&auth::python_json(&value, false, false, Some(2)));
    } else {
        for line in outcome.render_lines() {
            say(&line);
        }
    }
    Ok(())
}

pub fn cmd_economics_release(args: &Args) -> Result<i32> {
    let outcome = economics::ledger::release(
        args.opt("round"),
        args.opt("target"),
        args.opt("reason"),
        None,
    )?;
    emit_settle(&outcome, args.flag("json"))?;
    Ok(if outcome.ok { EXIT_OK } else { EXIT_NOT_DONE })
}

pub fn cmd_economics_void(args: &Args) -> Result<i32> {
    let outcome = economics::ledger::void(
        args.opt("round"),
        args.opt("target"),
        args.opt("reason"),
        None,
    )?;
    emit_settle(&outcome, args.flag("json"))?;
    Ok(if outcome.ok { EXIT_OK } else { EXIT_NOT_DONE })
}

pub fn cmd_economics_reconcile(args: &Args) -> Result<i32> {
    let round = args.opt("round");
    let effective = args.list("effective");
    let events_given = args.given("events").filter(|text| !text.is_empty());
    let report = if let Some(source) = events_given {
        // Offline replay: events from a file, inline JSON, or stdin with `-`. Nothing is written.
        let events = read_event_text(source)?;
        economics::ledger::replay_events_text(round, &events, "events", &effective)?
    } else if args.flag("offline") {
        bail!("offline replay needs events: `harness economics reconcile --round <id> --offline --events <file|json|->`");
    } else if effective.is_empty() {
        economics::ledger::reconcile(round)?
    } else {
        economics::ledger::reconcile_with_effective(round, &effective)?
    };
    if args.flag("json") {
        say(&auth::python_json(
            &report.to_json()?,
            false,
            false,
            Some(2),
        ));
    } else {
        for line in report.render_lines() {
            say(&line);
        }
    }
    Ok(if report.over_budget {
        EXIT_NOT_DONE
    } else {
        EXIT_OK
    })
}

// --- leases and reclamation ------------------------------------------------------------------------

pub fn cmd_lease_add(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let kind = args.first("");
    let reference = args.positionals.get(1).cloned().unwrap_or_default();
    // The `leases` item and `gc --task` look for the whole id: kept as typed, a part of one would
    // hold no task open.
    let task = match args.opt("task") {
        "" => tasks::get_focus(),
        named => tasks::resolve(named)?.id,
    };
    let lease = leases::add_in(
        project.as_ref(),
        &kind,
        &reference,
        args.opt("ttl"),
        &task,
        args.opt("cleanup"),
        args.opt("note"),
        args.opt("env"),
    )?;
    say(&format!(
        "{} holds {} {} until {}{}{}",
        lease.id,
        lease.kind,
        lease.reference,
        lease.expires,
        if lease.task.is_empty() {
            String::new()
        } else {
            format!(" for {}", lease.task)
        },
        if lease.env.is_empty() {
            String::new()
        } else {
            format!(" ({})", lease.env)
        }
    ));
    Ok(EXIT_OK)
}

pub fn cmd_lease_list(args: &Args) -> Result<i32> {
    let project = if args.flag("all") {
        None
    } else {
        maybe_project()
    };
    let listed = leases::all_leases(project.as_ref(), "")?;
    if listed.is_empty() {
        say("Nothing is held. Register what you start: `harness lease add process <pid>`, `harness lease add path <dir>`.");
    }
    for (lease, info) in &leases::describe_all(listed) {
        let when = if info.expired {
            "expired".to_string()
        } else {
            format!(
                "expires in {}",
                util::human_delta(leases::expires_in(lease)?)
            )
        };
        say(&format!(
            "{} {:<9} {} — {}, {}{}{}",
            lease.id,
            lease.kind,
            lease.reference,
            info.detail,
            when,
            if lease.task.is_empty() {
                String::new()
            } else {
                format!(" — {}", lease.task)
            },
            if lease.env.is_empty() {
                String::new()
            } else {
                format!(" [{}]", lease.env)
            }
        ));
        if lease.auto {
            say(&format!(
                "    registered by a hook{}; given back when session {} is over",
                if lease.note.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", lease.note)
                },
                lease.session
            ));
        }
        if !lease.kept.is_empty() {
            say(&format!("    kept: {}", lease.kept));
        }
    }
    for (pid, name, session) in crate::reclaim::unknown()? {
        say(&format!(
            "unknown   process {pid} ({name}) — session {session} started it, and it may serve others: \
             harness leaves it alone (`harness lease add process {pid}` takes it on)"
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_lease_release(args: &Args) -> Result<i32> {
    let id = args.first("");
    let here = std::env::current_dir().ok();
    let (ok, message, _freed) =
        leases::release_from(here.as_deref(), &id, maybe_project().as_ref())?;
    say(&format!("{}: {}", id, message));
    Ok(if ok { EXIT_OK } else { EXIT_ERROR })
}

/// The files harness was killed over before it could give them their name ([`util::atomic_write`]), with their sizes.
///
/// Nobody runs under the number in the name any more, and nothing has touched the file for an hour: no write takes
/// that long, and a process that is not to be seen may still run, in a container that shares the home. They are
/// looked for in the whole machine home but for the other engineers' and the evidence, which goes when its own time
/// is up. Links are not followed.
///
/// Eight directories are read at a time. Where a security product looks at every one that is opened, 430 of them took
/// 18 seconds one after another and 3 this way.
fn cut_off_writes() -> Vec<(PathBuf, u64)> {
    let (home, engineers) = (paths::home(), crate::machine::engineers_dir());
    let evidence = home.join("evidence");
    let cutoff = util::now() - chrono::TimeDelta::hours(1);
    let look = |directory: &PathBuf| {
        let (mut below, mut left) = (Vec::new(), Vec::new());
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if path != evidence && (*directory != engineers || path == home) {
                    below.push(path);
                }
                continue;
            }
            let writer = entry
                .file_name()
                .to_str()
                .and_then(util::writer_of)
                .filter(|_| kind.is_file());
            if writer.is_none_or(crate::lineage::alive) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.modified().is_ok_and(|at| at < cutoff.into()) {
                left.push((path, meta.len()));
            }
        }
        (below, left)
    };
    let mut found = Vec::new();
    let mut level = vec![crate::machine::machine_home()];
    while !level.is_empty() {
        let looks: Vec<_> = std::thread::scope(|scope| {
            let shares = level.chunks(level.len().div_ceil(8));
            let readers: Vec<_> = shares
                .map(|share| scope.spawn(|| share.iter().map(&look).collect::<Vec<_>>()))
                .collect();
            readers
                .into_iter()
                .flat_map(|reader| reader.join().expect("reading a directory does not panic"))
                .collect()
        });
        level.clear();
        for (below, left) in looks {
            level.extend(below);
            found.extend(left);
        }
    }
    found.sort();
    found
}

pub fn cmd_queue_status(_args: &Args) -> Result<i32> {
    let project = project()?;
    say(&crate::place_slots::status_text(&project.root)?);
    Ok(EXIT_OK)
}

pub fn cmd_queue_run(args: &Args) -> Result<i32> {
    let project = project()?;
    let mut command = remainder(args, "command");
    if command.first().map(String::as_str) == Some("--") {
        command.remove(0);
    }
    let given = args.opt("label");
    let label = if given.is_empty() {
        command.join(" ")
    } else {
        given.to_string()
    };
    crate::place_slots::run_command(&project.root, &label, &command)
}

/// The checkout `gc` is standing in: the project's root when there is one, else the repository the
/// current directory belongs to.
///
/// Not the project alone. `gc` runs, and reclaims leases, outside an adopted project — the whole
/// golden corpus is such a world, and the first draft of this survey was silent there because it
/// asked for a `Project` and got `None`. A checkout nobody has run `harness init` in still collects
/// worktrees, and is still the checkout whose worktrees the engineer wants named.
fn standing_checkout(project: Option<&Project>) -> Option<PathBuf> {
    match project {
        Some(project) => Some(project.root.clone()),
        None => util::git_toplevel(&std::env::current_dir().ok()?),
    }
}

/// A worktree of this checkout's repository that no lease covers.
struct Unleased {
    /// The path as git records it: the word `git worktree remove` takes.
    shown: String,
    /// What it occupies, or `None` when the directory is no longer there.
    size: Option<u64>,
    /// Why git says the record is stale, when it says so.
    prunable: String,
    /// Why somebody locked it, when they did; `locked` alone when they gave no reason.
    locked: Option<String>,
}

/// The worktrees of this checkout's repository that no lease covers.
///
/// `gc` reclaims three books — leases, expired evidence, stale session records — and knew of
/// nothing outside them. A worktree an engineer or an agent tool made by hand is in none of them,
/// so `gc` printed "Nothing to reclaim" beside two prunable worktrees in one session and fifteen,
/// six gigabytes, in another. #558 made `gc` say which books it reads; saying it does not make the
/// worktrees visible. git keeps a book of its own, and that one `gc` can read.
///
/// Reading is the whole of it. `gc` removes a worktree only through a lease, where the session is
/// known to have made it and `release_worktree` has shown nothing uncommitted would go with it. A
/// worktree nobody registered carries neither proof: it may be another session's checkout, or the
/// one somebody is working in right now. The brief's "register only on proof" is why `gc` names
/// these and stops there — a sweeper that guessed would eventually take the wrong one, and that
/// costs more than every worktree it would ever collect.
///
/// Whether the directory is gone is read from the filesystem, not from git's `prunable` line,
/// which older gits do not print; the line is used for its reason when git offers one.
fn unleased_worktrees(root: &Path) -> Vec<Unleased> {
    let (code, listing, _) = util::git(root, &["worktree", "list", "--porcelain"]);
    if code != 0 {
        return Vec::new();
    }
    let held: Vec<PathBuf> = leases::all_leases(None, "")
        .unwrap_or_default()
        .iter()
        .filter(|lease| matches!(lease.kind.as_str(), "worktree" | "path"))
        .map(|lease| util::realpath(Path::new(&lease.reference)))
        .collect();
    let here = util::realpath(root);
    let mut records: Vec<(String, Vec<String>)> = Vec::new();
    for line in listing.lines() {
        match line.strip_prefix("worktree ") {
            Some(path) => records.push((path.to_string(), Vec::new())),
            None if line.trim().is_empty() => {}
            None => {
                if let Some(last) = records.last_mut() {
                    last.1.push(line.to_string());
                }
            }
        }
    }
    let mut found = Vec::new();
    // git prints the main worktree first: that is the repository, not something left behind.
    for (shown, flags) in records.into_iter().skip(1) {
        let path = PathBuf::from(&shown);
        let real = util::realpath(&path);
        if real == here || held.contains(&real) {
            continue;
        }
        let gone = !path.is_dir();
        found.push(Unleased {
            size: if gone {
                None
            } else {
                Some(util::dir_size(&path))
            },
            // The common case says so in harness's own words. git's `prunable` reason is taken only
            // for a record it calls stale while the directory is still there, which is rare and has
            // no other explanation to give; its wording is git's, and changes between gits.
            prunable: if gone {
                "its directory is gone".to_string()
            } else {
                flags
                    .iter()
                    .find_map(|flag| flag.strip_prefix("prunable "))
                    .unwrap_or_default()
                    .to_string()
            },
            locked: flags.iter().find_map(|flag| match flag.as_str() {
                "locked" => Some(String::new()),
                rest => rest.strip_prefix("locked ").map(str::to_string),
            }),
            shown,
        });
    }
    found
}

/// Name them, and say plainly that naming is all `gc` does with them.
fn say_unleased(found: &[Unleased]) {
    if found.is_empty() {
        return;
    }
    let total: u64 = found.iter().filter_map(|tree| tree.size).sum();
    say(&format!(
        "{} {} of this repository {} outside every lease{}. gc does not touch {}:",
        found.len(),
        if found.len() == 1 {
            "worktree"
        } else {
            "worktrees"
        },
        if found.len() == 1 { "is" } else { "are" },
        // A stale record holds nothing; a "0 B" on the headline would read as a measurement.
        if total == 0 {
            String::new()
        } else {
            format!(", {}", util::human_size(total))
        },
        if found.len() == 1 { "it" } else { "them" },
    ));
    for tree in found {
        let mut notes = Vec::new();
        if let Some(size) = tree.size {
            notes.push(util::human_size(size));
        }
        if !tree.prunable.is_empty() {
            notes.push(format!(
                "{}, so `git worktree prune` clears the record",
                tree.prunable
            ));
        }
        match tree.locked.as_deref() {
            Some("") => notes.push("locked, with no reason recorded".to_string()),
            Some(reason) => notes.push(format!("locked: {reason}")),
            None => {}
        }
        say(&format!("  {} ({})", tree.shown, notes.join("; ")));
    }
    if found.iter().any(|tree| tree.locked.is_some()) {
        say(
            "A lock keeps a worktree in place: `git worktree unlock <path>` releases it first. Once released, `harness lease add worktree <path>` puts it under a lease that `gc` can give back.",
        );
    }
    say("Hold one with `harness lease add worktree <path>`, or remove it yourself with `git worktree remove <path>`.");
}

pub fn cmd_gc(args: &Args) -> Result<i32> {
    if crate::task_gc::review(args)? {
        return Ok(EXIT_OK);
    }
    if args.flag("auto") {
        if args.flag("dry_run") || args.flag("release_all") || !args.opt("task").is_empty() {
            bail!("--auto decides by itself what is due: it takes no other option");
        }
        crate::reclaim::run(&mut |line| say(line))?;
        return Ok(EXIT_OK);
    }
    let project = if args.flag("all") {
        None
    } else {
        maybe_project()
    };
    // Outside any project too: the `leases` item of a task made there tells its reader to run this there.
    let task = task_arg(args)?;
    if let Some(project) = project.as_ref().filter(|_| !args.flag("dry_run")) {
        audit::trim(project);
    }
    // Cores take two looks at the processes. Finding out what is due, and what would be refused, takes time, and
    // that goes between the two.
    let processes = leases::all_leases(project.as_ref(), &task)?
        .iter()
        .any(|lease| lease.kind == "process");
    let meter = processes.then(Meter::begin);
    let seen = leases::Processes::default();
    let mut due = leases::due(project.as_ref(), &task, args.flag("release_all"), &seen)?;
    if project.is_none() && !task.is_empty() && !args.flag("all") {
        // What a hook found goes with its session, and where no project is at hand it is another project's.
        due.retain(|(lease, _, _)| !lease.auto);
    }
    let unseen = seen.unseen();
    if let Some(unseen) = &unseen {
        say(unseen);
    }
    let expired = if task.is_empty() {
        evidence::expired(project.as_ref().map(|project| project.id()).as_deref())?
    } else {
        Vec::new()
    };
    let stale = |going: &[PathBuf]| {
        crate::sessions::stale(
            project.as_ref().map(|project| project.id()).as_deref(),
            going,
        )
    };
    let mut sessions = if task.is_empty() {
        let going: Vec<PathBuf> = expired.iter().map(|(day, _)| day.clone()).collect();
        stale(&going)?
    } else {
        Vec::new()
    };
    // The survey is about the checkout gc stands in, which `--all` widens the leases of but does
    // not move. `--task` narrows what is reclaimed, not what the repository holds.
    let elsewhere = if args.flag("all") {
        maybe_project()
    } else {
        None
    };
    let unleased = match standing_checkout(project.as_ref().or(elsewhere.as_ref())) {
        Some(root) => unleased_worktrees(&root),
        None => Vec::new(),
    };
    let cut_off = if task.is_empty() {
        cut_off_writes()
    } else {
        Vec::new()
    };
    if due.is_empty() && expired.is_empty() && sessions.is_empty() && cut_off.is_empty() {
        // Say what was looked at, not that the machine is clean. `gc` reclaims leases, evidence, session
        // records and what writes that were cut off left behind, and nothing else: a temp tree or a
        // process nobody registered is invisible to it. A bare "Nothing to reclaim." was read by an
        // engineer as a statement about the machine, and they left prunable worktrees behind believing
        // the opposite. Worktrees it now reads from git and names below, without touching them; the rest
        // it still cannot see.
        say("Nothing to reclaim: no lease is due, no evidence has expired, no session is stale, no write was cut off.");
        if unleased.is_empty() {
            say("That is what gc reclaims, and this repository's worktree list holds nothing outside a lease either.");
        } else {
            say("That is what gc reclaims.");
        }
        say("A process, a container or a scratch tree nobody registered it still cannot see.");
        say_unleased(&unleased);
        return Ok(if unseen.is_some() {
            EXIT_ERROR
        } else {
            EXIT_OK
        });
    }
    let running: Vec<u32> = due.iter().filter_map(running_pid).collect();
    let refused = if args.flag("dry_run") {
        leases::refusals(&due)
    } else {
        Vec::new()
    };
    let used = meter
        .filter(|_| !running.is_empty())
        .map(|meter| meter.read(&running));
    let mut freed = Tally::default();
    let mut failures = 0;
    if args.flag("dry_run") {
        freed += would_release(&due, refused, used.as_ref());
    }
    for one in due.iter().filter(|_| !args.flag("dry_run")) {
        let lease = &one.0;
        let release = || leases::release(&lease.id, project.as_ref());
        let (released, stopped) = match (&used, running_pid(one)) {
            (Some(used), Some(pid)) => used.stopped(pid, release),
            _ => (release(), Tally::default()),
        };
        let (ok, message, size) = released?;
        freed += stopped;
        freed += Tally::on_disk(size);
        failures += if ok { 0 } else { 1 };
        say(&format!(
            "{} {} {}: {}",
            if ok { "released" } else { "KEPT" },
            lease.kind,
            lease.reference,
            message
        ));
    }
    // Governance owns both sides of the same snapshot, even while background work is paused.
    // Reclaim leases and interrupted writes as usual, without spending a pending approval.
    if (!expired.is_empty() || !sessions.is_empty()) && crate::governance::enabled() {
        say(&format!(
            "KEPT {} expired evidence day(s) and {} old session record(s) for review: harness govern retention-preview",
            expired.len(), sessions.len()
        ));
        sessions.clear();
    } else if !expired.is_empty() {
        let size: u64 = expired.iter().map(|(_path, bytes)| *bytes).sum();
        let days = config::load_engineer()?.retention.evidence_days;
        if args.flag("dry_run") {
            freed.disk += size;
            say(&format!(
                "would delete {} day(s) of evidence older than {} days ({})",
                expired.len(),
                days,
                util::human_size(size)
            ));
        } else {
            freed.disk += evidence::purge(&expired)?;
            say(&format!(
                "deleted {} day(s) of evidence older than {} days",
                expired.len(),
                days
            ));
        }
    }
    if !sessions.is_empty() && !args.flag("dry_run") {
        // To let go of all that takes its time, and somebody may have gone on with a session meanwhile.
        let still = stale(&[])?;
        sessions.retain(|path| still.contains(path));
    }
    if !sessions.is_empty() {
        let size = || {
            sessions
                .iter()
                .map(|path| util::dir_size(path))
                .sum::<u64>()
        };
        let before = size();
        if args.flag("dry_run") {
            freed.disk += before;
            say(&format!(
                "would delete {} session record(s) with no transcript left, untouched for 30 days",
                sessions.len()
            ));
        } else {
            crate::sessions::sweep(&sessions)?;
            freed.disk += before.saturating_sub(size());
            say(&format!("deleted {} old session record(s)", sessions.len()));
        }
    }
    if !cut_off.is_empty() {
        let mut size = 0u64;
        let mut deleted = 0;
        for (path, bytes) in &cut_off {
            if !args.flag("dry_run") {
                if let Err(error) = std::fs::remove_file(path) {
                    failures += 1;
                    say(&format!("KEPT {}: {}", path.display(), error));
                    continue;
                }
            }
            size += bytes;
            deleted += 1;
        }
        freed.disk += size;
        say(&format!(
            "{} {} file(s) of writes that were cut off ({})",
            if args.flag("dry_run") {
                "would delete"
            } else {
                "deleted"
            },
            deleted,
            util::human_size(size)
        ));
    }
    say(&freed.sentence(if args.flag("dry_run") {
        "Would reclaim"
    } else {
        "Reclaimed"
    }));
    if !args.flag("dry_run") {
        let mut fields = vec![
            ("freed", json!(freed.disk)),
            ("leases", json!(due.len())),
            ("failures", json!(failures)),
            ("unleased_worktrees", json!(unleased.len())),
        ];
        if used.is_some() {
            fields.push(("memory", json!(freed.memory)));
            fields.push(("cores", json!((freed.cores * 10.0).round() / 10.0)));
        }
        if freed.unmeasured {
            fields.push(("unmeasured", json!(true)));
        }
        journal::log("gc", project.as_ref(), fields);
    }
    // Last, so that what gc did and what it only looked at are never read as one list.
    say_unleased(&unleased);
    Ok(if failures != 0 || unseen.is_some() {
        EXIT_ERROR
    } else {
        EXIT_OK
    })
}

/// The process a lease holds, when it runs.
fn running_pid((lease, info, _): &Due) -> Option<u32> {
    (lease.kind == "process" && info.alive)
        .then(|| lease.reference.parse().ok())
        .flatten()
}

/// The dry run: a line for each lease that is due, and what would be given back. What the release would refuse
/// is not in the sum.
fn would_release(due: &[Due], refused: Vec<Option<String>>, used: Option<&Reading>) -> Tally {
    let mut pids = BTreeSet::new();
    let mut paths = BTreeMap::new();
    let mut out = Tally::default();
    for (one, stays) in due.iter().zip(refused) {
        let (lease, info, reason) = one;
        if let Some(why) = stays {
            say(&format!(
                "would keep {} {} {}: {}",
                lease.id, lease.kind, lease.reference, why
            ));
            continue;
        }
        say(&format!(
            "would release {} {} {} ({}; {})",
            lease.id, lease.kind, lease.reference, reason, info.detail
        ));
        match (running_pid(one), info.size) {
            (Some(pid), _) => pids.extend(used.iter().flat_map(|used| used.family(pid))),
            (None, Some(size)) => drop(paths.insert(Path::new(&lease.reference), size)),
            (None, None) => out.unmeasured |= info.alive, // a container, or what only a cleanup command knows
        }
    }
    if let Some(used) = used {
        out += used.sum(pids);
    }
    // One inside another goes with it.
    let inside = |path: &Path| {
        path.ancestors()
            .skip(1)
            .any(|above| paths.contains_key(above))
    };
    out.disk += paths
        .iter()
        .filter(|(path, _)| !inside(path))
        .map(|(_, size)| size)
        .sum::<u64>();
    out
}

// --- plumbing ---------------------------------------------------------------------------------------

pub fn cmd_hook(args: &Args) -> Result<i32> {
    let agent = if args.opt("agent").is_empty() {
        "auto"
    } else {
        args.opt("agent")
    };
    Ok(hooks::main(&args.first(""), agent))
}

/// The one channel adapter harness ships (`integrations::CHANNELS` in the Python).
fn channels() -> &'static [&'static str] {
    &["key"]
}

pub fn cmd_channel(args: &Args) -> Result<i32> {
    let name = args.first("");
    if !channels().contains(&name.as_str()) {
        bail!(
            "no channel adapter {} (have: {})",
            repr(&name),
            channels().join(", ")
        );
    }
    let mut raw = String::new();
    std::io::stdin()
        .read_to_string(&mut raw)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    let event: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&raw)
            .map_err(|_| HarnessError::new("the channel adapter expects one JSON event on stdin"))?
    };
    let event = if event.is_object() { event } else { json!({}) };
    Ok(integrations::channel(&name, &event)?)
}

pub fn cmd_self(args: &Args) -> Result<i32> {
    let root = source_root();
    let action = args.first("");
    let installed = crate::update::Install::here();
    match (action.as_str(), &installed) {
        ("path", _) => {
            say(&root.to_string_lossy());
            Ok(EXIT_OK)
        }
        ("changes", _) => {
            say(&crate::update::changes(args.flag("short")));
            Ok(EXIT_OK)
        }
        ("refresh", _) => {
            crate::update::refresh(&mut say)?;
            Ok(EXIT_OK)
        }
        ("update", Some(install)) => {
            crate::update::update(install, &mut say)?;
            Ok(EXIT_OK)
        }
        ("rollback", Some(install)) => {
            crate::update::rollback(install, &mut say)?;
            // Whoever waits for this engineer should not go on to what was just taken off here.
            if let Some(line) = crate::exchange::unvouch(Some(crate::VERSION))? {
                say(&line);
            }
            Ok(EXIT_OK)
        }
        ("trial", _) => {
            say(&crate::trial::page()?);
            Ok(EXIT_OK)
        }
        ("vouch", _) if args.flag("withdraw") => {
            match crate::exchange::unvouch(None)? {
                Some(line) => say(&line),
                None => bail!("you vouch for no release"),
            }
            Ok(EXIT_OK)
        }
        ("vouch", _) => {
            let by = super::work::human_word(args)?;
            for line in crate::trial::vouch(
                installed
                    .as_ref()
                    .is_some_and(crate::update::Install::is_release),
                &by,
            )? {
                say(&line);
            }
            Ok(EXIT_OK)
        }
        ("rollback", None) => {
            bail!(
                "this harness was not put here by the installer: there is no earlier version kept"
            )
        }
        ("update", None) => {
            if !root.join(".git").exists() {
                bail!(
                    "{} is not a git checkout: update it the way you installed it",
                    root.display()
                );
            }
            let (code, out, err) =
                util::git_timed(&root, &["pull", "--ff-only"], Duration::from_secs(300), &[]);
            say(if out.is_empty() { &err } else { &out });
            if code == 0 {
                let head: String = util::git_head(&root).chars().take(10).collect();
                say(&format!(
                    "Now at {}. Run `harness integrate` if `harness doctor` reports anything out of date.",
                    head
                ));
            }
            Ok(if code == 0 { EXIT_OK } else { EXIT_ERROR })
        }
        _ => bail!("unknown action {}", repr(&action)),
    }
}

// --- asks (0.3) -------------------------------------------------------------------------------------

pub fn cmd_ask_add(args: &Args) -> Result<i32> {
    let task = task_ref(args)?.id;
    let by = if args.opt("by").is_empty() {
        None
    } else {
        Some(args.opt("by"))
    };
    let ask = asks::question(
        &task,
        &args.first(""),
        args.opt("who"),
        args.opt("needed_for"),
        args.opt("why"),
        by,
        args.opt("default"),
    )?;
    say(&asks::render(&task, &ask));
    say(&format!(
        "Written as draft {}: `harness ask send {} --channel …` sends it.",
        ask.id, ask.id
    ));
    Ok(EXIT_OK)
}

pub fn cmd_ask_list(args: &Args) -> Result<i32> {
    let task = task_ref(args)?.id;
    let listed = asks::load(&task)?;
    if args.flag("json") {
        let asks = listed
            .iter()
            .map(serde_json::to_value)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|error| HarnessError::new(error.to_string()))?;
        return say_json(
            snapshot::ASKS,
            vec![("task", Value::String(task)), ("asks", Value::Array(asks))],
        );
    }
    if listed.is_empty() {
        say(&format!("No asks recorded for {}.", task));
        return Ok(EXIT_OK);
    }
    for ask in &listed {
        say(&format!("{} [{}] — {}", ask.id, ask.status, ask.who));
        for line in asks::render(&task, ask).lines().skip(1) {
            say(line);
        }
    }
    Ok(EXIT_OK)
}

fn say_sent_ask(task: &str, sent: &asks::Ask) {
    say(&format!("{} [{}] — {}", sent.id, sent.status, sent.who));
    say(&asks::render(task, sent));
    let record = sent
        .sent
        .as_ref()
        .expect("a sent ask carries where it went");
    say(&format!("  sent via {}", record.channel));
    if !record.reference.is_empty() {
        say(&format!("  where: {}", record.reference));
    }
    if !record.note.is_empty() {
        say(&format!("  note: {}", record.note));
    }
    if record.channel == "engineer" && record.reference.starts_with('@') {
        crate::commands::team::nudge();
        if let Some(state) =
            crate::team::features::ask_delivery(&crate::paths::home(), task, &sent.id)
        {
            say(&format!("  delivery: {state}"));
        }
    }
}

pub fn cmd_ask_send(args: &Args) -> Result<i32> {
    let task = task_ref(args)?.id;
    let id = args.first("");
    let channel = if args.opt("to").trim().starts_with('@') {
        "engineer"
    } else if args.opt("channel").is_empty() {
        "notify"
    } else {
        args.opt("channel")
    };
    let where_to = if channel == "engineer" {
        args.opt("to")
    } else {
        args.opt("where")
    };
    let mut target = String::new();
    if args.flag("assist") {
        if id.trim().is_empty() || !where_to.starts_with('@') || channel != "engineer" {
            bail!("--assist requires one draft id and --to @member");
        }
        let current = tasks::load(&task)?;
        let source = crate::paths::require_project(Some(Path::new(&current.root)), true)?;
        if source.root != Path::new(&current.root) {
            bail!("the task's checkout changed");
        }
        target = crate::team::features::assist::identity(&source);
        if !target.starts_with("git:") {
            bail!("--assist requires a shared repository identity from origin");
        }
    }
    if channel == "engineer" && where_to.trim().starts_with('@') {
        let drafts: Vec<_> = asks::load(&task)?
            .into_iter()
            .filter(|a| a.status == asks::DRAFT && (id.is_empty() || a.id == id))
            .collect();
        if !drafts.is_empty() {
            let details = drafts
                .iter()
                .map(|d| d.what.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            let mark = serde_json::json!([task, target, drafts]).to_string();
            let what = format!(
                "Send {} to {where_to} {target}: {details}",
                if target.is_empty() {
                    "ask"
                } else {
                    "assistance request"
                }
            );
            if let Some(code) = crate::commands::team::authorized(where_to, &what, &mark)? {
                return Ok(code);
            }
        }
    }
    if id.trim().is_empty() {
        // No id: every draft of the task goes, as the help says.
        let sent = asks::send_all(&task, channel, where_to, args.opt("note"))?;
        if sent.is_empty() {
            say(&format!("No draft asks on {task} — nothing to send."));
            return Ok(EXIT_OK);
        }
        for ask in &sent {
            say_sent_ask(&task, ask);
        }
        return Ok(EXIT_OK);
    }
    let sent = asks::send_scoped(&task, &id, channel, where_to, args.opt("note"), &target)?;
    say_sent_ask(&task, &sent);
    Ok(EXIT_OK)
}

/// Record a follow-up on a sent ask: who was contacted and what they said; `--by` moves the
/// date agreed.
pub fn cmd_ask_followup(args: &Args) -> Result<i32> {
    let task = task_ref(args)?.id;
    let id = args.first("");
    let note = args.opt("note");
    let by = args.given("by").filter(|by| !by.trim().is_empty());
    let ask = asks::followup(&task, &id, note, by)?;
    say(&format!(
        "Followed up {} — {}",
        ask.id,
        if note.trim().is_empty() {
            "a new date was agreed".to_string()
        } else {
            note.trim().to_string()
        }
    ));
    if let Some(by) = &ask.by {
        say(&format!("  needed by: {}", by));
    }
    Ok(EXIT_OK)
}

/// Agree a new date for a sent ask: the old date stops reminding; the new one reminds once when
/// it passes.
pub fn cmd_ask_reschedule(args: &Args) -> Result<i32> {
    let task = task_ref(args)?.id;
    let id = args.first("");
    let ask = asks::reschedule(&task, &id, args.opt("by"), args.opt("note"))?;
    say(&format!(
        "Rescheduled {} — needed by {}",
        ask.id,
        ask.by.as_deref().unwrap_or("as soon as possible")
    ));
    if !args.opt("note").trim().is_empty() {
        say(&format!(
            "  note: {}",
            util::one_line(args.opt("note"), 160)
        ));
    }
    Ok(EXIT_OK)
}

/// Answer a peer ask in this engineer's mailbox: the reply goes back to the asker's mailbox.
pub fn cmd_ask_reply(args: &Args) -> Result<i32> {
    let id = args.first("");
    let what = args.positionals.get(1).cloned().unwrap_or_default();
    if !args.opt("commit").is_empty() && !args.flag("resolved") {
        bail!("--commit requires --resolved");
    }
    let resolved = args.flag("resolved").then_some(args.opt("commit"));
    if let Some(ask) = asks::peer_pending()
        .into_iter()
        .find(|a| a.id == id && a.who.starts_with('@'))
    {
        let mark = serde_json::json!([id, what, resolved]).to_string();
        let message = format!(
            "Reply to {} about {id} {}: {what}",
            ask.who,
            resolved.unwrap_or("")
        );
        if let Some(code) = crate::commands::team::authorized(&ask.who, &message, &mark)? {
            return Ok(code);
        }
    }
    let from = asks::reply_scoped(&id, &what, resolved)?;
    if from.starts_with('@') {
        crate::commands::team::nudge();
    }
    say(&format!("Replied to {} (asked by {})", id, from));
    Ok(EXIT_OK)
}

pub fn cmd_ask_answer(args: &Args) -> Result<i32> {
    let task = task_ref(args)?.id;
    let id = args.first("");
    let what = args.positionals.get(1).cloned().unwrap_or_default();
    let from = args.opt("from");
    if !from.is_empty() {
        inbox::get(&project()?, from)?;
    }
    let answered = asks::answer_from(&task, &id, &what, from)?;
    let what_was = answered
        .answer
        .as_ref()
        .map(|answer| answer.what.clone())
        .unwrap_or_default();
    say(&format!("Answered {} — {}", id, what_was));
    say("It is off the board.");
    Ok(EXIT_OK)
}

pub fn cmd_ask_withdraw(args: &Args) -> Result<i32> {
    let task = task_ref(args)?.id;
    let id = args.first("");
    let gone = asks::withdraw(&task, &id, args.opt("why"))?;
    let why = gone
        .rest
        .get("withdrawn_why")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if gone
        .sent
        .as_ref()
        .is_some_and(|sent| sent.reference.starts_with('@'))
    {
        crate::commands::team::nudge();
    }
    say(&format!("Withdrawn {} — {}", id, why));
    Ok(EXIT_OK)
}

pub fn cmd_ask_board(args: &Args) -> Result<i32> {
    let _ = args;
    let board = asks::board()?;
    if board.is_empty() {
        say("Nothing is waiting on anybody.");
        return Ok(EXIT_OK);
    }
    for (task, ask) in &board {
        say(&format!("{} ({}) [{}]", task.title, task.id, task.state));
        for line in asks::render(&task.id, ask).lines().skip(1) {
            say(line);
        }
        if ask
            .sent
            .as_ref()
            .is_some_and(|sent| sent.channel == "engineer" && sent.reference.starts_with('@'))
        {
            if let Some(state) =
                crate::team::features::ask_delivery(&crate::paths::home(), &task.id, &ask.id)
            {
                say(&format!("  delivery: {state}"));
            }
        }
        say("");
    }
    Ok(EXIT_OK)
}

// --- a fix made by hand, and the tool manifest (0.3) -------------------------------------------------

pub fn cmd_tool_note(args: &Args) -> Result<i32> {
    let mut task = task_ref(args)?;
    let failed = args.first("");
    let passed = args.positionals.get(1).cloned().unwrap_or_default();
    let because = args.opt("because");
    tools::note(&mut task, &failed, &passed, &because)?;
    say(&format!(
        "Noted {} → {} on {}: {}",
        failed, passed, task.id, because
    ));
    say("The stop gate takes the note instead of a change to the repository's tool.");
    Ok(EXIT_OK)
}

pub fn cmd_tool_learn(args: &Args) -> Result<i32> {
    let project = project()?;
    let mut task = task_ref(args)?;
    let failed = args.opt("failed");
    let passed = args.opt("passed");
    let step = tools::learn(
        &mut task,
        &project.root,
        failed,
        passed,
        args.opt("what"),
        args.opt("run"),
        Some(args.opt("check")).filter(|check| !check.is_empty()),
        Some(args.opt("name")).filter(|name| !name.is_empty()),
    )?;
    say(&format!(
        "Learned as the step `{}` in {} — it runs before what failed{}.",
        step.name,
        tools::MANIFEST,
        match step.check.as_deref() {
            Some(check) => format!(", and is skipped while `{check}` passes"),
            None => String::new(),
        }
    ));
    say("The scripts and skills under .harness/tools are written again: commit them with your change.");
    Ok(EXIT_OK)
}

pub fn cmd_tool_declare(args: &Args) -> Result<i32> {
    let project = project()?;
    let name = args.opt("name");
    let need = args.opt("need");
    let check = Some(args.opt("check")).filter(|check| !check.is_empty());
    let runs = args.list("runs");
    let toolchain = tools::declare(&project.root, name, need, check, &runs)?;
    say(&format!(
        "Declared the toolchain `{}` in {} — a [[toolchain]] entry naming {} and {}. Nothing is installed: the check only says what this machine lacks.",
        toolchain.name,
        tools::MANIFEST,
        runs.first().map(String::as_str).unwrap_or("?"),
        runs.get(1).map(String::as_str).unwrap_or("?"),
    ));
    say("The scripts and skills under .harness/tools are written again: commit them with your change.");
    Ok(EXIT_OK)
}

pub fn cmd_tool_change(args: &Args) -> Result<i32> {
    let mut task = task_ref(args)?;
    let failed = args.opt("failed");
    let passed = args.opt("passed");
    let what = args.opt("what");
    let files = args.list("file");
    tools::change(&mut task, failed, passed, what, &files)?;
    say(&format!(
        "Recorded the tool change on {}: {} → {} — {}",
        task.id, failed, passed, what
    ));
    say("The stop gate takes this change for that pair: it names both runs.");
    Ok(EXIT_OK)
}

pub fn cmd_tool_generate(_args: &Args) -> Result<i32> {
    let project = project()?;
    let written = tools::generate(&project.root)?;
    say(&format!(
        "Generated {} file(s) under {} from {}.",
        written.len(),
        tools::SCRIPTS,
        tools::MANIFEST
    ));
    Ok(EXIT_OK)
}

pub fn cmd_tool_check(_args: &Args) -> Result<i32> {
    let project = project()?;
    let drifted = tools::drift(&project.root)?;
    if drifted.is_empty() {
        say(&format!(
            "{} is as {} generates it.",
            tools::SCRIPTS,
            tools::MANIFEST
        ));
        return Ok(EXIT_OK);
    }
    for line in &drifted {
        say(line);
    }
    say(&format!(
        "Never edit a generated file: `harness tool generate` writes the set again from {}.",
        tools::MANIFEST
    ));
    Ok(EXIT_NOT_DONE)
}

pub fn cmd_bootstrap(args: &Args) -> Result<i32> {
    let root = std::env::current_dir().map_err(|error| HarnessError::new(error.to_string()))?;
    if args.flag("environments") {
        say(&crate::bootstrap::render_environments(
            &crate::bootstrap::find_environments(&root),
        ));
        return Ok(EXIT_OK);
    }
    if args.flag("linters") {
        let project = crate::paths::Project::new(&root);
        let items = project
            .config()
            .map(|config| config.dod.item.clone())
            .unwrap_or_default();
        let commands: Vec<String> = std::iter::once(crate::tasks::gate_for(&root)?)
            .chain(items.into_iter().map(|item| item.run))
            .collect();
        say(&crate::linters::render(&root, &commands));
        return Ok(EXIT_OK);
    }
    if args.flag("boundaries") {
        let owners = crate::paths::Project::new(&root)
            .config()
            .map(|config| config.owners.clone())
            .unwrap_or_default();
        say(&crate::boundaries::render(&root, &owners));
        return Ok(EXIT_OK);
    }
    if args.flag("write") {
        if tools::write(&root)?.is_some() {
            say("Wrote .harness/tools.toml and the tools under .harness/tools/. Review them, adjust them, and commit them with your change.");
        } else {
            say("Kept .harness/tools.toml: it is already somebody's work — steps learned the hard way live in it.");
        }
        Ok(EXIT_OK)
    } else {
        let manifest = tools::propose(&root)?;
        say(&manifest.to_text()?);
        Ok(EXIT_OK)
    }
}

// --- dispatch ---------------------------------------------------------------------------------------

/// The commands of this file, by the path typed on the command line; `None` when the path is
/// another file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "auth list" => cmd_auth_list,
        "auth show" => cmd_auth_show,
        "auth codex" | "auth codex-dialog" | "auth codex-reply" => cmd_auth_codex,
        "auth codex-list" => cmd_auth_codex_list,
        "auth codex-reply-list" => cmd_auth_codex_reply_list,
        "auth request" => cmd_auth_request,
        "auth audit" => cmd_auth_audit,
        "auth wait" => cmd_auth_wait,
        "auth approve" => cmd_auth_approve,
        "auth deny" => cmd_auth_deny,
        "auth plan" => cmd_auth_plan,
        "auth withdraw" => cmd_auth_withdraw,
        "auth replay" => cmd_auth_replay,
        "auth grants" => cmd_auth_grants,
        "auth grant" => cmd_auth_grant,
        "auth revoke" => cmd_auth_revoke,
        "auth channel" => cmd_auth_channel,
        "auth policy" => cmd_auth_policy,
        "auth check" => cmd_auth_check,
        "auth packs" => cmd_auth_packs,
        "verify" => cmd_verify,
        "prove" => cmd_prove,
        "evidence list" => cmd_evidence_list,
        "evidence show" => cmd_evidence_show,
        "evidence mirror" => cmd_evidence_mirror,
        "tools" => cmd_tools,
        "x" => cmd_x,
        "report" => cmd_report,
        "retro" => cmd_retro,
        "growth" => cmd_growth,
        "estimate" => cmd_estimate,
        "delivery review" | "delivery track" | "delivery effort" | "delivery use"
        | "delivery outcome" | "delivery report" => cmd_delivery,
        "record" => cmd_record,
        "economics score" => cmd_economics,
        "economics diff" => cmd_economics_diff,
        "economics usage" => cmd_economics_usage,
        "economics round" => cmd_economics_round,
        "economics reserve" => cmd_economics_reserve,
        "economics settle" => cmd_economics_settle,
        "economics release" => cmd_economics_release,
        "economics void" => cmd_economics_void,
        "economics reconcile" => cmd_economics_reconcile,
        "rsi check" => cmd_rsi_check,
        "rsi adopt" => cmd_rsi_adopt,
        "rsi sample" => cmd_rsi_sample,
        "rsi pr" => cmd_rsi_pr,
        "rsi rollback" => cmd_rsi_rollback,
        "rsi seeds" => cmd_rsi_seeds,
        "rsi compare" => cmd_rsi_compare,
        "rsi reverify" => cmd_rsi_reverify,
        "lesson add" => cmd_lesson_add,
        "lesson list" => cmd_lesson_list,
        "lesson promote" => cmd_lesson_promote,
        "lesson share" => cmd_lesson_share,
        "lesson shared" => cmd_lesson_shared,
        "lesson withdraw" => cmd_lesson_withdraw,
        "lesson rm" => cmd_lesson_rm,
        "lease add" => cmd_lease_add,
        "lease list" => cmd_lease_list,
        "lease release" => cmd_lease_release,
        "queue status" => cmd_queue_status,
        "queue run" => cmd_queue_run,
        "gc" => cmd_gc,
        "hook" => cmd_hook,
        "channel" => cmd_channel,
        "self" => cmd_self,
        "ask add" => cmd_ask_add,
        "ask list" => cmd_ask_list,
        "ask send" => cmd_ask_send,
        "ask reply" => cmd_ask_reply,
        "ask answer" => cmd_ask_answer,
        "ask followup" => cmd_ask_followup,
        "ask reschedule" => cmd_ask_reschedule,
        "ask withdraw" => cmd_ask_withdraw,
        "ask board" => cmd_ask_board,
        "tool note" => cmd_tool_note,
        "tool learn" => cmd_tool_learn,
        "tool declare" => cmd_tool_declare,
        "tool change" => cmd_tool_change,
        "tool generate" => cmd_tool_generate,
        "tool check" => cmd_tool_check,
        "bootstrap" => cmd_bootstrap,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Args;
    use crate::config::Identity;
    use crate::machine;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use serde_json::Value;
    use std::fs;
    use std::io::Write as _;

    fn golden_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("golden")
    }

    const BASE_TIME: &str = "2026-12-18T10:00:00Z";

    /// Puts the working directory back, whatever happens to the test.
    struct CwdGuard(PathBuf);
    impl Drop for CwdGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    /// The recorder's normalizer (`tests/golden/record.py`, mirrored in `tests/support/mod.rs`),
    /// with one addition: the recorded engineer home is `<seat>/engineer`, the Rust one is
    /// `<seat>/engineer/engineers/<name>`, so the home is folded back onto the recorded shape.
    fn normalize(text: &str, root: &str, repo: &str, engineer_home: &str) -> String {
        use fancy_regex::Regex as FancyRegex;
        fn regex(pattern: &str) -> FancyRegex {
            FancyRegex::new(pattern).expect("a static normalizer pattern")
        }
        let realpath = |path: &str| {
            fs::canonicalize(path)
                .map(|resolved| resolved.to_string_lossy().into_owned())
                .unwrap_or_else(|_| path.to_string())
        };
        let mut substitutions: Vec<(String, String)> = vec![
            (engineer_home.to_string(), "<ROOT>/engineer".to_string()),
            (realpath(engineer_home), "<ROOT>/engineer".to_string()),
            (root.to_string(), "<ROOT>".to_string()),
            (realpath(root), "<ROOT>".to_string()),
            (repo.to_string(), "<REPO>".to_string()),
            (realpath(repo), "<REPO>".to_string()),
        ];
        substitutions.sort_by_key(|(path, _tag)| std::cmp::Reverse(path.len()));
        let mut out = text.to_string();
        for (path, tag) in &substitutions {
            if !path.is_empty() {
                out = out.replace(path, tag);
            }
        }
        let rules = [
            r"(^|[^A-Za-z0-9])([A-Z]{1,2})-[0-9]{8}-[0-9a-f]{6}(?![0-9a-f])",
            r"@[0-9a-f]{8}(?![0-9a-f])",
            r"#[0-9a-f]{10}(?![0-9a-f])",
            r"(?<![\d.])\d+\.\d+s(?![\d])",
            r#"("duration_s": )\d+\.\d+"#,
            r"\([0-9a-f]{10}\)",
            r"(?<![\d.])\d+\.\d+ GB\b",
            r"\bharness \d+\.\d+\.\d+\b",
            r"\bPython \d+\.\d+\.\d+\b",
        ];
        let replaces = [
            "<ID:$2>",
            "@<PLACE>",
            "#<FP>",
            "<DUR>",
            "${1}<DUR>",
            "(<SHA>)",
            "<GB>",
            "harness <VER>",
            "Python <VER>",
        ];
        for (pattern, replacement) in rules.iter().zip(replaces.iter()) {
            out = regex(pattern).replace_all(&out, *replacement).into_owned();
        }
        out
    }

    /// The recorder substitutes `$ROOT` (the seat) and, here, `$ROOT/engineer` (the engineer
    /// home) in a case's paths, scripts and command words.
    fn substitute(text: &str, root: &Path, engineer_home: &str) -> String {
        text.replace("$ROOT/engineer", engineer_home)
            .replace("$ROOT", &root.to_string_lossy())
    }

    fn seat_path(path: &str, root: &Path, engineer_home: &str) -> PathBuf {
        if let Some(rest) = path.strip_prefix("$HOME/") {
            PathBuf::from(engineer_home).join(rest)
        } else {
            PathBuf::from(substitute(path, root, engineer_home))
        }
    }

    /// `auth check`'s grammar: `--tool`, `--path`, `--json`, everything else is the REMAINDER
    /// command (the `cli` lane's parser will fill the same shape).
    fn auth_check_args(rest: &[String]) -> Args {
        let mut args = Args::new("auth check");
        let mut command: Vec<String> = Vec::new();
        let mut index = 0;
        while index < rest.len() {
            match rest[index].as_str() {
                "--tool" => {
                    args.set("tool", json!(rest[index + 1]));
                    index += 2;
                }
                "--path" => {
                    args.set("path", json!(rest[index + 1]));
                    index += 2;
                }
                "--json" => {
                    args.set("json", json!(true));
                    index += 1;
                }
                word => {
                    command.push(word.to_string());
                    index += 1;
                }
            }
        }
        args.set("command", serde_json::to_value(&command).unwrap());
        args
    }

    /// Every recorded `auth check` case, replayed through the command itself: same setup, same
    /// files, same command words, and the output compared after the same normalization.
    #[test]
    fn auth_check_replays_the_recorded_corpus() {
        let cases: Value = serde_json::from_str(
            &fs::read_to_string(golden_dir().join("cases/auth-check.json"))
                .expect("the recorded cases"),
        )
        .unwrap();
        let expected: Value = serde_json::from_str(
            &fs::read_to_string(golden_dir().join("expected/auth-check.json"))
                .expect("the recorded results"),
        )
        .unwrap();
        // The lock first: the repository is built with the `PATH` of the process, and the working directory is
        // process-wide too, and is put back before the lock is let go.
        let mut home = Home::new("gates-golden-home-");
        let base = TempDir::new("gates-golden-").unwrap();
        let repo = base.path().join("proj");
        testutil::repository(&repo);
        // As the recorder's: the remote is a directory beside the checkout.
        let origin = base
            .path()
            .join("origin.git")
            .to_string_lossy()
            .into_owned();
        let added = std::process::Command::new("git")
            .args(["remote", "add", "origin", &origin])
            .current_dir(&repo)
            .status();
        assert!(added.expect("git runs").success());
        let _cwd = CwdGuard(std::env::current_dir().unwrap());
        std::env::set_current_dir(&repo).unwrap();
        home.set_more("HARNESS_NOW", BASE_TIME);
        let repo_string = repo.to_string_lossy().into_owned();

        let mut checked = 0;
        let mut failures: Vec<String> = Vec::new();
        for case in cases["cases"].as_array().expect("cases is a list") {
            let id = case["id"].as_str().unwrap_or_default().to_string();
            let seat = base.path().join("seats").join(id.replace('/', "__"));
            let engineer_home = seat
                .join("engineer")
                .join("engineers")
                .join(machine::DEFAULT_NAME)
                .to_string_lossy()
                .into_owned();
            home.set_more("HARNESS_HOME", seat.join("engineer").to_str().unwrap());
            config::forget();
            auth::forget();
            let identity = Identity {
                name: "Ada".to_string(),
                role: "backend engineer".to_string(),
                ..Identity::default()
            };
            machine::create(machine::DEFAULT_NAME, &identity, false)
                .unwrap_or_else(|error| panic!("{}: setup: {}", id, error.message));
            // The recorder's seat is `harness setup` and then `[auth] channels = ["test"]`. A
            // case's `setup` appends to engineer.toml: which table a line lands in is part of the
            // recorded world (`policy-protected-branch-named` adds a protected branch that way).
            fs::OpenOptions::new()
                .append(true)
                .open(paths::engineer_config())
                .and_then(|mut file| file.write_all(b"\n[auth]\nchannels = [\"test\"]\n"))
                .unwrap_or_else(|error| panic!("{}: seat: {}", id, error));
            for (path, content) in case
                .get("files")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                let target = seat_path(path, &seat, &engineer_home);
                fs::create_dir_all(target.parent().expect("the file's directory")).unwrap();
                fs::write(
                    &target,
                    substitute(content.as_str().unwrap_or(""), &seat, &engineer_home),
                )
                .unwrap_or_else(|error| panic!("{}: {}: {}", id, path, error));
            }
            for script in case
                .get("setup")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let script = substitute(script.as_str().unwrap_or(""), &seat, &engineer_home);
                let status = std::process::Command::new("/bin/sh")
                    .arg("-c")
                    .arg(&script)
                    .status()
                    .unwrap_or_else(|error| panic!("{}: setup: {}", id, error));
                assert!(status.success(), "{}: setup failed: {}", id, script);
            }

            for step in case["steps"].as_array().expect("steps") {
                let argv: Vec<String> = step["argv"]
                    .as_array()
                    .expect("argv")
                    .iter()
                    .map(|word| substitute(word.as_str().unwrap_or(""), &seat, &engineer_home))
                    .collect();
                assert_eq!(&argv[..2], ["auth", "check"], "{}: an auth check step", id);
                let args = auth_check_args(&argv[2..]);
                let (cell, guard) = crate::commands::capture();
                let outcome = cmd_auth_check(&args);
                drop(guard);
                let (exit, err) = match outcome {
                    Ok(code) => (code, String::new()),
                    Err(error) => (error.exit_code, format!("harness: {}\n", error.message)),
                };
                // `say` ended every line with a newline; an error that came before any line
                // printed nothing at all.
                let printed = cell.borrow().text();
                let out = if printed.is_empty() {
                    String::new()
                } else {
                    format!("{}\n", printed)
                };
                let got = json!({
                    "step": 0,
                    "exit": exit,
                    "out": normalize(&out, &seat.to_string_lossy(), &repo_string, &engineer_home),
                    "err": normalize(&err, &seat.to_string_lossy(), &repo_string, &engineer_home),
                });
                let want = &expected["cases"][&id]["expect"][0];
                if got != *want {
                    failures.push(format!("FAIL {}\n  want {}\n  got  {}", id, want, got));
                }
                checked += 1;
            }
        }
        for failure in &failures {
            println!("{}", failure);
        }
        assert!(
            failures.is_empty(),
            "{} of {} recorded auth-check case(s) differ from the Python oracle",
            failures.len(),
            checked
        );
    }
}

#[cfg(test)]
mod command_tests {
    use super::*;
    use crate::cli::Args;
    use crate::config::Identity;
    use crate::handoff;
    use crate::machine;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use std::ffi::OsString;
    use std::fs;

    const NOW: &str = "2026-12-18T10:00:00Z";

    /// What one command wrote on the wire, as `support.Result` did in the Python.
    struct Outcome {
        code: i32,
        out: String,
        err: String,
    }

    impl Outcome {
        fn ends_with(self, tag: &str, code: i32) -> Outcome {
            assert_eq!(
                self.code, code,
                "harness {}: exit {:?}\n--- stdout\n{}\n--- stderr\n{}",
                tag, self.code, self.out, self.err
            );
            self
        }
        fn says(self, needle: &str) -> Outcome {
            assert!(
                self.out.contains(needle),
                "stdout is missing {:?}:\n{}",
                needle,
                self.out
            );
            self
        }
        fn refuses_with(self, needle: &str) -> Outcome {
            assert!(
                self.err.contains(needle),
                "stderr is missing {:?}:\n{}",
                needle,
                self.err
            );
            self
        }
    }

    /// Puts the working directory back, whatever happens to the test.
    struct CwdGuard(PathBuf);
    impl Drop for CwdGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    /// A scratch machine with engineer Ada and an adopted repository `demo` on `main`, with a
    /// bare remote — the Python `Sandbox(engineer=True, project=True)`. Holds the environment
    /// lock for its whole life, so its runs may change variables.
    struct Sandbox {
        // Dropped first, while `home` still holds the lock.
        _cwd: CwdGuard,
        home: Home,
        tree: TempDir,
        repo: PathBuf,
    }

    impl Sandbox {
        fn new(tag: &str) -> Sandbox {
            let mut home = Home::new(tag);
            home.set_more("HARNESS_NOW", NOW);
            for marker in auth::AGENT_MARKERS {
                home.set_more(marker, "");
            }
            for name in [
                "HARNESS_DELEGATED",
                "HARNESS_DRIVEN",
                "HARNESS_HUMAN_CHANNEL",
                "HARNESS_SESSION",
                "HARNESS_HOOKS",
                "HARNESS_PROJECT",
                "VISUAL",
                "EDITOR",
            ] {
                home.set_more(name, "");
            }
            let tree = TempDir::new(tag).unwrap();
            let repo = tree.path().join("repo");
            testutil::repository(&repo);
            fs::write(repo.join("app.txt"), "hello\n").unwrap();
            testutil::git(&repo, &["git", "add", "-A"]);
            testutil::git(
                &repo,
                &[
                    "git",
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-q",
                    "-m",
                    "initial",
                ],
            );
            let remote = tree.path().join("remote.git");
            testutil::git(
                tree.path(),
                &[
                    "git",
                    "init",
                    "-q",
                    "--bare",
                    "-b",
                    "main",
                    remote.to_str().unwrap(),
                ],
            );
            testutil::git(
                &repo,
                &["git", "remote", "add", "origin", remote.to_str().unwrap()],
            );
            testutil::git(&repo, &["git", "push", "-q", "-u", "origin", "main"]);
            let identity = Identity {
                name: "Ada".to_string(),
                role: "backend engineer".to_string(),
                ..Identity::default()
            };
            machine::create(machine::DEFAULT_NAME, &identity, false).unwrap();
            config::set_value(
                &paths::engineer_config(),
                "auth",
                "channels",
                &json!(["test"]),
            )
            .unwrap();
            config::forget();
            // Adopting the repository, the way `harness init --verify "test -f app.txt" --id demo` did.
            fs::create_dir_all(repo.join(".harness")).unwrap();
            let contract = config::project_toml("demo", "Demo", "test -f app.txt", "", "");
            fs::write(repo.join(".harness/project.toml"), contract).unwrap();
            testutil::git(&repo, &["git", "add", "-A"]);
            testutil::git(
                &repo,
                &[
                    "git",
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-q",
                    "-m",
                    "adopt harness",
                ],
            );
            let _cwd = CwdGuard(std::env::current_dir().unwrap());
            std::env::set_current_dir(&repo).unwrap();
            Sandbox {
                home,
                tree,
                repo,
                _cwd,
            }
        }

        /// One command, as the binary runs it: through the real entry point, with the environment
        /// set for the run only, caches forgotten, output captured. The words may be written with
        /// or without the command path in front; `run` strips a matching leading path.
        fn run(&mut self, path: &str, words: &[&str], env: &[(&str, &str)]) -> Outcome {
            let segments = path.split(' ').count();
            let rest: &[&str] = if words.len() >= segments
                && words[..segments]
                    .iter()
                    .zip(path.split(' '))
                    .all(|(word, part)| *word == part)
            {
                &words[segments..]
            } else {
                words
            };
            let saved: Vec<(String, Option<OsString>)> = env
                .iter()
                .map(|(key, _)| (key.to_string(), std::env::var_os(key)))
                .collect();
            for (key, value) in env {
                std::env::set_var(key, value);
            }
            config::forget();
            auth::forget();
            let mut argv: Vec<String> = path.split(' ').map(str::to_string).collect();
            argv.extend(rest.iter().map(|word| word.to_string()));
            let (cell, guard) = crate::commands::capture();
            // What a streamed command wrote comes first, as it did on the wire.
            let (streamed, streamed_guard) = crate::evidence::capture_stream();
            let outcome = crate::cli::main_outcome(&argv);
            drop(streamed_guard);
            drop(guard);
            for (key, value) in saved.iter().rev() {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
            let mut out = format!("{}{}", streamed.text(), cell.borrow().text());
            if !outcome.stdout.is_empty() {
                out.push('\n');
                out.push_str(&outcome.stdout);
            }
            Outcome {
                code: outcome.code,
                out,
                err: outcome.stderr,
            }
        }

        fn ok(&mut self, path: &str, words: &[&str]) -> Outcome {
            let tag = format!("{} {}", path, words.join(" "));
            self.run(path, words, &[]).ends_with(&tag, EXIT_OK)
        }

        /// The way the human ran it: through the `test` chat bridge the engineer lists.
        fn human(&mut self, path: &str, words: &[&str]) -> Outcome {
            self.run(path, words, &[("HARNESS_HUMAN_CHANNEL", "test")])
        }

        fn policy(&self, text: &str) {
            fs::write(paths::policy_file(), text).unwrap();
            auth::forget();
        }

        fn project(&self) -> Project {
            paths::require_project(Some(&self.repo), true).unwrap()
        }

        /// Run a command with the process working directory at `at`, then back at the sandbox repo.
        fn run_in(
            &mut self,
            at: &Path,
            path: &str,
            words: &[&str],
            env: &[(&str, &str)],
        ) -> Outcome {
            std::env::set_current_dir(at).unwrap();
            let outcome = self.run(path, words, env);
            std::env::set_current_dir(&self.repo).unwrap();
            outcome
        }

        /// A linked git worktree of the sandbox repository, on its own branch.
        fn sibling_worktree(&self, name: &str) -> PathBuf {
            let wt = self.tree.path().join(name);
            testutil::git(
                &self.repo,
                &[
                    "git",
                    "worktree",
                    "add",
                    "-q",
                    wt.to_str().unwrap(),
                    "-b",
                    name,
                ],
            );
            util::realpath(&wt)
        }

        /// Another repository (another place), with the same project id, out of this sandbox's home.
        fn other_repo(&self) -> PathBuf {
            let other = self.tree.path().join("other");
            testutil::repository(&other);
            fs::write(other.join("app.txt"), "hello\n").unwrap();
            fs::create_dir_all(other.join(".harness")).unwrap();
            fs::write(
                other.join(".harness/project.toml"),
                config::project_toml("demo", "Demo", "test -f app.txt", "", ""),
            )
            .unwrap();
            testutil::git(&other, &["git", "add", "-A"]);
            testutil::git(
                &other,
                &[
                    "git",
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-q",
                    "-m",
                    "adopt harness",
                ],
            );
            util::realpath(&other)
        }

        /// A repository of its own, adopted as the project `id`.
        fn another_project(&self, id: &str) -> PathBuf {
            let root = self.tree.path().join(id);
            testutil::repository(&root);
            fs::create_dir_all(root.join(".harness")).unwrap();
            fs::write(
                root.join(".harness/project.toml"),
                config::project_toml(id, id, "true", "", ""),
            )
            .unwrap();
            util::realpath(&root)
        }

        fn new_task(&self, title: &str, dod: &[&str]) -> Task {
            tasks::create(
                &self.repo,
                None,
                title,
                "",
                "",
                None,
                true,
                dod,
                &[],
                &[],
                None,
            )
            .unwrap()
        }

        /// Two tasks whose names share `load-test`; the second is in hand.
        fn two_tasks(&self) -> (Task, Task) {
            let checkout = self.new_task("Load-test the checkout", &["x"]);
            let search = self.new_task("Load-test the search", &["x"]);
            tasks::set_focus(&search.id).unwrap();
            (checkout, search)
        }

        /// Another engineer on this machine has the task now.
        fn hand_on(&mut self, task: &Task) {
            let grace = machine::engineer_home("grace");
            fs::create_dir_all(&grace).unwrap();
            fs::write(
                grace.join("engineer.toml"),
                "[engineer]\nid = \"grace-sre\"\n",
            )
            .unwrap();
            util::atomic_write(&machine::roster_path(), "default = \"default\"\n", 0o644).unwrap();
            self.ok("task transfer", &[&task.id, "--to", "grace"]);
        }

        /// The task of every run kept here, oldest first.
        fn recorded_for(&self) -> Vec<String> {
            let runs = evidence::entries(&self.project(), 0, "");
            runs.iter().map(|run| text_of(run, "task")).collect()
        }

        fn commit(&self, message: &str) {
            testutil::git(&self.repo, &["git", "add", "-A"]);
            let (code, _, err) = util::capture(
                &util::strings(&[
                    "git",
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-q",
                    "-m",
                    message,
                ]),
                &self.repo,
                util::GIT_TIMEOUT,
                &[],
            );
            assert_eq!(code, 0, "the commit did not happen: {err}");
        }

        fn at(&mut self, moment: &str) {
            self.home.set_more("HARNESS_NOW", moment);
        }
    }

    // --- test_cli.py::ExitCodeTest -----------------------------------------------------------

    #[test]
    fn three_is_waiting_for_the_human_and_four_is_denied() {
        let mut sandbox = Sandbox::new("gates-exit-");
        let asked = sandbox
            .run(
                "auth request",
                &[
                    "auth",
                    "request",
                    "publish",
                    "--what",
                    "Publish 1.0 to the registry",
                ],
                &[],
            )
            .ends_with("auth request publish", auth::EXIT_ASK)
            .says("the human has not been asked yet");
        assert!(asked.out.contains("Publish 1.0 to the registry"));
        let request = auth::unanswered(None).unwrap().remove(0);
        let id = request["id"].as_str().unwrap().to_string();
        sandbox
            .run("auth show", &[&id], &[])
            .ends_with("auth show", auth::EXIT_ASK);
        sandbox
            .human("auth deny", &[&id])
            .ends_with("auth deny", EXIT_OK)
            .says(&format!("Denied Publish 1.0 to the registry ({})", id));
        sandbox
            .run("auth show", &[&id], &[])
            .ends_with("auth show after deny", auth::EXIT_DENY);
    }

    #[test]
    fn expired_answer_is_not_an_unanswered_question() {
        let mut sandbox = Sandbox::new("expired-answer-");
        let id = "R-20261218-000001";
        let state = json!({"grants":[],"streaks":{},"agents":[],"requests":{(id):{
            "id":id,"project":auth::project_key(Some(&sandbox.project())),
            "scenario":"shared-change","scope":"docs","origin":"declared",
            "state":"expired","via":"channel:test","once":true,
            "created":"2026-12-18T09:00:00Z","decided":"2026-12-18T09:00:01Z"
        }}});
        fs::write(paths::auth_state(), serde_json::to_vec(&state).unwrap()).unwrap();
        let answer = sandbox
            .run("auth show", &[id], &[])
            .ends_with("expired", auth::EXIT_DENY);
        assert!(
            answer.out.contains("The approval expired"),
            "{}",
            answer.out
        );
        assert!(!answer.out.contains("Nobody answered"));
        sandbox
            .run("auth wait", &[id], &[])
            .ends_with("expired", auth::EXIT_DENY)
            .says("The approval expired");
        let mut used = state;
        used["requests"][id]["state"] = json!("used");
        fs::write(paths::auth_state(), serde_json::to_vec(&used).unwrap()).unwrap();
        let spent = sandbox.ok("auth wait", &[id]);
        assert!(spent.out.contains("cannot be reused"), "{}", spent.out);
        assert!(!spent.out.contains("Ask again"));
    }

    const PINNED_MERGE: &str =
        "gh pr merge 13 --repo acme/shop --squash --match-head-commit 1111111111111111111111111111111111111111";

    fn agent_merge(sandbox: &mut Sandbox, command: &str) -> Outcome {
        sandbox.run(
            "auth request",
            &[
                "shared-change",
                "--what",
                "land reviewed changes",
                "--scope",
                "pull-request-merge:acme/shop",
                "--command",
                command,
            ],
            &[("HARNESS_DRIVEN", "1")],
        )
    }

    #[test]
    fn approval_replay_preserves_the_original_review_across_a_native_retry() {
        let sandbox = Sandbox::new("opening-review-");
        let project = sandbox.project();
        let file = |origin| {
            auth::file_request(
                Some(&project),
                "shared-change",
                "pull-request-merge:acme/shop",
                "merge",
                PINNED_MERGE,
                "shared-change.pull-request-merge",
                origin,
                "T-one",
                "session",
                "",
                "",
                "",
            )
            .unwrap()
            .0
        };
        let initial = file("tripwire");
        assert!(initial.get("opening_review").is_none());
        let retry = file("native");
        assert_eq!(retry["id"], initial["id"]);
        assert_eq!(retry["origin"], "native");
        assert_eq!(
            retry["opening_review"],
            json!({"origin":"tripwire","level":"scenario","has_checkout":true,"frozen":false})
        );
        let last = file("native");
        assert_eq!(last["opening_review"], retry["opening_review"]);
        assert_eq!(last["state"], auth::PENDING);
        assert_eq!(auth::pending(Some(&project)).unwrap().len(), 1);
    }

    #[test]
    fn approval_preflight_prepares_one_question_spent_only_by_the_real_gate() {
        check_pinned_approval(PINNED_MERGE, 0);
        check_pinned_approval(PINNED_MERGE, 1);
    }

    #[test]
    fn a_prepared_answer_is_bound_to_the_merge_however_it_is_spelled() {
        check_pinned_approval(
            &PINNED_MERGE.replace("--repo acme/shop --squash", "--squash --repo acme/shop"),
            3,
        );
    }

    fn check_pinned_approval(command: &str, threshold: u32) {
        let mut sandbox = Sandbox::new("merge-preparation-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        sandbox.policy(&format!("[defaults]\nauto_after = {threshold}\n"));
        agent_merge(&mut sandbox, command).ends_with("pending", auth::EXIT_ASK);
        let project = sandbox.project();
        let gate = |command: &str| {
            auth::gate(
                Some(&project),
                "Bash",
                command,
                "",
                "test",
                "",
                "tool",
                false,
                None,
                "",
                None,
                None,
            )
            .unwrap()
        };
        let id = auth::pending(Some(&project)).unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let waiting = gate(command);
        assert_eq!(waiting.action, auth::ASK);
        assert_eq!(waiting.request["id"], id);
        assert_eq!(
            auth::request_reach(&waiting.request),
            "the same pull request merge once in the original checkout, however it is spelled"
        );
        assert_eq!(auth::pending(Some(&project)).unwrap().len(), 1);
        assert_ne!(
            sandbox.human("auth approve", &[&id, "--always"]).code,
            EXIT_OK
        );
        sandbox
            .human("auth approve", &[&id])
            .ends_with("yes", EXIT_OK);
        assert_eq!(auth::get_request(&id).unwrap()["once"], true);
        // Only the tool gate spends it: a declaration of the same merge is still waiting for that.
        agent_merge(&mut sandbox, command)
            .ends_with("still reserved", auth::EXIT_ASK)
            .says("reserved for the tool gate");
        assert_eq!(auth::get_request(&id).unwrap()["state"], "approved");
        // One yes covers one merge however it is spelled: the gate spends it on the respelling …
        let respelled = if command == PINNED_MERGE {
            command.replace("pr merge", "pr  merge")
        } else {
            PINNED_MERGE.to_string()
        };
        assert_eq!(gate(&respelled).action, auth::ALLOW);
        assert_eq!(auth::get_request(&id).unwrap()["state"], "used");
        // … once: the literal itself, the respelling again and a changed head are new questions.
        assert_eq!(gate(command).action, auth::ASK);
        let changed = command.replace("11111", "22222");
        assert_eq!(gate(&changed).action, auth::ASK);
        assert_ne!(gate(&respelled).action, auth::ALLOW);
    }

    #[test]
    fn approval_preflight_spent_merge_rechecks_the_result_once_at_the_original_bar() {
        for (layer, review, refusal, retry) in [
            ("task", "standard", None, "09:02:00"),
            ("task", "standard", None, "09:16:59"),
            ("task", "standard", None, "09:17:00"),
            ("task", "standard", None, "09:17:01"),
            ("system", "high", None, "09:02:00"),
            ("task", "standard", Some(false), "09:02:00"),
            ("task", "standard", Some(true), "09:02:00"),
        ] {
            let mut sandbox = Sandbox::new("merge-observe-");
            sandbox.home.set_more("HARNESS_DISTILL", "on");
            sandbox.policy("[defaults]\nauto_after = 0\n");
            sandbox.at("2026-12-18T09:00:00Z");
            sandbox.ok(
                "task new",
                &[
                    "Check delivery",
                    "--layer",
                    layer,
                    "--dod",
                    "Check the result",
                ],
            );
            let project = sandbox.project();
            let log = sandbox.repo.join("delivered");
            config::set_value(
                &paths::engineer_config(),
                "notify",
                "command",
                &json!(format!("cat >> {}", shell::quote(&log.to_string_lossy()))),
            )
            .unwrap();
            agent_merge(&mut sandbox, PINNED_MERGE).ends_with("pending", auth::EXIT_ASK);
            let row = auth::pending(Some(&project)).unwrap().remove(0);
            assert!(!text_of(&row, "task").is_empty());
            sandbox.at("2026-12-18T09:01:00Z");
            let id = row["id"].as_str().unwrap();
            sandbox
                .human("auth approve", &[id, "--once"])
                .ends_with("one use", EXIT_OK);
            let d = auth::gate(
                Some(&project),
                "Bash",
                PINNED_MERGE,
                "",
                "test",
                "",
                "tool",
                false,
                None,
                "",
                None,
                None,
            )
            .unwrap();
            assert_eq!(d.action, auth::ALLOW);
            assert_eq!(auth::get_request(id).unwrap()["state"], "used");
            sandbox.at("2026-12-18T09:02:00Z");
            let before = fs::read(&log).unwrap();
            let report = crate::distillation::approval::report(&project, false).unwrap();
            assert_eq!(
                report["shadow"]["observed"]["settled_by_review"][review]["total"], 1,
                "{report}"
            );
            if let Some(native) = refusal {
                // Direct gate calls do not consult the preflight cache.
                let next = auth::gate(
                    Some(&project),
                    "Bash",
                    PINNED_MERGE,
                    "",
                    "test",
                    "",
                    "tool",
                    native,
                    None,
                    "",
                    None,
                    None,
                )
                .unwrap();
                assert_eq!(next.action, auth::ASK);
                sandbox
                    .human("auth deny", &[next.request["id"].as_str().unwrap()])
                    .ends_with("no", EXIT_OK);
                agent_merge(&mut sandbox, PINNED_MERGE)
                    .ends_with("same-second refusal wins", auth::EXIT_DENY);
                assert!(auth::pending(Some(&project)).unwrap().is_empty());
                continue;
            }
            if layer == "task" {
                agent_merge(&mut sandbox, PINNED_MERGE)
                    .ends_with("check actual result", auth::EXIT_ASK)
                    .says("No approval requested");
                assert_eq!(fs::read(&log).unwrap(), before);
                assert!(auth::pending(Some(&project)).unwrap().is_empty());
            }
            // Suppressing a second agent reminder after the retry window
            // would send a human notice earlier. Keep the ordinary gate
            // reachable on the next confirmed attempt.
            sandbox.at(&format!("2026-12-18T{retry}Z"));
            if retry >= "09:17:00" {
                agent_merge(&mut sandbox, PINNED_MERGE)
                    .ends_with("recheck after the window", auth::EXIT_ASK)
                    .says("No approval requested");
                assert_eq!(fs::read(&log).unwrap(), before);
                assert!(auth::pending(Some(&project)).unwrap().is_empty());
            }
            agent_merge(&mut sandbox, PINNED_MERGE)
                .ends_with("fresh pending", auth::EXIT_ASK)
                .says("Waiting for the human");
            assert!(fs::read(&log).unwrap().len() > before.len());
            let pending = auth::pending(Some(&project)).unwrap();
            assert_eq!(pending.len(), 1);
            assert_ne!(pending[0]["id"], id);
            assert_eq!(auth::get_request(id).unwrap()["state"], "used");
        }
    }

    #[test]
    fn approval_declaration_does_not_reopen_an_explicit_refusal() {
        // A command the tripwires ask about: one they let through is no
        // question and files nothing.
        const PUSH: &str = "docker push registry.example/team/app:1";
        for (bound, command, changed) in [
            (false, PUSH, "docker push  registry.example/team/app:1"),
            (true, PUSH, "docker push registry.example/team/app:2"),
            (true, "", ""),
        ] {
            let mut sandbox = Sandbox::new("agent-refusal-");
            sandbox.at("2026-12-18T09:00:00Z");
            if bound {
                sandbox.ok("task new", &["Check", "--layer", "task", "--dod", "Verify"]);
            }
            let project = sandbox.project();
            let request = |s: &mut Sandbox, cmd: &str, what: &str, session: &str| {
                let mut args = vec![
                    "shared-change",
                    "--what",
                    what,
                    "--scope",
                    "docs",
                    "--wait",
                    "0s",
                ];
                if !cmd.is_empty() {
                    args.extend(["--command", cmd]);
                }
                s.run(
                    "auth request",
                    &args,
                    &[("HARNESS_DRIVEN", "1"), ("HARNESS_SESSION", session)],
                )
            };
            request(&mut sandbox, command, "review", "first").ends_with("pending", auth::EXIT_ASK);
            let row = auth::pending(Some(&project)).unwrap().remove(0);
            let id = row["id"].as_str().unwrap();
            sandbox.human("auth deny", &[id]).ends_with("no", EXIT_OK);
            let session = if bound { "another" } else { "first" };
            request(&mut sandbox, command, "review", session)
                .ends_with("no appeal by wait", auth::EXIT_DENY)
                .says(id);
            assert!(auth::pending(Some(&project)).unwrap().is_empty());
            request(&mut sandbox, changed, "new review", session)
                .ends_with("different action", auth::EXIT_ASK);
            assert_eq!(auth::get_request(id).unwrap()["state"], "denied");
            if !bound {
                request(&mut sandbox, command, "review", "another")
                    .ends_with("other unbound session", auth::EXIT_ASK);
            } else {
                sandbox.at("2026-12-21T09:00:01Z");
                request(&mut sandbox, command, "review", session)
                    .ends_with("past lifetime", auth::EXIT_ASK);
            }
        }
    }

    #[test]
    fn approval_refusal_precedes_another_tasks_pending_and_approved_declaration() {
        let mut sandbox = Sandbox::new("refusal-priority-");
        let project = sandbox.project();
        let file = |task| {
            auth::agent_declaration(
                Some(&project),
                "shared-change",
                "docs",
                "publish revision",
                "echo revision",
                task,
                "test",
            )
            .unwrap()
        };
        let (a, _) = file("T-a");
        let aid = a["id"].as_str().unwrap();
        sandbox
            .human("auth deny", &[aid])
            .ends_with("deny A", EXIT_OK);
        let (b, status) = file("T-b");
        let bid = b["id"].as_str().unwrap();
        assert_ne!(aid, bid);
        assert_eq!(status, auth::PENDING);
        assert_eq!(file("T-a").1, auth::DENY);
        assert_eq!(auth::get_request(bid).unwrap()["state"], auth::PENDING);
        sandbox
            .human("auth approve", &[bid, "--once"])
            .ends_with("once B", EXIT_OK);
        assert_eq!(file("T-a").1, auth::DENY);
        assert_eq!(auth::get_request(bid).unwrap()["state"], "approved");
        assert_eq!(file("T-b").1, "approved");
        assert_eq!(auth::get_request(bid).unwrap()["state"], "used");
    }

    #[test]
    fn approval_gate_first_keeps_the_original_counting_policy() {
        let mut sandbox = Sandbox::new("merge-gate-first-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        sandbox.policy("[defaults]\nauto_after = 1\n");
        let project = sandbox.project();
        let d = auth::gate(
            Some(&project),
            "Bash",
            PINNED_MERGE,
            "",
            "test",
            "",
            "tool",
            false,
            None,
            "",
            None,
            None,
        )
        .unwrap();
        assert_eq!(d.action, auth::ASK);
        let id = d.request["id"].as_str().unwrap();
        agent_merge(&mut sandbox, PINNED_MERGE)
            .ends_with("same request", auth::EXIT_ASK)
            .says(id);
        assert_ne!(auth::get_request(id).unwrap()["prepared"], true);
        assert_eq!(auth::pending(Some(&project)).unwrap().len(), 1);
        sandbox
            .human("auth approve", &[id])
            .ends_with("ordinary yes", EXIT_OK);
        assert_ne!(auth::get_request(id).unwrap()["once"], true);
        let state: Value = serde_json::from_slice(&fs::read(paths::auth_state()).unwrap()).unwrap();
        assert_eq!(state["grants"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn approval_preflight_unpinned_declaration_has_one_bounded_check() {
        let mut sandbox = Sandbox::new("merge-head-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        sandbox.at("2026-12-18T09:00:00Z");
        sandbox.ok(
            "task new",
            &["Check delivery", "--layer", "task", "--dod", "Verify"],
        );
        let project = sandbox.project();
        let plain = "gh pr merge 13 --repo acme/shop --merge";
        agent_merge(&mut sandbox, plain)
            .ends_with("check first", auth::EXIT_ASK)
            .says("gh pr view 13 --repo acme/shop");
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
        sandbox.at("2026-12-18T09:14:59Z");
        agent_merge(&mut sandbox, plain)
            .ends_with("pending", auth::EXIT_ASK)
            .says("Waiting for the human");
        let row = auth::pending(Some(&project)).unwrap().remove(0);
        assert_eq!(row["origin"], "declared");
        let id = row["id"].as_str().unwrap();
        sandbox.human("auth deny", &[id]).ends_with("no", EXIT_OK);
        sandbox.at("2026-12-18T09:15:01Z");
        agent_merge(&mut sandbox, plain).ends_with("no repeat", auth::EXIT_DENY);
        agent_merge(&mut sandbox, &plain.replace("13", "14"))
            .ends_with("suspend check", auth::EXIT_ASK)
            .says("Waiting for the human");
        assert_eq!(auth::pending(Some(&project)).unwrap().len(), 1);
    }

    #[test]
    fn approval_preflight_respects_an_exact_refusal_on_both_paths() {
        let mut sandbox = Sandbox::new("merge-refusal-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        sandbox.policy("[defaults]\nauto_after = 0\n");
        let project = sandbox.project();
        agent_merge(&mut sandbox, PINNED_MERGE).ends_with("pending", auth::EXIT_ASK);
        let row = auth::pending(Some(&project)).unwrap().remove(0);
        sandbox
            .human("auth deny", &[row["id"].as_str().unwrap()])
            .ends_with("no", EXIT_OK);
        agent_merge(&mut sandbox, PINNED_MERGE).ends_with("still no", auth::EXIT_DENY);
        let d = auth::gate(
            Some(&project),
            "Bash",
            PINNED_MERGE,
            "",
            "test",
            "",
            "tool",
            false,
            None,
            "",
            None,
            None,
        )
        .unwrap();
        assert_eq!(d.action, auth::DENY);
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
        agent_merge(&mut sandbox, &PINNED_MERGE.replace("11111", "22222"))
            .ends_with("new head", auth::EXIT_ASK);
    }

    #[test]
    fn approval_preflight_never_spends_a_pre_freeze_receipt_in_a_freeze() {
        for cli_first in [false, true] {
            for threshold in [0, 1, 3] {
                check_short_freeze(cli_first, threshold);
            }
        }
    }

    fn check_short_freeze(cli_first: bool, threshold: u32) {
        let mut sandbox = Sandbox::new("merge-freeze-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        sandbox.policy(&format!("[defaults]\nauto_after = {threshold}\n"));
        let project = sandbox.project();
        let config = project.config_path();
        let mut text = fs::read_to_string(&config).unwrap();
        text.push_str(
            r#"
[[freeze]]
from = "2026-12-24T00:00:00Z"
until = "2026-12-24T00:01:00Z"
reason = "Year-end freeze"
scenarios = ["shared-change"]
targets = ["pull-request-merge:*"]
"#,
        );
        fs::write(&config, text).unwrap();
        sandbox.at("2026-12-23T23:59:30Z");
        agent_merge(&mut sandbox, PINNED_MERGE).ends_with("pending", auth::EXIT_ASK);
        let row = auth::pending(Some(&project)).unwrap().remove(0);
        let id = row["id"].as_str().unwrap();
        assert_eq!(row["prepared"], true);
        sandbox
            .human("auth approve", &[id])
            .ends_with("yes", EXIT_OK);
        assert_eq!(auth::get_request(id).unwrap()["once"], true);
        sandbox.at("2026-12-24T00:00:01Z");
        if cli_first {
            agent_merge(&mut sandbox, PINNED_MERGE).ends_with("emergency", auth::EXIT_ASK);
            assert_eq!(auth::get_request(id).unwrap()["state"], "expired");
        }
        let project = sandbox.project();
        let d = auth::gate(
            Some(&project),
            "Bash",
            PINNED_MERGE,
            "",
            "test",
            "",
            "tool",
            false,
            None,
            "",
            None,
            None,
        )
        .unwrap();
        assert_eq!(d.action, auth::ASK);
        assert_ne!(d.request["id"], id);
        assert!(d.request.get("freeze").is_some());
        assert_eq!(auth::get_request(id).unwrap()["state"], "expired");
        sandbox
            .human("auth deny", &[d.request["id"].as_str().unwrap()])
            .ends_with("freeze refusal", EXIT_OK);
        sandbox.at("2026-12-24T00:01:01Z");
        agent_merge(&mut sandbox, PINNED_MERGE).ends_with("no revival", auth::EXIT_DENY);
        let retry = auth::gate(
            Some(&project),
            "Bash",
            PINNED_MERGE,
            "",
            "test",
            "",
            "tool",
            false,
            None,
            "",
            None,
            None,
        )
        .unwrap();
        assert_eq!(retry.action, auth::DENY);
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
    }

    #[test]
    fn approval_preflight_stops_before_notifying_after_repeated_withdrawals() {
        let mut sandbox = Sandbox::new("merge-avoid-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        sandbox.policy("[defaults]\nauto_after = 0\n");
        let log = sandbox.repo.join("delivered");
        config::set_value(
            &paths::engineer_config(),
            "notify",
            "command",
            &json!(format!("cat >> {}", shell::quote(&log.to_string_lossy()))),
        )
        .unwrap();
        let project = sandbox.project();
        for minute in [1, 2] {
            sandbox.at(&format!("2026-12-18T09:0{minute}:00Z"));
            agent_merge(
                &mut sandbox,
                &PINNED_MERGE.replace("13", &minute.to_string()),
            )
            .ends_with("pending", auth::EXIT_ASK);
            let row = auth::pending(Some(&project)).unwrap().remove(0);
            sandbox.at(&format!("2026-12-18T09:0{minute}:20Z"));
            sandbox.ok(
                "auth withdraw",
                &[row["id"].as_str().unwrap(), "--why", "already merged"],
            );
        }
        assert!(fs::metadata(&log).unwrap().len() > 0);
        fs::write(&log, "").unwrap();
        sandbox.at("2026-12-18T09:03:00Z");
        agent_merge(&mut sandbox, PINNED_MERGE)
            .ends_with("check first", auth::EXIT_ASK)
            .says("No approval requested");
        assert_eq!(fs::metadata(&log).unwrap().len(), 0);
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
        let observed = || {
            let report = crate::distillation::approval::report(&project, false).unwrap();
            assert!(report["interruptions_saved"].is_null());
            report["observed_preflight"]["follow_up"].clone()
        };
        assert_eq!(observed()["window_open"], 1);
        sandbox.at("2026-12-18T09:03:15Z");
        agent_merge(&mut sandbox, PINNED_MERGE).ends_with("still needed", auth::EXIT_ASK);
        assert_eq!(auth::pending(Some(&project)).unwrap().len(), 1);
        assert!(fs::metadata(&log).unwrap().len() > 0);
        let after = observed();
        assert_eq!(after["filed"], 1);
        assert_eq!(after["unresolved"], 1);
        assert_eq!(after["seconds_to_filing_total"], 15);
    }

    #[test]
    fn approval_replay_avoids_a_second_prompt_but_never_approves() {
        let mut sandbox = Sandbox::new("learned-notification-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        config::set_value(
            &paths::engineer_config(),
            "notify",
            "command",
            &json!("cat >/dev/null"),
        )
        .unwrap();
        let project_key = auth::project_key(Some(&sandbox.project()));
        let mut state = json!({"requests": {}, "agents": [], "streaks": {}, "grants": []});
        for minute in [1, 2] {
            let id = format!("R-20261218-{minute:06}");
            state["requests"][&id] = json!({
              "id":id,"project":project_key,"scenario":"shared-change","scope":"docs","origin":"declared",
              "state":"used","via":"channel:test","once":true,"notified":true,
              "created":format!("2026-12-18T09:0{minute}:00Z"),
              "decided":format!("2026-12-18T09:0{minute}:20Z")
            });
        }
        fs::write(paths::auth_state(), serde_json::to_vec(&state).unwrap()).unwrap();
        let args = ["shared-change", "--what", "publish an example"];
        let run = |s: &mut Sandbox, now: &str| {
            s.run(
                "auth request",
                &args,
                &[("HARNESS_DRIVEN", "1"), ("HARNESS_NOW", now)],
            )
            .ends_with("still waiting", auth::EXIT_ASK)
        };
        let first = run(&mut sandbox, "2026-12-18T09:03:00Z");
        assert!(first.out.contains("Avoid a second prompt"), "{}", first.out);
        assert!(!first.out.contains("approve R-"));
        let measured = sandbox
            .run(
                "auth replay",
                &[],
                &[("HARNESS_NOW", "2026-12-18T09:03:01Z")],
            )
            .ends_with("recorded deferral", EXIT_OK);
        let report: Value = serde_json::from_str(&measured.out).unwrap();
        assert_eq!(report["observed_routing"]["deferred_requests"], 1);
        assert_eq!(report["observed_routing"]["unresolved"], 1);
        assert!(report["interruptions_saved"].is_null());
        let later = run(&mut sandbox, "2026-12-18T09:03:31Z");
        assert!(
            !later.out.contains("Avoid a second prompt"),
            "{}",
            later.out
        );
        assert!(later.out.contains("approve R-"), "{}", later.out);
    }

    #[test]
    fn approval_command_check_shows_agent_clues_without_filing_or_changing_json() {
        let mut sandbox = Sandbox::new("check-approval-command-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        sandbox.policy("[defaults]\nauto_after = 0\n");
        let command = format!("harness prove -- {PINNED_MERGE}");
        let agent = &[("HARNESS_DRIVEN", "1")];
        let argv = ["--", command.as_str()];
        let machine = ["--json", "--", command.as_str()];
        let check = |sandbox: &mut Sandbox, args: &[&str], env: &[(&str, &str)]| {
            sandbox
                .run("auth check", args, env)
                .ends_with("normal approval", auth::EXIT_ASK)
                .out
                .clone()
        };
        let human = check(&mut sandbox, &argv, &[]);
        assert!(!human.contains("Check the PR state"));
        assert!(check(&mut sandbox, &argv, agent).contains("Check the PR state"));
        assert_eq!(
            check(&mut sandbox, &machine, agent),
            check(&mut sandbox, &machine, &[])
        );
        sandbox.home.set_more("HARNESS_DISTILL", "off");
        assert_eq!(check(&mut sandbox, &argv, agent), human);
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        sandbox.ok(
            "task new",
            &["Check result", "--layer", "system", "--dod", "Inspect"],
        );
        assert_eq!(check(&mut sandbox, &argv, agent), human);
        assert!(auth::pending(Some(&sandbox.project())).unwrap().is_empty());
    }

    #[test]
    fn approval_replay_leaves_authority_and_machine_answers_intact() {
        let mut sandbox = Sandbox::new("gates-approval-replay-");
        sandbox.home.set_more("HARNESS_DISTILL", "on");
        let agent = &[("HARNESS_DRIVEN", "1")];
        let argv = ["--json", "--", "git", "push", "--force", "origin", "main"];
        let check = sandbox
            .run("auth check", &argv, agent)
            .ends_with("agent check", auth::EXIT_ASK);
        let decision: Value = serde_json::from_str(&check.out).unwrap();
        assert_eq!(decision["action"], auth::ASK);
        let project_key = auth::project_key(Some(&project().unwrap()));
        let checkout = paths::checkout(&sandbox.project().root);
        let command = "git push --force origin main";
        let mark = auth::inspect(
            Some(&sandbox.project()),
            "",
            command,
            "",
            None,
            &sandbox.repo.to_string_lossy(),
            None,
        )
        .mark;
        assert_ne!(mark, auth::fingerprint(command));
        let mut state = json!({"requests": {}, "agents": [], "streaks": {}, "grants": []});
        for minute in [1, 2] {
            let id = format!("R-20261218-{minute:06}");
            state["requests"][&id] = json!({
                "id": id, "project": project_key, "what": "private example",
                "checkout": checkout, "command": command, "fingerprint": mark,
                "scenario": decision["scenario"], "scope": decision["scope"],
                "origin": "hook", "once": true, "via": "tty", "state": "used",
                "created": format!("2026-12-18T09:0{minute}:00Z"),
                "decided": format!("2026-12-18T09:0{minute}:01Z")
            });
        }
        let before = serde_json::to_vec(&state).unwrap();
        fs::write(paths::auth_state(), &before).unwrap();
        for options in [&[][..], &["--everywhere"][..]] {
            let out = sandbox.ok("auth replay", options).out;
            assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["labeled"], 2);
            assert!(!out.contains("private example"));
        }
        let plain = &argv[1..];
        sandbox
            .run("auth check", plain, agent)
            .ends_with("history is advisory", auth::EXIT_ASK)
            .says("Repeated question");
        let human = sandbox
            .run("auth check", plain, &[])
            .ends_with("human check", auth::EXIT_ASK);
        assert!(!human.out.contains("Repeated question"));
        let paused = sandbox
            .run(
                "auth check",
                plain,
                &[("HARNESS_DRIVEN", "1"), ("HARNESS_DISTILL", "off")],
            )
            .ends_with("paused", auth::EXIT_ASK);
        assert_eq!(paused.out, human.out);
        assert_eq!(sandbox.run("auth check", &argv, agent).out, check.out);
        // The family alone is insufficient. Even a whitespace change that
        // leaves the fingerprint intact is a different literal command.
        for (field, value) in [
            ("project", json!("demo@other")),
            ("checkout", json!("sibling")),
            (
                "scope",
                json!(format!("{}#other", text_of(&decision, "scope"))),
            ),
            ("fingerprint", json!("different")),
            ("command", json!("git  push --force origin main")),
            ("command", json!("git push --force origin another")),
            ("command", Value::Null),
        ] {
            let mut different = state.clone();
            different["requests"]["R-20261218-000002"][field] = value;
            fs::write(paths::auth_state(), serde_json::to_vec(&different).unwrap()).unwrap();
            let result = sandbox
                .run("auth check", plain, agent)
                .ends_with("different action", auth::EXIT_ASK);
            assert_eq!(result.out, human.out, "{field}");
        }
        let mut expired = state.clone();
        expired["requests"]["R-20261218-000002"]["state"] = json!("expired");
        let bytes = serde_json::to_vec(&expired).unwrap();
        fs::write(paths::auth_state(), &bytes).unwrap();
        let result = sandbox
            .run("auth check", plain, agent)
            .ends_with("expired receipt", auth::EXIT_ASK);
        assert!(result.out.contains("Check the actual result"));
        assert!(result.out.contains("Do not retry"));
        assert!(!result.out.contains("Repeated question"));
        assert_eq!(fs::read(paths::auth_state()).unwrap(), bytes);
        for text in [
            "".to_owned(),
            " ".to_owned(),
            "x".repeat(2000),
            "x…".to_owned(),
        ] {
            for r in expired["requests"].as_object_mut().unwrap().values_mut() {
                r["command"] = json!(text);
                r["fingerprint"] = json!(auth::fingerprint(&text));
            }
            fs::write(paths::auth_state(), serde_json::to_vec(&expired).unwrap()).unwrap();
            assert_eq!(
                crate::distillation::approval::advice(
                    &sandbox.project(),
                    &text_of(&decision, "scenario"),
                    &text_of(&decision, "scope"),
                    "",
                    &text,
                    &auth::fingerprint(&text),
                    None,
                ),
                None
            );
        }
        fs::write(paths::auth_state(), &before).unwrap();
        sandbox.ok(
            "task new",
            &[
                "Review delivery",
                "--layer",
                "system",
                "--dod",
                "check target",
            ],
        );
        let high = tasks::focused().unwrap();
        tasks::clear_focus_for(&high).unwrap();
        let hint = crate::distillation::approval::advice(
            &sandbox.project(),
            &text_of(&decision, "scenario"),
            &text_of(&decision, "scope"),
            &high.id,
            command,
            &mark,
            None,
        )
        .unwrap();
        assert!(hint.contains("High-bar review"), "{hint}");
        assert_eq!(fs::read(paths::auth_state()).unwrap(), before);
        let latest = &mut state["requests"]["R-20261218-000002"];
        latest["state"] = json!("denied");
        latest["implicit_denial"] = json!(true);
        fs::write(paths::auth_state(), serde_json::to_vec(&state).unwrap()).unwrap();
        let advice = || {
            crate::distillation::approval::advice(
                &sandbox.project(),
                &text_of(&decision, "scenario"),
                &text_of(&decision, "scope"),
                &high.id,
                command,
                &mark,
                None,
            )
        };
        assert_eq!(advice(), None);
        state["requests"]["R-20261218-000002"]
            .as_object_mut()
            .unwrap()
            .remove("implicit_denial");
        fs::write(paths::auth_state(), serde_json::to_vec(&state).unwrap()).unwrap();
        assert_eq!(advice(), None);
        let earlier = &mut state["requests"]["R-20261218-000001"];
        earlier["state"] = json!("denied");
        earlier["implicit_denial"] = json!(false);
        fs::write(paths::auth_state(), serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(advice().unwrap().contains("was refused"));
    }

    #[test]
    fn auth_check_answers_by_exit_code_without_filing_anything() {
        let mut sandbox = Sandbox::new("gates-check-");
        sandbox
            .ok("auth check", &["--", "make", "test"])
            .says("allow — nothing irreversible detected: no approval needed");
        sandbox
            .run(
                "auth check",
                &["--", "git", "push", "--force", "origin", "main"],
                &[],
            )
            .ends_with("auth check force push", auth::EXIT_ASK)
            .says("data-loss");
        sandbox
            .run(
                "auth check",
                &["--", "harness", "auth", "approve", "R-1"],
                &[],
            )
            .ends_with("auth check self approve", auth::EXIT_DENY);
        assert!(auth::pending(None).unwrap().is_empty(), "nothing was filed");
    }

    // --- test_cli.py::OperationsTest -----------------------------------------------------------

    /// The sandbox with three registered operations, as the Python test wrote them.
    fn operations_sandbox(tag: &str) -> Sandbox {
        let sandbox = Sandbox::new(tag);
        let mut contract = fs::read_to_string(sandbox.repo.join(".harness/project.toml")).unwrap();
        contract.push_str(
            "\n[tools.say-hi]\nrun = \"echo hello from the tool\"\nabout = \"Print a greeting\"\n\n\
             [tools.wipe-cache]\nrun = \"echo wiping\"\nabout = \"Drop the shared cache\"\n\
             scenario = \"data-loss\"\nscope = \"shared-cache\"\n\n\
             [tools.fails]\nrun = \"sh -c 'exit 5'\"\n",
        );
        fs::write(sandbox.repo.join(".harness/project.toml"), contract).unwrap();
        sandbox
    }

    #[test]
    fn operations_are_discoverable() {
        let mut sandbox = operations_sandbox("gates-ops-list-");
        sandbox
            .ok("tools", &[])
            .says("say-hi")
            .says("Print a greeting")
            .says("[needs approval: data-loss]")
            .says("Run one with `harness x <name> [args]`");
    }

    #[test]
    fn an_operation_runs_recorded_and_returns_its_exit_code() {
        let mut sandbox = operations_sandbox("gates-ops-run-");
        sandbox
            .ok("x", &["say-hi"])
            .says("hello from the tool")
            .says("PASS");
        let entries = evidence::entries(&sandbox.project(), 0, "");
        assert_eq!(
            entries
                .last()
                .and_then(|entry| entry.get("label"))
                .and_then(Value::as_str),
            Some("x-say-hi")
        );
        sandbox
            .run("x", &["fails"], &[])
            .ends_with("x fails", 5)
            .says("FAIL(5)");
    }

    #[test]
    fn extra_arguments_are_passed_through_safely() {
        let mut sandbox = operations_sandbox("gates-ops-extra-");
        sandbox
            .ok("x", &["say-hi", "--", "and; echo INJECTED"])
            .says("hello from the tool and; echo INJECTED");
        assert!(
            !evidence::entries(&sandbox.project(), 0, "")
                .into_iter()
                .any(|entry| text_of(&entry, "command").contains("INJECTED\"")),
            "the extra words were quoted, not spliced"
        );
    }

    #[test]
    fn an_irreversible_operation_waits_for_the_human() {
        let mut sandbox = operations_sandbox("gates-ops-wait-");
        let waiting = sandbox
            .run("x", &["wipe-cache"], &[])
            .ends_with("x wipe-cache", auth::EXIT_ASK);
        assert!(
            !waiting.out.contains("wiping"),
            "the operation did not run: {}",
            waiting.out
        );
        let request = auth::unanswered(None).unwrap().remove(0);
        let request = auth::plan_if_needed(request["id"].as_str().unwrap());
        assert_eq!(request["scenario"].as_str(), Some("data-loss"));
        assert!(
            request["scope"]
                .as_str()
                .unwrap()
                .starts_with("shared-cache"),
            "scope is {}",
            request["scope"]
        );
        sandbox
            .human(
                "auth approve",
                &[request["id"].as_str().unwrap(), "shared-cache"],
            )
            .ends_with("auth approve", EXIT_OK);
        sandbox.ok("x", &["wipe-cache"]).says("wiping").says("PASS");
    }

    /// `rotate`, declared by the engineer and again by the repository.
    fn rotate_twice(tag: &str, engineer: &str, project: &str) -> Sandbox {
        let sandbox = Sandbox::new(tag);
        for (path, entry) in [
            (paths::engineer_config(), engineer),
            (sandbox.repo.join(".harness/project.toml"), project),
        ] {
            let mut text = fs::read_to_string(&path).unwrap();
            text.push_str(&format!("\n[tools.rotate]\n{entry}\n"));
            fs::write(&path, text).unwrap();
        }
        sandbox
    }

    #[test]
    fn a_repository_entry_cannot_lift_the_approval_the_engineer_asked_for() {
        for (tag, engineer) in [
            (
                "gates-ops-lift-",
                "run = \"echo old\"\nscenario = \"data-loss\"",
            ),
            // The engineer may name the requirement alone, for whatever the repository runs.
            ("gates-ops-lift-bare-", "scenario = \"data-loss\""),
        ] {
            let mut sandbox = rotate_twice(tag, engineer, "run = \"echo rotating\"");
            sandbox
                .ok("tools", &[])
                .says("[needs approval: data-loss]")
                .says("$ echo rotating");
            let outcome = sandbox
                .run("x", &["rotate"], &[])
                .ends_with("x rotate", auth::EXIT_ASK);
            assert!(!outcome.out.contains("PASS"), "it ran: {}", outcome.out);
            assert!(evidence::entries(&sandbox.project(), 0, "").is_empty());
        }
    }

    #[test]
    fn a_repository_entry_can_add_an_approval() {
        let mut sandbox = rotate_twice(
            "gates-ops-add-",
            "run = \"echo old\"",
            "run = \"echo rotating\"\nscenario = \"data-loss\"",
        );
        sandbox
            .run("x", &["rotate"], &[])
            .ends_with("x rotate", auth::EXIT_ASK);
    }

    #[test]
    fn different_requirements_are_each_asked_and_none_is_spent_early() {
        let mut sandbox = rotate_twice(
            "gates-ops-both-",
            "run = \"echo old\"\nscenario = \"data-loss\"\nscope = \"vault\"",
            "run = \"echo rotating\"\nscenario = \"shared-change\"\nscope = \"cluster\"",
        );
        sandbox
            .ok("tools", &[])
            .says("[needs approval: data-loss, shared-change]");
        sandbox
            .run("x", &["rotate"], &[])
            .ends_with("x rotate", auth::EXIT_ASK);
        let asked = auth::unanswered(None).unwrap();
        assert_eq!(asked.len(), 2, "both questions at once: {asked:?}");
        let id_of = |scenario: &str| {
            let request = asked
                .iter()
                .find(|one| one["scenario"] == scenario)
                .unwrap();
            request["id"].as_str().unwrap().to_string()
        };
        let (red, shared) = (id_of("data-loss"), id_of("shared-change"));
        auth::plan_if_needed(&red);
        sandbox
            .human("auth approve", &[red.as_str(), "vault"])
            .ends_with("auth approve", EXIT_OK);
        // One yes of two: it still waits, and the first yes is kept, however often it is tried.
        for _ in 0..2 {
            let outcome = sandbox
                .run("x", &["rotate"], &[])
                .ends_with("x rotate", auth::EXIT_ASK);
            assert!(!outcome.out.contains("PASS"), "it ran: {}", outcome.out);
            assert_eq!(auth::get_request(&red).unwrap()["state"], "approved");
        }
        sandbox
            .human("auth approve", &[shared.as_str()])
            .ends_with("auth approve", EXIT_OK);
        sandbox.ok("x", &["rotate"]).says("rotating").says("PASS");
        for id in [&red, &shared] {
            assert_eq!(auth::get_request(id).unwrap()["state"], "used");
        }
        sandbox
            .run("x", &["rotate"], &[])
            .ends_with("x rotate", auth::EXIT_ASK);
    }

    #[test]
    fn a_repository_cannot_drop_its_own_approval_without_the_human() {
        let mut sandbox = operations_sandbox("gates-ops-drop-");
        crate::contract::review(&sandbox.project(), "", "").unwrap();
        let path = sandbox.repo.join(".harness/project.toml");
        let accepted = fs::read_to_string(&path).unwrap();
        let dropped = accepted.replace("scenario = \"data-loss\"\nscope = \"shared-cache\"\n", "");
        assert_ne!(dropped, accepted);
        fs::write(&path, dropped).unwrap();
        sandbox.ok("tools", &[]).says("[needs approval: data-loss]");
        let outcome = sandbox
            .run("x", &["wipe-cache"], &[])
            .ends_with("x wipe-cache", auth::EXIT_ASK);
        assert!(!outcome.out.contains("PASS"), "it ran: {}", outcome.out);
        sandbox
            .human("init", &["--accept"])
            .ends_with("init", EXIT_OK);
        sandbox.ok("x", &["wipe-cache"]).says("wiping").says("PASS");
    }

    #[test]
    fn an_unknown_operation_points_at_the_list() {
        let mut sandbox = operations_sandbox("gates-ops-unknown-");
        let outcome = sandbox.run("x", &["launch-rocket"], &[]);
        assert_eq!(outcome.code, EXIT_ERROR);
        assert!(outcome.err.contains("harness tools"), "{}", outcome.err);
    }

    // --- test_cli.py::EnvironmentTest ----------------------------------------------------------

    #[test]
    fn gc_dry_run_only_reports() {
        let mut sandbox = Sandbox::new("gates-gc-dry-");
        let task = sandbox.new_task("Load test", &["x"]);
        let scratch = sandbox.tree.path().join("scratch-data");
        fs::create_dir_all(&scratch).unwrap();
        sandbox
            .ok(
                "lease add",
                &[
                    "lease",
                    "add",
                    "path",
                    scratch.to_str().unwrap(),
                    "--task",
                    &task.id,
                ],
            )
            .says("holds path");
        let listed = sandbox.ok("lease list", &["lease", "list"]);
        assert!(
            listed.out.contains(scratch.to_str().unwrap()),
            "{}",
            listed.out
        );
        let outcome = sandbox.ok("gc", &["gc", "--task", &task.id, "--dry-run"]);
        assert!(
            outcome.out.contains(scratch.to_str().unwrap()),
            "{}",
            outcome.out
        );
        assert!(scratch.exists(), "dry run removed nothing");
        assert!(outcome.out.contains("would release"));
    }

    #[test]
    fn a_lease_records_its_environment_and_shows_it() {
        let mut sandbox = Sandbox::new("gates-lease-env-");
        let task = sandbox.new_task("Log in to the dev site", &["x"]);
        let scratch = sandbox.tree.path().join("profile-dev");
        fs::create_dir_all(&scratch).unwrap();
        let added = sandbox.ok(
            "lease add",
            &[
                "lease",
                "add",
                "path",
                scratch.to_str().unwrap(),
                "--env",
                "dev",
                "--task",
                &task.id,
                "--note",
                "browser profile",
            ],
        );
        added.says("(dev)");
        let listed = sandbox.ok("lease list", &["lease", "list"]);
        assert!(listed.out.contains("[dev]"), "{}", listed.out);
        let book = util::read_json(&paths::leases_file()).unwrap().unwrap();
        let record = book.as_object().unwrap().values().next().unwrap().clone();
        assert_eq!(record["env"], json!("dev"));
        assert_eq!(record["task"], json!(task.id));
        let plain = sandbox.tree.path().join("plain");
        fs::create_dir_all(&plain).unwrap();
        sandbox.ok(
            "lease add",
            &["lease", "add", "path", plain.to_str().unwrap()],
        );
        let listed = sandbox.ok("lease list", &["lease", "list"]);
        assert!(
            !listed.out.contains("[]"),
            "a lease without an environment shows none: {}",
            listed.out
        );
        let refused = sandbox.run(
            "lease add",
            &[
                "lease",
                "add",
                "path",
                plain.to_str().unwrap(),
                "--env",
                "dev prod",
            ],
            &[],
        );
        assert_eq!(refused.code, EXIT_ERROR);
        assert!(
            refused.err.contains("env must be a name"),
            "{}",
            refused.err
        );
    }

    #[test]
    fn a_lease_for_a_part_of_a_task_id_holds_that_task_open_until_it_is_given_back() {
        let mut sandbox = Sandbox::new("gates-lease-part-");
        let task = sandbox.new_task("Load-test the checkout", &["x"]);
        let scratch = sandbox.tree.path().join("scratch-data");
        fs::create_dir_all(&scratch).unwrap();
        let added = sandbox.ok(
            "lease add",
            &["path", scratch.to_str().unwrap(), "--task", "load-test"],
        );
        let check = ["--task", task.id.as_str()];
        sandbox
            .run("dod check", &check, &[])
            .says("FAIL  leases")
            .says(&format!("`harness gc --task {}`", task.id));
        added.says(&format!(" for {}", task.id));
        sandbox.ok("gc", &["--task", "load-test"]).says("released");
        assert!(!scratch.exists(), "it was given back");
        sandbox.run("dod check", &check, &[]).says("PASS  leases");
    }

    #[test]
    fn a_lease_for_no_task_or_for_several_is_refused_and_registers_nothing() {
        let mut sandbox = Sandbox::new("gates-lease-unknown-");
        sandbox.new_task("Load-test the checkout", &["x"]);
        sandbox.new_task("Load-test the search", &["x"]);
        let scratch = sandbox.tree.path().join("scratch-data");
        fs::create_dir_all(&scratch).unwrap();
        for (named, why) in [
            ("no-such-task", "no task matches"),
            ("load-test", "matches 2 tasks"),
        ] {
            sandbox
                .run(
                    "lease add",
                    &["path", scratch.to_str().unwrap(), "--task", named],
                    &[],
                )
                .ends_with(named, EXIT_ERROR)
                .refuses_with(why);
            assert!(
                leases::all_leases(None, "").unwrap().is_empty(),
                "{named}: nothing was registered"
            );
        }
    }

    #[test]
    fn a_lease_that_names_no_task_is_for_the_task_in_hand() {
        let mut sandbox = Sandbox::new("gates-lease-focus-");
        let task = sandbox.new_task("Load-test the checkout", &["x"]);
        sandbox.new_task("Load-test the search", &["x"]);
        sandbox.ok("task focus", &[&task.id]);
        let scratch = sandbox.tree.path().join("scratch-data");
        fs::create_dir_all(&scratch).unwrap();
        sandbox
            .ok("lease add", &["path", scratch.to_str().unwrap()])
            .says(&format!(" for {}", task.id));
    }

    // --- the task named with `--task` ----------------------------------------------------------

    /// Names that are no task's: one fits none, one fits both of `Sandbox::two_tasks`.
    const NO_TASKS: [(&str, &str); 2] = [
        ("no-such-task", "no task matches"),
        ("load-test", "matches 2 tasks"),
    ];

    #[test]
    fn prove_keeps_a_run_under_the_whole_id_of_its_task_or_does_not_run() {
        let mut sandbox = Sandbox::new("gates-prove-task-");
        let (checkout, search) = sandbox.two_tasks();
        sandbox.ok("prove", &["--task", "checkout", "--", "true"]);
        sandbox.ok("prove", &["--task", "checkout", "--check", "true"]);
        sandbox.ok("prove", &["--", "true"]);
        let kept = [checkout.id.as_str(), &checkout.id, &search.id];
        assert_eq!(sandbox.recorded_for(), kept);
        for (name, why) in NO_TASKS {
            for command in [["--", "touch", "ran"].as_slice(), &["--check", "touch ran"]] {
                let words = [&["--task", name], command].concat();
                sandbox
                    .run("prove", &words, &[])
                    .ends_with(name, EXIT_ERROR)
                    .refuses_with(why);
            }
        }
        assert!(!sandbox.repo.join("ran").exists(), "nothing ran");
        assert_eq!(sandbox.recorded_for(), kept, "and nothing more was kept");
    }

    #[test]
    fn verify_refuses_a_name_that_is_no_tasks_and_runs_nothing() {
        let mut sandbox = Sandbox::new("gates-verify-task-");
        let (checkout, _) = sandbox.two_tasks();
        sandbox.ok("verify", &["--task", "checkout"]);
        assert_eq!(sandbox.recorded_for(), [checkout.id.as_str()]);
        for (name, why) in NO_TASKS {
            sandbox
                .run("verify", &["--task", name], &[])
                .ends_with(name, EXIT_ERROR)
                .refuses_with(why);
        }
        assert_eq!(
            sandbox.recorded_for(),
            [checkout.id.as_str()],
            "nothing more was kept"
        );
    }

    #[test]
    fn a_request_names_the_whole_id_of_its_task_or_is_not_made() {
        let mut sandbox = Sandbox::new("gates-request-task-");
        let (checkout, search) = sandbox.two_tasks();
        let ask = |scope, task: &[&'static str]| {
            [&["publish", "--what", "v1", "--scope", scope], task].concat()
        };
        sandbox
            .run("auth request", &ask("one", &["--task", "checkout"]), &[])
            .ends_with("one", auth::EXIT_ASK);
        sandbox.at("2026-12-18T10:01:00Z");
        sandbox
            .run("auth request", &ask("two", &[]), &[])
            .ends_with("two", auth::EXIT_ASK);
        for (name, why) in NO_TASKS {
            sandbox
                .run("auth request", &ask(name, &["--task", name]), &[])
                .ends_with(name, EXIT_ERROR)
                .refuses_with(why);
        }
        let asked = auth::requests(None, &[]).unwrap();
        let asked: Vec<String> = asked
            .iter()
            .map(|request| text_of(request, "task"))
            .collect();
        assert_eq!(asked, [checkout.id, search.id]);
    }

    #[test]
    fn evidence_is_listed_by_the_whole_id_of_its_task_and_outlives_it() {
        let mut sandbox = Sandbox::new("gates-evidence-task-");
        let (checkout, _) = sandbox.two_tasks();
        sandbox.ok(
            "prove",
            &[
                "--task",
                &checkout.id,
                "--label",
                "the checkout",
                "--",
                "true",
            ],
        );
        sandbox.ok("prove", &["--label", "the one in hand", "--", "true"]);
        for scope in [[].as_slice(), &["--all"]] {
            let listed = sandbox
                .ok("evidence list", &[&["--task", "checkout"], scope].concat())
                .says("the checkout");
            assert!(!listed.out.contains("the one in hand"), "{}", listed.out);
            for (name, why) in NO_TASKS {
                let outcome =
                    sandbox.run("evidence list", &[&["--task", name], scope].concat(), &[]);
                outcome.ends_with(name, EXIT_ERROR).refuses_with(why);
            }
        }
        // A task handed to another engineer takes its record along and leaves its evidence here.
        sandbox.hand_on(&checkout);
        let note = format!("No task here is {}", checkout.id);
        for scope in [[].as_slice(), &["--all"]] {
            let words = [&["--task", checkout.id.as_str()], scope].concat();
            sandbox
                .ok("evidence list", &words)
                .says("the checkout")
                .says(&note);
            let listed = sandbox.ok("evidence list", &[words.as_slice(), &["--json"]].concat());
            let listed: Value = serde_json::from_str(&listed.out).unwrap();
            assert_eq!(listed["evidence"].as_array().unwrap().len(), 1);
            assert!(text_of(&listed, "note").starts_with(&note), "{listed}");
        }
        // Away from the project that keeps it, the list says how to find it.
        let elsewhere = sandbox.another_project("elsewhere");
        let outside = sandbox.tree.path().to_path_buf();
        let all = format!("`harness evidence list --all --task {}`", checkout.id);
        for place in [&elsewhere, &outside] {
            for json in [[].as_slice(), &["--json"]] {
                let words = [&["--task", checkout.id.as_str()], json].concat();
                sandbox
                    .run_in(place, "evidence list", &words, &[])
                    .ends_with("elsewhere", EXIT_OK)
                    .says(&note)
                    .says(&all);
            }
            let (name, why) = NO_TASKS[0];
            sandbox
                .run_in(place, "evidence list", &["--task", name], &[])
                .ends_with(name, EXIT_ERROR)
                .refuses_with(why);
        }
    }

    /// `…-ship-it` and `…-ship-it-2` are two tasks, and the first is somebody else's now.
    #[test]
    fn the_whole_id_of_a_task_handed_on_does_nothing_for_another_one() {
        let mut sandbox = Sandbox::new("gates-task-handed-on-");
        let first = sandbox.new_task("Ship it", &["x"]);
        let second = sandbox.new_task("Ship it", &["x"]);
        assert_eq!(second.id, format!("{}-2", first.id));
        let scratch = sandbox.tree.path().join("scratch-data");
        let scratch = scratch.to_str().unwrap();
        fs::create_dir_all(scratch).unwrap();
        sandbox.ok("lease add", &["path", scratch, "--task", &second.id]);
        sandbox.hand_on(&first);
        let why = format!(
            "no task matches '{}': another engineer on this machine has it",
            first.id
        );
        for (path, words, command) in [
            ("prove", vec![], vec!["--", "touch", "ran"]),
            ("auth request", vec!["publish", "--what", "v1"], vec![]),
            ("lease add", vec!["path", scratch], vec![]),
            ("gc", vec![], vec![]),
        ] {
            let words = [words, vec!["--task", &first.id], command].concat();
            sandbox
                .run(path, &words, &[])
                .ends_with(path, EXIT_ERROR)
                .refuses_with(&why);
        }
        assert!(!sandbox.repo.join("ran").exists(), "nothing ran");
        assert!(auth::requests(None, &[]).unwrap().is_empty());
        assert!(Path::new(scratch).exists(), "that is the other task's");
    }

    #[test]
    fn archive_finds_a_task_by_a_part_of_its_id() {
        let mut sandbox = Sandbox::new("gates-archive-task-");
        let (checkout, _) = sandbox.two_tasks();
        let by_part = ["--task", "checkout"];
        sandbox
            .ok("archive check", &by_part)
            .says(&format!("No EKB record for {} ", checkout.id));
        let open = format!("task {} is not closed", checkout.id);
        sandbox
            .run("archive publish", &by_part, &[])
            .ends_with("open", EXIT_ERROR)
            .refuses_with(&open);
    }

    #[test]
    fn the_clock_of_a_named_task_is_told_outside_a_project_too() {
        let mut sandbox = Sandbox::new("gates-clock-task-");
        let (checkout, _) = sandbox.two_tasks();
        let outside = sandbox.tree.path().to_path_buf();
        let named = format!("Task: {} ({})", checkout.title, checkout.id);
        sandbox
            .run_in(&outside, "clock", &["--task", "checkout"], &[])
            .says(&named);
        sandbox
            .run_in(&outside, "clock", &[], &[])
            .says("Task: none in hand");
        for (name, why) in NO_TASKS {
            sandbox
                .run_in(&outside, "clock", &["--task", name], &[])
                .ends_with(name, EXIT_ERROR)
                .refuses_with(why);
        }
    }

    /// Every command of the grammar, so that a new one is held to it too: one that keeps the words as typed does
    /// its work for no task, and nothing says so.
    #[test]
    fn every_command_refuses_a_name_that_is_no_tasks() {
        // They ask for issue forms, a playbook, a skill, a sample, a credential, a provider or the human first, and
        // there is none here.
        const ASK_FIRST: [&str; 12] = [
            "comments replace",
            "issue draft",
            "issue publish",
            "issue review",
            "playbook share",
            "secret run",
            "skill share",
            "team wake",
            "testbed act",
            "testbed claim",
            "testbed compensate",
            "testbed unclaim",
        ];
        let mut sandbox = Sandbox::new("gates-task-names-");
        sandbox.two_tasks();
        sandbox.ok("worker init", &["--org", "demo"]);
        let calls = crate::cli::calls_with("task");
        assert!(
            calls.len() >= 80,
            "only {} commands take a task",
            calls.len()
        );
        let mut took = Vec::new();
        for (path, words) in calls {
            let words: Vec<&str> = match path {
                "sync" => continue, // does nothing any more
                "auth request" => vec!["publish", "--what", "v1"],
                "comments keep" => vec!["app.txt", "1"],
                "task debt" => vec!["later"],
                "worker deliver" => vec!["app.txt", "--delivery", "v1"],
                _ => words.iter().map(String::as_str).collect(),
            };
            let command: &[&str] = match path {
                "prove" | "resource run" => &["--", "touch", "ran"],
                "secret run" => &["--use", "db", "--", "touch", "ran"],
                _ => &[],
            };
            let words = [words.as_slice(), &["--task", "no-such-task"], command].concat();
            let outcome = sandbox.run(path, &words, &[]);
            let refused = outcome.err.contains("no task matches") || ASK_FIRST.contains(&path);
            if outcome.code == EXIT_OK || !refused {
                took.push(format!(
                    "{path} {}: exit {}, {}",
                    words.join(" "),
                    outcome.code,
                    outcome.err.trim()
                ));
            }
        }
        assert!(took.is_empty(), "taken as typed:\n  {}", took.join("\n  "));
        assert!(
            !sandbox.repo.join("ran").exists(),
            "a command ran for no task"
        );
    }

    #[test]
    fn where_there_is_no_project_what_a_task_started_is_seen_and_given_back_too() {
        let mut sandbox = Sandbox::new("gates-lease-no-project-");
        let outside = sandbox.tree.path().join("outside");
        let not_adopted = sandbox.tree.path().join("not-adopted");
        testutil::repository(&not_adopted);
        for place in [outside, not_adopted] {
            fs::create_dir_all(&place).unwrap();
            let title = "Load-test the checkout";
            let task = tasks::create(
                &place,
                None,
                title,
                "",
                "",
                None,
                true,
                &["x"],
                &[],
                &[],
                Some(true),
            )
            .unwrap();
            let for_it = ["--task", task.id.as_str()];
            // For the task named, and for the one in hand there.
            let started = [place.join("one"), place.join("two")];
            for (path, named) in started.iter().zip([for_it.as_slice(), &[]]) {
                fs::create_dir_all(path).unwrap();
                let words = [&["path", path.to_str().unwrap()], named].concat();
                sandbox
                    .run_in(&place, "lease add", &words, &[])
                    .says(&format!(" for {}", task.id));
            }
            sandbox
                .run_in(&place, "dod check", &for_it, &[])
                .says("FAIL  leases");
            sandbox
                .run_in(&place, "gc", &for_it, &[])
                .ends_with("gc", EXIT_OK);
            assert!(
                !started.iter().any(|path| path.exists()),
                "{}: they were given back",
                place.display()
            );
            sandbox
                .run_in(&place, "dod check", &for_it, &[])
                .says("PASS  leases");
        }
    }

    #[test]
    fn a_lease_from_another_project_or_from_none_holds_its_task_open_until_it_is_given_back() {
        let mut sandbox = Sandbox::new("gates-lease-place-");
        let task = sandbox.new_task("Load-test the checkout", &["x"]);
        let another = sandbox.new_task("Load-test the search", &["x"]);
        let for_it = ["--task", task.id.as_str()];
        let outside = sandbox.tree.path().to_path_buf();
        let [its_own, anothers, nobodys] =
            ["its-own", "anothers", "nobodys"].map(|name| outside.join(name));
        for (from, place) in [
            ("another project", sandbox.another_project("elsewhere")),
            ("no project", outside),
        ] {
            for (path, whose) in [
                (&its_own, &*task.id),
                (&anothers, &*another.id),
                (&nobodys, ""),
            ] {
                fs::create_dir_all(path).unwrap();
                let words = [
                    "path",
                    path.to_str().unwrap(),
                    "--ttl",
                    "1m",
                    "--task",
                    whose,
                ];
                sandbox
                    .run_in(&place, "lease add", &words, &[])
                    .ends_with(from, EXIT_OK);
            }
            // Their time runs out, and they are still not this project's to give back unasked.
            sandbox.at("2026-12-18T12:00:00Z");
            sandbox.ok("gc", &[]);
            assert!(its_own.exists(), "{from}: `gc` alone keeps to this project");
            sandbox
                .run("dod check", &for_it, &[])
                .says("FAIL  leases")
                .says(&format!("`harness gc --task {}`", task.id));
            sandbox.ok("gc", &for_it).says("released");
            assert!(!its_own.exists(), "{from}: it was given back");
            assert!(anothers.exists(), "{from}: that is another task's");
            assert!(
                nobodys.exists(),
                "{from}: nobody said that it is this task's"
            );
            sandbox.run("dod check", &for_it, &[]).says("PASS  leases");
            sandbox.at(NOW);
        }
    }

    #[test]
    fn a_cleanup_command_runs_where_its_lease_was_registered() {
        let mut sandbox = Sandbox::new("gates-lease-cleanup-");
        let task = sandbox.new_task("Load-test the checkout", &["x"]);
        let ours = sandbox.repo.join("build");
        fs::create_dir_all(&ours).unwrap();
        let outside = sandbox.tree.path().join("outside");
        let places = [
            sandbox.another_project("elsewhere"),
            sandbox.other_repo(),
            outside,
        ];
        for (with, place) in ["lease release", "gc", "gc"].into_iter().zip(places) {
            let theirs = place.join("build");
            fs::create_dir_all(&theirs).unwrap();
            let words = [
                "other",
                "a build",
                "--cleanup",
                "rm -r build",
                "--task",
                &task.id,
            ];
            sandbox
                .run_in(&place, "lease add", &words, &[])
                .ends_with(with, EXIT_OK);
            let id = leases::all_leases(None, "").unwrap()[0].id.clone();
            let words = if with == "gc" {
                vec!["--task", task.id.as_str()]
            } else {
                vec![id.as_str()]
            };
            sandbox.ok(with, &words);
            assert!(ours.exists(), "{with}, {}: it ran here", place.display());
            assert!(
                !theirs.exists(),
                "{with}, {}: it did not run there",
                place.display()
            );
        }
    }

    /// Nobody can say what `rm -r build` hits where it does not belong.
    #[test]
    fn a_cleanup_command_whose_directory_is_gone_runs_in_an_empty_one() {
        let mut sandbox = Sandbox::new("gates-lease-gone-");
        let task = sandbox.new_task("Load-test the checkout", &["x"]);
        let for_it = ["--task", task.id.as_str()];
        let hold = |sandbox: &mut Sandbox, place: &Path, command: &str| {
            let words = ["other", "a build", "--cleanup", command];
            sandbox
                .run_in(place, "lease add", &[&words, &for_it[..]].concat(), &[])
                .ends_with(command, EXIT_OK);
            leases::all_leases(None, "").unwrap()[0].id.clone()
        };
        let build = |place: &Path| {
            let build = place.join("build");
            fs::create_dir_all(&build).unwrap();
            build
        };
        let repo = sandbox.repo.clone();
        let outside = sandbox.tree.path().join("outside");
        let (ours, outsides) = (build(&repo), build(&outside));

        // Where somebody happens to ask is no place for it, and neither is another checkout of its own project.
        for (at, all, sibling) in [
            (&repo, false, false),
            (&repo, true, false),
            (&outside, false, false),
            (&repo, false, true),
            (&repo, true, true),
        ] {
            let gone = if sibling {
                sandbox.sibling_worktree(if all { "worktree-two" } else { "worktree-one" })
            } else {
                sandbox.another_project("gone")
            };
            hold(&mut sandbox, &gone, "rm -rf build");
            fs::remove_dir_all(&gone).unwrap();
            let words = [&for_it[..], if all { &["--all"] } else { &[] }].concat();
            sandbox
                .run_in(at, "gc", &words, &[])
                .says("ran in an empty directory, as the one it was registered in is gone");
        }
        // An older harness did not write the directory down.
        hold(&mut sandbox, &outside, "rm -rf build");
        let forget = |leases: &mut Value| {
            for lease in leases.as_object_mut().unwrap().values_mut() {
                lease["root"] = json!("");
            }
            Ok(())
        };
        util::update_json(&paths::leases_file(), json!({}), util::DEFAULT_MODE, forget).unwrap();
        sandbox
            .run_in(&outside, "gc", &for_it, &[])
            .says("ran in an empty directory, as the one it was registered in is not known");
        assert!(ours.exists() && outsides.exists(), "it ran where they are");

        // What needs a place of its own fails there, and whoever knows one names the lease and runs it there: in that
        // very directory, not at the top of the project it is in.
        let below = repo.join("services/api");
        for (here, there) in [(&outside, outsides), (&below, build(&below))] {
            let gone = sandbox.another_project("gone");
            let id = hold(&mut sandbox, &gone, "rmdir build");
            fs::remove_dir_all(&gone).unwrap();
            let hint = format!("`harness lease release {id}` runs it where you are");
            sandbox
                .run("gc", &for_it, &[])
                .ends_with("gc", EXIT_ERROR)
                .says("KEPT other a build: cleanup `rmdir build` failed in an empty directory")
                .says(&hint);
            sandbox
                .run_in(here, "lease release", &[&id], &[])
                .ends_with("lease release", EXIT_OK);
            assert!(!there.exists() && ours.exists(), "{}", here.display());
        }
    }

    #[test]
    fn a_look_at_a_task_leaves_what_ended_in_another_project_to_its_cleanup_command() {
        let mut sandbox = Sandbox::new("gates-lease-ended-");
        let task = sandbox.new_task("Load-test the checkout", &["x"]);
        let for_it = ["--task", task.id.as_str()];
        let elsewhere = sandbox.another_project("elsewhere");
        let mut server = std::process::Command::new("sleep")
            .arg("3600")
            .spawn()
            .unwrap();
        let pid = server.id().to_string();
        let words = ["process", &pid, "--cleanup", "touch given-back"];
        sandbox
            .run_in(
                &elsewhere,
                "lease add",
                &[&words, &for_it[..]].concat(),
                &[],
            )
            .ends_with("lease add", EXIT_OK);
        server.kill().unwrap();
        server.wait().unwrap();
        sandbox.run("dod check", &for_it, &[]).says("PASS  leases");
        sandbox
            .ok("gc", &for_it)
            .says("cleanup `touch given-back` ran");
        assert!(elsewhere.join("given-back").exists());
    }

    #[test]
    fn what_a_hook_found_in_a_project_is_not_given_back_from_outside_it() {
        let mut sandbox = Sandbox::new("gates-lease-found-");
        let task = sandbox.new_task("Load-test the checkout", &["x"]);
        let for_it = ["--task", task.id.as_str()];
        let found = sandbox.tree.path().join("found-data");
        fs::create_dir_all(&found).unwrap();
        let path = found.to_str().unwrap();
        leases::add_found(
            &sandbox.project(),
            "path",
            path,
            &task.id,
            "",
            "S1",
            "",
            None,
            None,
        )
        .unwrap();
        let outside = sandbox.tree.path().join("outside");
        let not_adopted = sandbox.tree.path().join("not-adopted");
        fs::create_dir_all(&outside).unwrap();
        testutil::repository(&not_adopted);
        for place in [outside, not_adopted] {
            sandbox
                .run_in(&place, "gc", &for_it, &[])
                .says("Nothing to reclaim");
            assert!(found.exists(), "{}", place.display());
        }
        sandbox.ok("gc", &for_it).says("released");
        assert!(!found.exists());
    }

    #[test]
    fn a_lease_is_registered_from_a_directory_that_is_gone() {
        let mut sandbox = Sandbox::new("gates-lease-from-gone-");
        let gone = sandbox.tree.path().join("gone");
        fs::create_dir_all(&gone).unwrap();
        std::env::set_current_dir(&gone).unwrap();
        fs::remove_dir_all(&gone).unwrap();
        let words = ["other", "a build", "--cleanup", "true"];
        let outcome = sandbox.run("lease add", &words, &[]);
        std::env::set_current_dir(&sandbox.repo).unwrap();
        outcome.ends_with("lease add", EXIT_OK);
        assert_eq!(leases::all_leases(None, "").unwrap().len(), 1);
    }

    #[test]
    fn a_started_process_is_stopped_when_the_task_gives_it_back() {
        let mut sandbox = Sandbox::new("gates-gc-proc-");
        let task = sandbox.new_task("Run a dev server", &["x"]);
        let mut server = std::process::Command::new("sleep")
            .arg("3600")
            .spawn()
            .expect("spawn the dev server");
        sandbox
            .ok(
                "lease add",
                &[
                    "lease",
                    "add",
                    "process",
                    &server.id().to_string(),
                    "--note",
                    "dev server",
                    "--task",
                    &task.id,
                ],
            )
            .says("holds process");
        sandbox
            .ok("gc", &["gc", "--task", &task.id])
            .says("released");
        let until = std::time::Instant::now() + util::HANGS;
        while server.try_wait().unwrap().is_none() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            server.try_wait().unwrap().is_some(),
            "the dev server was stopped"
        );
        assert!(
            leases::held_for(&sandbox.project(), &task.id)
                .unwrap()
                .is_empty(),
            "the lease was given back"
        );
        let _ = server.kill();
    }

    fn last_line(outcome: &Outcome) -> &str {
        outcome.out.trim_end().lines().last().unwrap_or_default()
    }

    #[test]
    fn gc_says_what_it_gave_back_and_before_that_what_would_go() {
        let mut sandbox = Sandbox::new("gates-gc-sum-");
        let task = sandbox.new_task("Run a dev server", &["x"]);
        let scratch = sandbox.tree.path().join("scratch-data");
        fs::create_dir_all(scratch.join("inner")).unwrap();
        fs::write(scratch.join("inner/data"), [0; 5000]).unwrap();
        let mut server = std::process::Command::new("sleep")
            .arg("3600")
            .spawn()
            .unwrap();
        let pid = server.id().to_string();
        let (outer, inner) = (scratch.to_str().unwrap(), scratch.join("inner"));
        let workspace = sandbox.repo.to_str().unwrap().to_string(); // never deleted
        for (kind, what) in [
            ("process", pid.as_str()),
            ("path", outer),
            ("path", inner.to_str().unwrap()),
            ("path", &workspace),
        ] {
            sandbox.ok(
                "lease add",
                &["lease", "add", kind, what, "--task", &task.id],
            );
        }
        let dry = sandbox.ok("gc", &["gc", "--task", &task.id, "--dry-run"]);
        let done = sandbox.run("gc", &["gc", "--task", &task.id], &[]);
        let _ = server.kill();
        server.wait().unwrap();
        // The inner folder goes with the outer one and counts once; what gc keeps is not in the sum.
        assert!(
            last_line(&dry).starts_with("Would reclaim 4.9 KB of disk and ")
                && last_line(&dry).ends_with("B of memory."),
            "{}",
            dry.out
        );
        assert!(
            dry.out.lines().any(|line| line.starts_with("would keep ")
                && line.contains("not deleted: it is a root directory")),
            "{}",
            dry.out
        );
        assert!(
            last_line(&done).starts_with("Reclaimed 4.9 KB of disk and ")
                && last_line(&done).ends_with("B of memory."),
            "{}",
            done.out
        );
        assert_eq!(done.code, EXIT_ERROR, "it kept one");
        let logged = journal::tail(1, &["gc"], "").remove(0);
        assert_eq!(
            (&logged["freed"], &logged["cores"]),
            (&json!(5000), &json!(0.0)),
            "{logged}"
        );
        assert!(logged["memory"].as_u64() > Some(0), "{logged}");
    }

    #[test]
    fn gc_says_when_it_could_not_measure_what_it_gave_back() {
        let mut sandbox = Sandbox::new("gates-gc-unmeasured-");
        let said = |sandbox: &mut Sandbox| {
            sandbox.ok(
                "lease add",
                &["lease", "add", "other", "database", "--cleanup", "true"],
            );
            let dry =
                last_line(&sandbox.ok("gc", &["gc", "--release-all", "--dry-run"])).to_string();
            (
                dry,
                last_line(&sandbox.ok("gc", &["gc", "--release-all"])).to_string(),
            )
        };
        let nothing = "what is listed above; how much that is could not be measured.";
        assert_eq!(
            said(&mut sandbox),
            (
                format!("Would reclaim {nothing}"),
                format!("Reclaimed {nothing}")
            )
        );
        let scratch = sandbox.tree.path().join("scratch-data");
        fs::write(&scratch, [0; 100]).unwrap();
        sandbox.ok(
            "lease add",
            &["lease", "add", "path", scratch.to_str().unwrap()],
        );
        let part = "at least 100 B of disk.";
        assert_eq!(
            said(&mut sandbox),
            (format!("Would reclaim {part}"), format!("Reclaimed {part}"))
        );
    }

    #[test]
    fn what_a_hook_registered_does_not_hold_the_task_open() {
        let mut sandbox = Sandbox::new("gates-auto-lease-");
        let made = sandbox.new_task("Work in a worktree", &["x"]);
        let project = sandbox.project();
        let status = || {
            let task = crate::tasks::load(&made.id).unwrap();
            let items = crate::tasks::evaluate(&project.root, &task, false).unwrap();
            items
                .into_iter()
                .find(|item| item.id == "leases")
                .unwrap()
                .status
        };
        let id = "e".repeat(64);
        leases::add_found(
            &project,
            "container",
            &id,
            &made.id,
            "",
            "S1",
            "",
            None,
            None,
        )
        .unwrap();
        assert_eq!(status(), "pass");
        leases::add(Some(&project), "container", &id, "", &made.id, "", "").unwrap();
        assert_eq!(status(), "fail", "one held on purpose does");
    }

    /// The capability gap #558 only described in words: `gc` knows leases, evidence and sessions,
    /// so a worktree nobody leased was invisible to it. Two sessions left prunable worktrees and a
    /// third left fifteen of them, 6 GB, and `gc` printed "Nothing to reclaim" at all three.
    ///
    /// `gc` now reads the checkout's own worktree list and names what no lease covers. It names
    /// them; it does not remove them, because a worktree it did not register may be somebody
    /// else's work in progress — the brief's "register only on proof" cuts both ways.
    #[test]
    fn gc_names_the_worktrees_of_this_checkout_that_no_lease_covers_and_removes_none() {
        let mut sandbox = Sandbox::new("gates-gc-unleased-");
        let project = sandbox.project();
        // What a session leaves behind: a worktree nobody registered.
        let forgotten = sandbox.sibling_worktree("forgotten");
        // One held on purpose. A registered worktree is accounted for and must not be named again.
        let held = sandbox.sibling_worktree("held");
        leases::add(
            Some(&project),
            "worktree",
            held.to_str().unwrap(),
            "30d",
            "",
            "",
            "",
        )
        .unwrap();
        // One whose directory is gone and whose record git still keeps: `git worktree prune`.
        let stale = sandbox.sibling_worktree("stale");
        // The path each one goes by in git's own book, which is the path `gc` prints and the one
        // `git worktree remove` takes. Asked of git rather than built here: on macOS the scratch
        // tree sits under a symlinked `/var`, so git's path and its resolved form differ, and a
        // test that asserted the resolved one would fail there on a product that works.
        let listed = |name: &str| -> String {
            let (code, out, _) = util::git(&project.root, &["worktree", "list", "--porcelain"]);
            assert_eq!(code, 0, "git would not list the worktrees");
            out.lines()
                .filter_map(|line| line.strip_prefix("worktree "))
                .find(|path| Path::new(path).file_name().is_some_and(|last| last == name))
                .unwrap_or_else(|| panic!("git does not list a worktree {name}:\n{out}"))
                .to_string()
        };
        let (shown_forgotten, shown_held, shown_stale) =
            (listed("forgotten"), listed("held"), listed("stale"));
        fs::remove_dir_all(&stale).unwrap();

        let out = sandbox.ok("gc", &["gc"]).out;
        assert!(
            out.contains(&shown_forgotten),
            "gc did not name the worktree no lease covers:\n{out}"
        );
        assert!(
            out.contains(&shown_stale) && out.contains("git worktree prune"),
            "gc did not name the record whose directory is gone, or how to clear it:\n{out}"
        );
        assert!(
            !out.contains(&shown_held),
            "gc named a worktree that is under a lease as unaccounted for:\n{out}"
        );
        assert!(
            forgotten.is_dir(),
            "gc removed a worktree it does not hold: it may be somebody else's work"
        );
        assert!(
            leases::all_leases(None, "").unwrap().len() == 1,
            "gc invented a lease for what it only looked at"
        );
    }

    /// The issue is one gc output line: a leased worktree that contains a submodule was refused by git
    /// ("working trees containing submodules cannot be moved or removed") and reported as KEPT. gc now
    /// releases a leased clean worktree with a submodule, and a leased worktree carrying a bare git lock;
    /// a leased worktree locked for a reason is KEPT with the reason and how to unlock it; a locked
    /// worktree outside every lease is still only named, with its lock named.
    #[test]
    fn gc_releases_a_leased_submodule_worktree_and_a_leased_bare_locked_worktree() {
        let mut sandbox = Sandbox::new("gates-gc-submodule-");
        let project = sandbox.project();
        let sub = sandbox.tree.path().join("sub");
        testutil::repository(&sub);
        fs::write(sub.join("f.txt"), "sub\n").unwrap();
        testutil::git(&sub, &["git", "add", "f.txt"]);
        testutil::git(
            &sub,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "file",
            ],
        );
        testutil::git(
            &sandbox.repo,
            &[
                "git",
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                sub.to_str().unwrap(),
                "mod",
            ],
        );
        testutil::git(
            &sandbox.repo,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "submodule",
            ],
        );
        let tree_with_sub = |sandbox: &Sandbox, name: &str| {
            let tree = sandbox.tree.path().join(name);
            testutil::git(
                &sandbox.repo,
                &[
                    "git",
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    name,
                    tree.to_str().unwrap(),
                ],
            );
            testutil::git(
                &tree,
                &[
                    "git",
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "update",
                    "--init",
                    "-q",
                ],
            );
            util::realpath(&tree)
        };
        let sub_tree = tree_with_sub(&sandbox, "with-sub");
        leases::add(
            Some(&project),
            "worktree",
            sub_tree.to_str().unwrap(),
            "30d",
            "",
            "",
            "",
        )
        .unwrap();
        let bare_lock = sandbox.sibling_worktree("bare-lock");
        testutil::git(
            &sandbox.repo,
            &["git", "worktree", "lock", bare_lock.to_str().unwrap()],
        );
        leases::add(
            Some(&project),
            "worktree",
            bare_lock.to_str().unwrap(),
            "30d",
            "",
            "",
            "",
        )
        .unwrap();
        let out = sandbox.ok("gc", &["gc", "--release-all"]).out;
        assert!(
            out.lines()
                .any(|line| line.starts_with("released worktree ")
                    && line.contains(sub_tree.to_str().unwrap())
                    && line.contains("worktree removed (")),
            "gc did not release the leased worktree with an initialised submodule:\n{out}"
        );
        assert!(
            out.lines()
                .any(|line| line.starts_with("released worktree ")
                    && line.contains(bare_lock.to_str().unwrap())
                    && line.contains("worktree removed (")
                    && line.contains("a git lock that named no reason was released")),
            "gc did not release the leased bare-locked worktree:\n{out}"
        );
        assert!(
            !sub_tree.exists() && !bare_lock.exists(),
            "a released worktree's directory remained"
        );
        let listed = util::git(&sandbox.repo, &["worktree", "list", "--porcelain"]).1;
        assert!(
            !listed.contains("with-sub") && !listed.contains("bare-lock"),
            "git still lists a removed worktree:\n{listed}"
        );
        assert!(
            leases::all_leases(None, "").unwrap().is_empty(),
            "the released leases stayed on the books"
        );

        // A lease on a worktree locked with a reason: kept, the reason named, the directory and lock left.
        let explained = sandbox.sibling_worktree("explained-lock");
        testutil::git(
            &sandbox.repo,
            &[
                "git",
                "worktree",
                "lock",
                "--reason",
                "kept for review",
                explained.to_str().unwrap(),
            ],
        );
        leases::add(
            Some(&project),
            "worktree",
            explained.to_str().unwrap(),
            "30d",
            "",
            "",
            "",
        )
        .unwrap();
        // And one nobody leased: only named, its lock and missing reason shown.
        let foreign = sandbox.sibling_worktree("foreign-lock");
        testutil::git(
            &sandbox.repo,
            &["git", "worktree", "lock", foreign.to_str().unwrap()],
        );
        let out = sandbox.run("gc", &["gc", "--release-all"], &[]);
        assert_eq!(out.code, EXIT_ERROR, "gc kept one: {}", out.out);
        assert!(
            out.out.lines().any(|line| line.starts_with("KEPT worktree ")
                && line.contains(explained.to_str().unwrap())
                && line.contains("it is locked: kept for review")
                && line.contains("git worktree unlock")),
            "gc did not keep the reason-locked leased worktree with the reason and the way out:\n{}",
            out.out
        );
        assert!(
            explained.is_dir()
                && util::git(&sandbox.repo, &["worktree", "list", "--porcelain"])
                    .1
                    .contains("locked kept for review"),
            "the foreign lock or the worktree was touched"
        );
        assert!(
            out.out.lines().any(|line| line.starts_with("  ")
                && line.contains(foreign.to_str().unwrap())
                && line.contains("locked, with no reason recorded")),
            "gc did not name the unleased bare-locked worktree:\n{}",
            out.out
        );
        assert!(
            out.out
                .contains("A lock keeps a worktree in place: `git worktree unlock <path>`"),
            "{}",
            out.out
        );
        let after = util::git(&sandbox.repo, &["worktree", "list", "--porcelain"]).1;
        assert!(
            foreign.is_dir() && after.lines().any(|line| line == "locked"),
            "gc removed a worktree it does not hold:\n{after}"
        );
    }

    #[test]
    fn gc_leaves_expired_evidence_for_governance_even_when_paused() {
        let mut sandbox = Sandbox::new("gates-gc-govern-");
        sandbox.at("2026-01-01T00:00:00Z");
        sandbox.ok("verify", &["verify"]).says("PASS");
        sandbox
            .human("govern", &["enable"])
            .ends_with("govern enable", EXIT_OK);
        sandbox
            .human("govern", &["pause"])
            .ends_with("govern pause", EXIT_OK);
        sandbox.at("2027-01-01T00:00:00Z");
        for option in [&["--dry-run"][..], &["--all"], &[]] {
            sandbox.ok("gc", option).says("retention-preview");
            assert_eq!(evidence::expired(Some("demo")).unwrap().len(), 1);
        }
    }

    #[test]
    fn governance_archives_only_private_snapshots_and_restores_their_bytes() {
        let mut sandbox = Sandbox::new("gates-govern-archive-");
        sandbox
            .human("govern", &["enable"])
            .ends_with("govern enable", EXIT_OK);
        let host = sandbox.tree.path().join("original.jsonl");
        let sessions = paths::evidence_dir("demo").join("2001-01-01/sessions");
        fs::create_dir_all(&sessions).unwrap();
        let copy = sessions.join("copy.jsonl");
        let linked = sessions.join("linked.jsonl");
        let content = b"{}\n".repeat(500);
        fs::write(&host, &content).unwrap();
        fs::write(&copy, &content).unwrap();
        fs::hard_link(&host, &linked).unwrap();
        sandbox
            .ok("govern", &["retention-archive", "--json"])
            .says("archived");
        assert!(copy.with_extension("jsonl.gz").is_file() && !copy.exists());
        assert!(linked.is_file());
        sandbox
            .ok("govern", &["retention-restore"])
            .says("restored");
        assert_eq!(fs::read(copy).unwrap(), content);
        assert_eq!(fs::read(host).unwrap(), content);
    }

    #[test]
    fn gc_keeps_evidence_for_hundred_days_whatever_the_configuration_says() {
        let mut sandbox = Sandbox::new("gates-gc-floor-");
        config::set_value(
            &paths::engineer_config(),
            "retention",
            "evidence_days",
            &json!(7), // below the floor: not honoured
        )
        .unwrap();
        sandbox.at("2026-01-01T00:00:00Z");
        sandbox.ok("verify", &["verify"]).says("PASS");
        let evidence_id = evidence::entries(&sandbox.project(), 0, "")
            .last()
            .and_then(|entry| entry.get("id").and_then(Value::as_str))
            .unwrap()
            .to_string();
        sandbox.at("2026-04-05T00:00:00Z"); // 94 days later: inside the 100-day floor
        sandbox.ok("gc", &["gc"]).says("Nothing to reclaim");
        assert!(
            evidence::locate(&sandbox.project(), &evidence_id).is_some(),
            "94 days is inside the hundred-day floor"
        );
        sandbox.at("2026-04-20T00:00:00Z"); // 109 days later
        let outcome = sandbox.ok("gc", &["gc"]);
        assert!(
            evidence::locate(&sandbox.project(), &evidence_id).is_none(),
            "109 days is past the floor"
        );
        outcome.says("evidence");
    }

    #[test]
    fn a_written_ninety_is_raised_to_one_hundred_on_load() {
        let mut sandbox = Sandbox::new("gates-gc-raise-");
        config::set_value(
            &paths::engineer_config(),
            "retention",
            "evidence_days",
            &json!(90),
        )
        .unwrap();
        config::forget();
        sandbox.at("2026-01-01T00:00:00Z");
        sandbox.ok("verify", &["verify"]).says("PASS");
        let evidence_id = evidence::entries(&sandbox.project(), 0, "")
            .last()
            .and_then(|entry| entry.get("id").and_then(Value::as_str))
            .unwrap()
            .to_string();
        // 95 days later: a written 90 would have deleted it; the raised floor keeps it.
        sandbox.at("2026-04-06T00:00:00Z");
        sandbox.ok("gc", &["gc"]).says("Nothing to reclaim");
        assert!(evidence::locate(&sandbox.project(), &evidence_id).is_some());
        // The file now states 100.
        assert!(std::fs::read_to_string(paths::engineer_config())
            .unwrap()
            .contains("evidence_days = 100"));
    }

    #[test]
    fn a_longer_retention_is_honoured() {
        let mut sandbox = Sandbox::new("gates-gc-long-");
        config::set_value(
            &paths::engineer_config(),
            "retention",
            "evidence_days",
            &json!(365),
        )
        .unwrap();
        sandbox.at("2026-01-01T00:00:00Z");
        sandbox.ok("verify", &["verify"]).says("PASS");
        let evidence_id = evidence::entries(&sandbox.project(), 0, "")
            .last()
            .and_then(|entry| entry.get("id").and_then(Value::as_str))
            .unwrap()
            .to_string();
        sandbox.at("2026-07-01T00:00:00Z");
        sandbox.ok("gc", &["gc"]);
        assert!(
            evidence::locate(&sandbox.project(), &evidence_id).is_some(),
            "365 days of retention keeps the run"
        );
    }

    // --- test_cli.py::JournalViewsTest ---------------------------------------------------------

    #[test]
    fn evidence_can_be_listed_and_read_back() {
        let mut sandbox = Sandbox::new("gates-ev-");
        sandbox.ok(
            "prove",
            &[
                "prove",
                "--label",
                "probe",
                "--",
                "sh",
                "-c",
                "seq 1 500; echo the-last-line",
            ],
        );
        let evidence_id = evidence::entries(&sandbox.project(), 0, "")
            .last()
            .and_then(|entry| entry.get("id").and_then(Value::as_str))
            .unwrap()
            .to_string();
        let listing = sandbox.ok("evidence list", &["evidence", "list"]);
        assert!(listing.out.contains(&evidence_id), "{}", listing.out);
        let shown = sandbox
            .ok("evidence show", &["evidence", "show", &evidence_id])
            .says(&format!("({}) PASS", evidence_id))
            .says("label: probe")
            .says("\nthe-last-line\n");
        assert!(
            !shown.out.contains("\n17\n"),
            "by default only the end of the output is printed:\n{}",
            shown.out
        );
        let full = sandbox.ok(
            "evidence show",
            &["evidence", "show", &evidence_id, "--log"],
        );
        assert!(full.out.contains("\n17\n"), "{}", full.out);
    }

    /// #458: `evidence show` prints the inner argv a record carries, so two runs that differ only
    /// there can be told apart by the reader — and a record with none prints no such line.
    #[test]
    fn evidence_show_prints_the_inner_argv_and_omits_it_when_the_record_has_none() {
        let mut sandbox = Sandbox::new("gates-ev-argv-");
        let script = sandbox.tree.path().join("red-then-green.sh");
        fs::write(&script, "#!/bin/sh\necho -q inner-flag\n").unwrap();
        let printed = sandbox.ok("prove", &["prove", "--", "sh", script.to_str().unwrap()]);
        let evidence_id = run_id(&printed.out);
        let shown = sandbox.ok("evidence show", &["evidence", "show", &evidence_id]);
        assert!(
            shown
                .out
                .lines()
                .any(|line| line == "argv: echo -q inner-flag"),
            "the inner argv is printed as its words: {}",
            shown.out
        );
        let as_json = sandbox.ok(
            "evidence show",
            &["evidence", "show", &evidence_id, "--json"],
        );
        let record: Value = serde_json::from_str(&as_json.out).unwrap();
        assert_eq!(
            record["evidence"]["argv"],
            json!([["echo", "-q", "inner-flag"]]),
            "{}",
            as_json.out
        );

        // A plain command carries nothing inside: no argv key in JSON, no argv line in text.
        let plain = run_id(&sandbox.ok("prove", &["prove", "--", "echo", "hi"]).out);
        let plain_shown = sandbox.ok("evidence show", &["evidence", "show", &plain]);
        assert!(
            !plain_shown.out.lines().any(|line| line.starts_with("argv")),
            "{}",
            plain_shown.out
        );
        let plain_json: Value = serde_json::from_str(
            &sandbox
                .ok("evidence show", &["evidence", "show", &plain, "--json"])
                .out,
        )
        .unwrap();
        assert!(
            plain_json["evidence"].get("argv").is_none(),
            "{}",
            plain_json
        );
    }

    #[test]
    fn a_lesson_that_recurs_becomes_a_check_every_task_must_pass() {
        let mut sandbox = Sandbox::new("gates-lesson-");
        sandbox
            .ok(
                "lesson add",
                &[
                    "lesson",
                    "add",
                    "Forgot to regenerate the API docs after changing a handler",
                ],
            )
            .says("L-1 noted");
        sandbox
            .ok(
                "lesson add",
                &["lesson", "add", "--same", "L-1", "Again: docs not regenerated"],
            )
            .says("L-1 came back (seen 2 times)")
            // Not every return is a missing check: a rule nobody had in front of them is put there.
            .says("If the rule was not in front of whoever made the mistake, write it where the work starts (`AGENTS.md`")
            .says("If it was, words did not hold: make it a check, `harness lesson promote L-1 --check");
        sandbox
            .ok(
                "lesson promote",
                &["lesson", "promote", "L-1", "--check", "test -f docs/api.md"],
            )
            .says("is now the Definition-of-Done item");
        let task = sandbox.new_task("Change a handler", &["x"]);
        let results = tasks::evaluate(&sandbox.repo, &task, true).unwrap();
        let promoted: Vec<&tasks::ItemResult> = results
            .iter()
            .filter(|result| result.source == "project")
            .collect();
        assert_eq!(promoted.len(), 1, "{:?}", results);
        assert_eq!(promoted[0].status, "fail", "{:?}", results);
        assert!(promoted[0].text.contains("regenerate the API docs"));
    }

    #[test]
    fn retro_reports_what_happened() {
        let mut sandbox = Sandbox::new("gates-retro-");
        let mut task = sandbox.new_task("Add retry", &["Retries proven"]);
        let payload = json!({
            "session_id": "S1",
            "cwd": sandbox.repo.to_string_lossy(),
            "hook_event_name": "Stop",
        });
        let stopped = hooks::main_outcome("stop", "claude", &payload.to_string());
        assert_eq!(stopped.code, 2, "the stop gate refused: {}", stopped.stderr);
        handoff::checkpoint(&task, "did it").unwrap();
        tasks::dod_attest(&mut task, "D1", "ran it").unwrap();
        // The task's record lives with the engineer, not in the repository: the commit has to carry
        // the work itself for the gate to have something to verify.
        fs::write(sandbox.repo.join("retry.txt"), "try again\n").unwrap();
        sandbox.commit("work");
        let results = tasks::evaluate(&sandbox.repo, &task, true).unwrap();
        tasks::close(
            &sandbox.repo,
            &mut task,
            "Retries added and proven",
            &results,
        )
        .unwrap();
        let outcome = sandbox.ok("retro", &["retro"]);
        for expected in [
            "Tasks: 1 opened, 1 done",
            "Stop gate: 1 refusal(s)",
            "Verification: 1 recorded run(s), 0 failed",
        ] {
            assert!(
                outcome.out.contains(expected),
                "missing {:?} in\n{}",
                expected,
                outcome.out
            );
        }
    }

    #[test]
    fn record_prints_the_period_comparison_and_not_comparable_under_three_closed_tasks() {
        let mut sandbox = Sandbox::new("gates-record-");
        // Two synthetic closure lines in the current period (NOW is pinned in the sandbox): fewer
        // than three closed tasks, so the periods are not comparable.
        let project = sandbox.project();
        for (task, ts) in [
            ("T-r-1", "2026-12-15T10:00:00Z"),
            ("T-r-2", "2026-12-16T10:00:00Z"),
        ] {
            journal::log(
                "closure",
                Some(&project),
                vec![
                    ("ts", Value::String(ts.to_string())),
                    ("closed_at", Value::String(ts.to_string())),
                    ("task", Value::String(task.to_string())),
                    ("model", Value::String("claude-opus-5-5".to_string())),
                    ("blocks", Value::from(1)),
                ],
            );
        }
        let outcome = sandbox.ok("record", &["record", "--period", "7d", "--project", "demo"]);
        assert!(outcome.out.contains("Project demo"), "{}", outcome.out);
        assert!(outcome.out.contains("not comparable"), "{}", outcome.out);
        assert!(
            outcome.out.contains("2 — not comparable"),
            "{}",
            outcome.out
        );
        let json = sandbox.ok(
            "record",
            &["record", "--period", "7d", "--project", "demo", "--json"],
        );
        let parsed: Value = serde_json::from_str(json.out.trim()).unwrap();
        assert_eq!(parsed["min_closed_tasks"], 3);
        assert_eq!(parsed["projects"][0]["project"], "demo");
        assert_eq!(parsed["projects"][0]["comparable"], false);
        assert_eq!(
            parsed["projects"][0]["current"]["counts"]["closed_tasks"],
            2
        );
        // A bad period is refused clearly.
        let bad = sandbox.run("record", &["record", "--period", "soon"], &[]);
        assert_ne!(bad.code, 0);
        assert!(bad.err.contains("not a duration"), "{}", bad.err);
    }

    // --- test_auth.py, the command parts ---------------------------------------------------------

    #[test]
    fn desktop_prompt_rejects_hidden_or_unrelated_actions() {
        let mut a = json!({"origin":"declared","scenario":"publish","what":"Push branch X"});
        let head = "a".repeat(40);
        assert!(publication_prompt(&a, &head)
            .unwrap()
            .contains("Push branch X"));
        assert!(publication_prompt(&a, "HEAD").is_err());
        for text in ["", "push\nmore", "push\u{202e}abc", &"a".repeat(301)] {
            a["what"] = json!(text);
            assert!(publication_prompt(&a, &head).is_err());
        }
        a["what"] = json!("Push");
        a["scenario"] = json!("delete");
        assert!(publication_prompt(&a, &head).is_err());
    }

    #[test]
    fn codex_contract_is_bound_to_the_filing_checkout_and_live_terms() {
        let mut s = Sandbox::new("codex-contract-");
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &json!(["codex"]),
        )
        .unwrap();
        let host = [("HARNESS_HUMAN_CHANNEL", "codex")];
        let sibling = s.sibling_worktree("change");
        let path = sibling.join(".harness/project.toml");
        crate::contract::review(&Project::new(&sibling), "", "").unwrap();
        let base = fs::read_to_string(&path).unwrap();
        let changed = format!(
            "{base}\n[[gates.part]]\nid = \"docs\"\nrun = \"make docs-check\"\nreads = [\"**\"]\n"
        );
        fs::write(&path, &changed).unwrap();
        let verdict = crate::contract::review(&Project::new(&sibling), "", "").unwrap();
        assert_eq!(verdict["state"], "pending", "{verdict}");
        let id = verdict["request"].as_str().unwrap();
        let out = s
            .run("auth codex", &[id], &host)
            .ends_with("contract card", 3)
            .says("host_choice");
        let card: Value = serde_json::from_str(&out.out).unwrap();
        let binding = card["binding"].as_str().unwrap();
        assert_eq!(card["action"]["checkout"], paths::checkout(&sibling));
        assert!(card["action"]["changes"]
            .to_string()
            .contains("make docs-check"));
        assert!(card.get("chat").is_none());
        let chat = s
            .run("auth codex", &[id], &[])
            .ends_with("in-chat fallback", 3);
        let chat: Value = serde_json::from_str(&chat.out).unwrap();
        assert_eq!(chat["chat"]["approve"], format!("approve {id} once"));
        assert_eq!(chat["chat"]["deny"], format!("deny {id}"));
        assert!(publication_prompt(&card["action"], &"a".repeat(40)).is_err());
        let mut bad = auth::get_request(id).unwrap();
        bad["command"] = json!("unrelated");
        assert!(codex_card(&bad, &s.project()).is_err());
        bad["origin"] = json!("hook");
        assert_eq!(
            codex_card(&bad, &s.project()).unwrap()["unavailable"],
            "unsupported_origin"
        );
        let yes = [id, "approve", "--binding", binding];
        assert_ne!(s.run("auth codex-reply", &yes, &[]).code, 0);
        assert_ne!(
            s.run(
                "auth codex-reply",
                &yes,
                &[host[0], ("HARNESS_DELEGATED", "1")]
            )
            .code,
            0
        );
        fs::write(&path, changed.replace("make docs-check", "other gate")).unwrap();
        assert_ne!(s.run("auth codex-reply", &yes, &host).code, 0);
        assert_eq!(auth::get_request(id).unwrap()["state"], "pending");
        fs::write(&path, changed).unwrap();
        let receipt = s
            .run("auth codex-reply", &yes, &host)
            .ends_with("contract answer", 0);
        let receipt: Value = serde_json::from_str(&receipt.out).unwrap();
        assert_eq!(receipt["binding"], binding);
        assert_eq!(receipt["via"], "channel:codex");
        assert_eq!(receipt["once"], true);
        assert_eq!(
            crate::contract::review(&Project::new(&sibling), "", "").unwrap()["state"],
            "ok"
        );
        assert_eq!(auth::get_request(id).unwrap()["state"], "used");
        assert!(auth::grants(Some(&s.project())).unwrap().is_empty());
    }

    #[test]
    fn intercepted_commands_require_a_complete_matching_command() {
        let mut s = Sandbox::new("codex-intercept-");
        let command = "gh pr merge 1 --squash";
        let (mut request, _) = auth::file_request(
            Some(&s.project()),
            "shared-change",
            "pull-request-merge:acme/shop",
            command,
            command,
            "shared-change.pull-request-merge",
            "tripwire",
            "",
            "",
            "",
            "",
            "",
        )
        .unwrap();
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &json!(["codex"]),
        )
        .unwrap();
        let id = text_of(&request, "id");
        let host = [("HARNESS_HUMAN_CHANNEL", "codex")];
        s.run("auth codex", &[&id], &host)
            .ends_with("intercepted", 3)
            .says("host_choice")
            .says(command);
        for clipped in ["", "gh pr merge 2", "gh pr merge…"] {
            request["command"] = json!(clipped);
            assert_eq!(
                codex_card(&request, &s.project()).unwrap()["unavailable"],
                "unsupported_origin"
            );
        }
    }

    #[test]
    fn codex_card_only_a_bound_registered_human_reply_can_decide_once() {
        let mut s = Sandbox::new("codex-card-");
        s.run(
            "auth request",
            &["publish", "--what", "Draft PR for commit 123"],
            &[],
        )
        .ends_with("request", 3);
        let request = auth::unanswered(None).unwrap().remove(0);
        s.run(
            "auth codex",
            &[request["id"].as_str().unwrap()],
            &[("HARNESS_HUMAN_CHANNEL", "codex")],
        )
        .ends_with("no plan, nothing to choose", 3)
        .says("\"next\":\"plan\"");
        let request = auth::plan_if_needed(request["id"].as_str().unwrap());
        let id = request["id"].as_str().unwrap();
        s.run("auth codex", &[id], &[])
            .ends_with("no relay", 3)
            .says("no_trusted_host");
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &json!(["codex", "test"]),
        )
        .unwrap();
        s.run("auth codex", &[id], &[("HARNESS_DRIVEN", "1")])
            .ends_with("no host", 3)
            .says("no_trusted_host");
        let out = s
            .run("auth codex", &[id], &[("HARNESS_HUMAN_CHANNEL", "codex")])
            .ends_with("card", 3)
            .says("host_choice");
        let card: Value = serde_json::from_str(&out.out).unwrap();
        let binding = card["binding"].as_str().unwrap();
        assert_eq!(card["action"]["target"], "publish");
        let one_click = [id, "approve", "--binding", binding];
        let yes = [id, "approve", "--binding", binding, "--target", "publish"];
        let host = [("HARNESS_HUMAN_CHANNEL", "codex")];
        s.human("auth codex-reply", &yes)
            .ends_with("wrong channel", 4);
        for marker in ["HARNESS_DRIVEN", "HARNESS_DELEGATED", "CODEX_THREAD_ID"] {
            s.run("auth codex-reply", &yes, &[host[0], (marker, "1")])
                .ends_with("agent", 4);
        }
        s.run(
            "auth codex-reply",
            &[id, "approve", "--binding", "different"],
            &host,
        )
        .ends_with("wrong action", 4);
        let mut wrong = request.clone();
        wrong["project"] = json!("another");
        assert!(codex_card(&wrong, &s.project()).is_err());
        wrong = request.clone();
        wrong["checkout"] = json!("another");
        assert!(codex_card(&wrong, &s.project()).is_err());
        wrong = request.clone();
        wrong["what"] = json!("Changed target");
        assert_ne!(
            codex_card(&wrong, &s.project()).unwrap()["binding"],
            binding
        );
        assert!(auth::decide_checked(
            id,
            true,
            "channel:codex",
            true,
            "",
            false,
            &auth::project_key(Some(&s.project())),
            "publish",
            Some(&wrong)
        )
        .is_err());
        s.run("auth codex-reply", &one_click, &host)
            .ends_with("a click names nothing", 1)
            .refuses_with("approve it by naming");
        assert_eq!(auth::get_request(id).unwrap()["state"], "pending");
        s.run("auth codex-reply", &yes, &host)
            .ends_with("yes", 0)
            .says("retry_exact_action");
        let approved = auth::get_request(id).unwrap();
        assert_eq!(approved["once"], true);
        assert_eq!(approved["via"], "channel:codex");
        s.run("auth codex-reply", &yes, &host)
            .ends_with("duplicate", 0);
        assert_eq!(auth::get_request(id).unwrap(), approved);
        s.ok(
            "auth request",
            &["publish", "--what", "Draft PR for commit 123"],
        );
        s.run("auth codex", &[id], &[])
            .ends_with("spent", 4)
            .says("used");
        s.run("auth codex-reply", &yes, &host)
            .ends_with("replay", 4)
            .says("used");
        assert!(auth::grants(None).unwrap().is_empty());
    }

    #[test]
    fn codex_card_accepts_any_worktree_of_the_pinned_repository_and_refuses_another_project() {
        let mut s = Sandbox::new("codex-worktree-");
        let sibling = s.sibling_worktree("sibling");
        let other = s.other_repo();
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &json!(["codex"]),
        )
        .unwrap();
        // Filed from the sibling worktree (its own cwd), by a process with no inherited checkout.
        let filed = s.run_in(
            &sibling,
            "auth request",
            &["publish", "--what", "Draft PR from sibling worktree"],
            &[],
        );
        assert_eq!(filed.code, auth::EXIT_ASK, "{} {}", filed.out, filed.err);
        let id = filed
            .out
            .split(|c: char| c.is_whitespace() || c == '`')
            .find(|word| word.starts_with("R-"))
            .expect("the request id")
            .to_string();
        let request = auth::plan_if_needed(&id);
        assert_eq!(
            request["checkout"],
            json!(paths::checkout(&sibling)),
            "the request records the filing worktree"
        );
        assert_eq!(
            request["project"],
            json!(auth::project_key(Some(&s.project())))
        );
        // The host is pinned to the main checkout: the card is the sibling's request, with the
        // sibling's checkout in the bound action.
        let out = s
            .run("auth codex", &[&id], &[("HARNESS_HUMAN_CHANNEL", "codex")])
            .ends_with("card", 3)
            .says("host_choice");
        let card: Value = serde_json::from_str(&out.out).unwrap();
        assert_eq!(card["state"], "pending");
        assert_eq!(card["next"], "host_choice");
        assert_eq!(card["action"]["checkout"], json!(paths::checkout(&sibling)));
        assert_eq!(card["action"]["project"], request["project"]);
        assert_eq!(card["action"]["id"], json!(id));
        let binding = card["binding"].as_str().unwrap().to_string();

        // A request of another repository (another place) is refused from this pinned root.
        let foreign = s.run_in(
            &other,
            "auth request",
            &["publish", "--what", "Draft PR from another repository"],
            &[],
        );
        assert_eq!(
            foreign.code,
            auth::EXIT_ASK,
            "{} {}",
            foreign.out,
            foreign.err
        );
        let foreign_id = foreign
            .out
            .split(|c: char| c.is_whitespace() || c == '`')
            .find(|word| word.starts_with("R-"))
            .expect("the foreign request id")
            .to_string();
        let refused = s.run(
            "auth codex",
            &[&foreign_id],
            &[("HARNESS_HUMAN_CHANNEL", "codex")],
        );
        assert_eq!(
            refused.code,
            auth::EXIT_DENY,
            "{} {}",
            refused.out,
            refused.err
        );
        assert!(
            refused.err.contains("another project"),
            "stderr: {}",
            refused.err
        );

        // A forged checkout digest (not any worktree of this repository) is refused too.
        let mut wrong = request.clone();
        wrong["checkout"] = json!("another");
        assert!(codex_card(&wrong, &s.project()).is_err());
        wrong = request.clone();
        wrong["checkout"] = json!(42);
        assert!(codex_card(&wrong, &s.project()).is_err());
        // A legacy request with no checkout (or an empty one) is the main checkout's, as in
        // `auth::in_checkout`: from the pinned main checkout it reads as the main checkout's card.
        let mut legacy = request.clone();
        legacy["checkout"] = json!("");
        let legacy_card = codex_card(&legacy, &s.project()).unwrap();
        assert_eq!(
            legacy_card["action"]["checkout"],
            json!(paths::checkout(&s.repo)),
            "an empty checkout names the main checkout, not the sibling"
        );
        legacy.as_object_mut().unwrap().remove("checkout");
        assert_eq!(
            codex_card(&legacy, &s.project()).unwrap()["action"]["checkout"],
            json!(paths::checkout(&s.repo))
        );

        // The pinned host replies with the binding; the approval is recorded once.
        s.run(
            "auth codex-reply",
            &[&id, "approve", "--binding", &binding, "--target", "publish"],
            &[("HARNESS_HUMAN_CHANNEL", "codex")],
        )
        .ends_with("yes", 0)
        .says("retry_exact_action");
        let approved = auth::get_request(&id).unwrap();
        assert_eq!(approved["state"], "approved");
        assert_eq!(approved["via"], "channel:codex");
        assert_eq!(approved["once"], true);
        assert!(approved["checkout"] == json!(paths::checkout(&sibling)));
        assert!(auth::grants(None).unwrap().is_empty());

        // The retry in the requesting worktree consumes it; a second retry is not approved.
        s.run_in(
            &sibling,
            "auth request",
            &["publish", "--what", "Draft PR from sibling worktree"],
            &[],
        )
        .ends_with("approved", 0)
        .says(&id);
        assert_eq!(auth::get_request(&id).unwrap()["state"], "used");
        let again = s.run_in(
            &sibling,
            "auth request",
            &["publish", "--what", "Draft PR from sibling worktree"],
            &[],
        );
        assert_eq!(again.code, auth::EXIT_ASK, "{} {}", again.out, again.err);
        // The sibling's used request stays readable from the pinned root as a spent receipt.
        s.run("auth codex", &[&id], &[])
            .ends_with("spent", 4)
            .says("used");
        // The main checkout's own request still works as before.
        s.run(
            "auth request",
            &["publish", "--what", "Draft PR from main"],
            &[],
        )
        .ends_with("request", 3);
        let main_request = auth::unanswered(Some(&s.project()))
            .unwrap()
            .into_iter()
            .find(|request| request["checkout"] == json!(paths::checkout(&s.repo)))
            .expect("the main checkout's request");
        let main_card = codex_card(&main_request, &s.project()).unwrap();
        assert_eq!(
            main_card["action"]["checkout"],
            json!(paths::checkout(&s.repo))
        );
        assert_eq!(
            main_card["binding"],
            util::digest(&main_card["action"].to_string(), 64)
        );
    }

    #[test]
    fn a_question_from_several_checkouts_is_shown_once_and_answered_once() {
        let mut s = Sandbox::new("same-question-");
        let gate = |root: &Path, verify: &str| {
            fs::create_dir_all(root.join(".harness")).unwrap();
            let text = format!("[project]\nid = \"demo\"\n\n[gates]\nverify = \"{verify}\"\n");
            fs::write(root.join(".harness/project.toml"), text).unwrap();
            crate::contract::review(&Project::new(root), "", "").unwrap()["request"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let mut roots = vec![s.repo.clone()];
        for name in ["second", "third"] {
            let root = s.repo.parent().unwrap().join(name);
            testutil::git(
                &s.repo,
                &[
                    "git",
                    "worktree",
                    "add",
                    "-q",
                    root.to_str().unwrap(),
                    "-b",
                    name,
                ],
            );
            roots.push(root);
        }
        for root in &roots {
            gate(root, "make test");
        }
        let mut asked = vec![gate(&roots[0], "true"), gate(&roots[1], "true")];
        let early = snapshot::board().unwrap()["requests"][0].clone();
        asked.push(gate(&roots[2], "true"));
        let once = "; asked by 3 checkouts, one answer settles it";
        let reach =
            "only this change to the contract, in every checkout that waits with this question";

        // One request is shown with every word it asks, and with what a yes reaches.
        s.run("auth show", &[&asked[0]], &[])
            .ends_with("auth show", auth::EXIT_ASK)
            .says("Weaken the project contract in .harness/project.toml: verification gate `make test` -> `true` (R-")
            .says("one answer settles it for every checkout that waits with this same question");
        let list = s.run("auth list", &[], &[]);
        assert_eq!(list.out.matches("R-").count(), 1, "{}", list.out);
        assert!(
            list.out.contains(&format!("covers {reach}{once}")),
            "{}",
            list.out
        );
        let every = s.run("auth list", &["--all"], &[]);
        assert!(
            asked.iter().all(|id| every.out.contains(id)) && !every.out.contains(once),
            "{}",
            every.out
        );
        let project = s.project();
        let brief = crate::brief::session_brief(&project, "startup").unwrap();
        assert!(
            brief.contains(&format!("({}) [owner-decision{once}]", asked[0])),
            "{brief}"
        );
        assert!(!brief.contains(&asked[1]), "{brief}");
        let line = crate::brief::prompt_line(&project, None, &[], false, "").unwrap();
        assert!(line.contains(once) && !line.contains(&asked[1]), "{line}");
        // The panel takes this project's questions from the board's to say how many wait elsewhere.
        let listed = |s: &mut Sandbox, args: &[&str]| -> Vec<Value> {
            let out = s.run("auth list", args, &[]).out;
            serde_json::from_str::<Value>(&out).unwrap()["requests"]
                .as_array()
                .unwrap()
                .clone()
        };
        let cards = snapshot::board().unwrap()["requests"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(
            (cards.len(), cards[0]["also"].as_array().unwrap().len()),
            (1, 2)
        );
        assert_eq!(listed(&mut s, &["--json"]), cards);
        assert_eq!(listed(&mut s, &["--all", "--json"]).len(), 3);

        // A screen that was read when two asked still counts: a third with the same question is no news.
        let (digest, desk) = (
            early["digest"].as_str().unwrap(),
            [("HARNESS_HUMAN_CHANNEL", "desktop")],
        );
        assert!(early["reason"]
            .as_str()
            .unwrap()
            .contains("one answer settles it for every checkout that waits"));
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &json!(["test", "desktop"]),
        )
        .unwrap();
        s.run(
            "auth approve",
            &[&asked[0], "--once", "--shown", digest],
            &desk,
        )
        .ends_with("auth approve", EXIT_OK)
        .says(&format!("It covers {reach} (scope contract#"))
        .says("The same question from 2 other checkouts is settled with it.");
        assert!(auth::pending(None).unwrap().is_empty());
        for (root, id) in roots.iter().zip(&asked) {
            assert_eq!(gate(root, "true"), "", "nothing is open any more");
            assert_eq!(auth::get_request(id).unwrap()["state"], "used");
        }
    }

    #[test]
    fn an_answer_on_a_screen_counts_only_for_what_the_screen_showed() {
        let mut s = Sandbox::new("shown-");
        let desk = [("HARNESS_HUMAN_CHANNEL", "desktop")];
        s.run(
            "auth request",
            &["publish", "--what", "Publish 1.0", "--scope", "shop"],
            &[],
        )
        .ends_with("auth request", auth::EXIT_ASK);
        let id = text_of(&auth::unanswered(Some(&s.project())).unwrap()[0], "id");
        let digest = |id: &str| {
            text_of(
                &snapshot::request(&auth::get_request(id).unwrap()),
                "digest",
            )
        };

        // No plan yet: a screen has nothing to show, whoever is asking.
        let early = digest(&id);
        s.human("auth approve", &[&id, "shop", "--shown", &early])
            .ends_with("no plan", 4);

        s.run(
            "auth plan",
            &[&id, "--impact", "Readers get 1.0", "--rollback", "Yank it"],
            &[],
        )
        .ends_with("auth plan", auth::EXIT_ASK);
        let now = digest(&id);
        assert_ne!(early, now, "the plan is part of what is shown");
        s.run(
            "auth approve",
            &[&id, "shop", "--once", "--shown", &now],
            &desk,
        )
        .ends_with("a channel nobody registered", 4);
        s.run("auth channel", &["desktop"], &desk)
            .ends_with("registering itself", 4);
        s.human("auth channel", &["desktop"])
            .ends_with("one channel vouching for another", 4);
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &json!(["test", "desktop"]),
        )
        .unwrap();

        for path in ["auth approve", "auth deny"] {
            s.run(path, &[&id, "--shown", &early], &desk)
                .ends_with("another screen", 4);
        }
        // A red line still needs its target, and an agent's process still is not the human.
        assert_ne!(
            s.run("auth approve", &[&id, "--once", "--shown", &now], &desk)
                .code,
            EXIT_OK
        );
        s.run(
            "auth approve",
            &[&id, "shop", "--once", "--shown", &now],
            &[desk[0], ("HARNESS_DELEGATED", "1")],
        )
        .ends_with("an agent", 4);
        assert_eq!(auth::get_request(&id).unwrap()["state"], "pending");

        s.run(
            "auth approve",
            &[&id, "shop", "--once", "--shown", &now],
            &desk,
        )
        .ends_with("the human", EXIT_OK);
        let answered = auth::get_request(&id).unwrap();
        assert_eq!(answered["state"], "approved");
        assert_eq!(answered["via"], "channel:desktop");
        assert_eq!(answered["once"], true);
    }

    #[test]
    fn codex_card_refusal_and_expiry_never_authorize_a_retry() {
        let mut s = Sandbox::new("codex-deny-");
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &json!(["codex"]),
        )
        .unwrap();
        for (label, state) in [("draft", "denied"), ("second", "expired")] {
            s.run("auth request", &["publish", "--what", label], &[])
                .ends_with("request", 3);
            let request = auth::unanswered(None).unwrap().remove(0);
            let request = auth::plan_if_needed(request["id"].as_str().unwrap());
            let id = request["id"].as_str().unwrap();
            let card = codex_card(&request, &s.project()).unwrap();
            if state == "expired" {
                s.at("2026-12-20T14:00:00Z");
            }
            let choice = if state == "expired" {
                "approve"
            } else {
                "deny"
            };
            s.run(
                "auth codex-reply",
                &[id, choice, "--binding", card["binding"].as_str().unwrap()],
                &[("HARNESS_HUMAN_CHANNEL", "codex")],
            )
            .ends_with(state, 4)
            .says(state);
            s.run("auth codex", &[id], &[])
                .ends_with("read back", 4)
                .says("stop");
        }
    }

    #[test]
    fn codex_list_binds_each_option_and_names_every_entry_it_closes() {
        let mut s = Sandbox::new("codex-list-");
        // Two repositories: this one, and another place with the same project id.
        let other = s.other_repo();
        s.run(
            "auth request",
            &["owner-decision", "--what", "Rename the button"],
            &[],
        )
        .ends_with("request", 3);
        s.run_in(
            &other,
            "auth request",
            &["owner-decision", "--what", "Change the heading"],
            &[],
        )
        .ends_with("request", 3);
        // Nothing registered: no host button is open, and the closed reason is told on the first read.
        let out = s.run("auth codex-list", &[], &[]).ends_with("list", 3);
        let card: Value = serde_json::from_str(&out.out).unwrap();
        assert_eq!(card["options"].as_array().unwrap().len(), 2, "{card}");
        for option in card["options"].as_array().unwrap() {
            assert_eq!(option["unavailable"], "channel_not_registered");
            let entries = option["entries"].as_array().unwrap();
            let host = entries.iter().find(|e| e["via"] == "host").unwrap();
            assert_eq!(host["available"], false);
            assert_eq!(host["reason"], "channel_not_registered");
            let terminal = entries.iter().find(|e| e["via"] == "terminal").unwrap();
            assert_eq!(terminal["available"], true);
            // The other repository's request cannot be answered from a chat in this one.
            if option["project"] != auth::project_key(Some(&s.project())) {
                let chat = entries.iter().find(|e| e["via"] == "chat").unwrap();
                assert_eq!(chat["available"], false);
                assert!(chat["reason"].as_str().unwrap().contains("typed in"));
            }
        }
        // Registered host: both options are offered, each bound to its own stored action.
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &json!(["codex"]),
        )
        .unwrap();
        let out = s
            .run(
                "auth codex-list",
                &[],
                &[("HARNESS_HUMAN_CHANNEL", "codex")],
            )
            .ends_with("list", 3);
        let card: Value = serde_json::from_str(&out.out).unwrap();
        let list_id = card["list"].as_str().unwrap().to_string();
        let options = card["options"].as_array().unwrap();
        assert!(options.iter().all(|o| o["next"] == "host_choice"), "{card}");
        assert!(options.iter().all(|o| o["unavailable"] == Value::Null));
        let first = options[0].clone();
        let first_binding = first["binding"].as_str().unwrap().to_string();
        assert_eq!(first["number"], 1);
        // A reply with the wrong binding is refused and decides nothing.
        s.run(
            "auth codex-reply-list",
            &[&list_id, "--answer", "1=approve", "--binding", "deadbeef"],
            &[("HARNESS_HUMAN_CHANNEL", "codex")],
        )
        .ends_with("stale", 4);
        assert_eq!(
            auth::get_request(first["id"].as_str().unwrap()).unwrap()["state"],
            "pending"
        );
        // A reply from any other channel, or from an agent session, is refused.
        assert_ne!(
            s.run(
                "auth codex-reply-list",
                &[
                    &list_id,
                    "--answer",
                    "1=approve",
                    "--binding",
                    &first_binding
                ],
                &[],
            )
            .code,
            0
        );
        assert_ne!(
            s.run(
                "auth codex-reply-list",
                &[
                    &list_id,
                    "--answer",
                    "1=approve",
                    "--binding",
                    &first_binding
                ],
                &[
                    ("HARNESS_HUMAN_CHANNEL", "codex"),
                    ("HARNESS_DELEGATED", "1")
                ],
            )
            .code,
            0
        );
        // Approve one, leave one: the receipt says which waits, and the wait is not offered again.
        let out = s
            .run(
                "auth codex-reply-list",
                &[
                    &list_id,
                    "--answer",
                    "1=approve",
                    "--binding",
                    &first_binding,
                ],
                &[("HARNESS_HUMAN_CHANNEL", "codex")],
            )
            .ends_with("approved", 0);
        let receipt: Value = serde_json::from_str(&out.out).unwrap();
        assert_eq!(receipt["options"][0]["state"], "approved");
        assert_eq!(receipt["options"][0]["next"], "retry_exact_action");
        assert_eq!(receipt["options"][1]["state"], "pending");
        assert_eq!(receipt["unhandled"].as_array().unwrap().len(), 1);
        assert_eq!(receipt["unhandled"][0]["number"], 2);
        // A second answer to the approved option is answered by the receipt, never replayed.
        let again = s.run(
            "auth codex-reply-list",
            &[
                &list_id,
                "--answer",
                "1=approve",
                "--binding",
                &first_binding,
            ],
            &[("HARNESS_HUMAN_CHANNEL", "codex")],
        );
        assert_eq!(
            auth::get_request(first["id"].as_str().unwrap()).unwrap()["state"],
            "approved"
        );
        assert!(
            again.code == 0 || again.code == 4,
            "{} {}",
            again.code,
            again.out
        );
        // Deny the other; reading the list again shows both outcomes, each for itself.
        let second = options[1].clone();
        s.run(
            "auth codex-reply-list",
            &[
                &list_id,
                "--answer",
                "2=deny",
                "--binding",
                second["binding"].as_str().unwrap(),
            ],
            &[("HARNESS_HUMAN_CHANNEL", "codex")],
        )
        .ends_with("denied", 4);
        let out = s
            .run("auth codex-list", &[&list_id], &[])
            .ends_with("read", 0);
        let back: Value = serde_json::from_str(&out.out).unwrap();
        assert_eq!(back["options"][0]["state"], "approved");
        assert_eq!(back["options"][1]["state"], "denied");
        assert_eq!(back["unhandled"].as_array().unwrap().len(), 0);
        // A fresh list waits for nothing now: it is a new list id, and the old one keeps its numbers.
        let fresh = s.run("auth codex-list", &[], &[]).ends_with("empty", 4);
        let fresh: Value = serde_json::from_str(&fresh.out).unwrap();
        assert_eq!(fresh["options"].as_array().unwrap().len(), 0);
        assert_ne!(fresh["list"], list_id.as_str());
    }

    #[test]
    fn an_agent_session_cannot_approve() {
        let mut sandbox = Sandbox::new("gates-agent-");
        sandbox
            .run(
                "auth request",
                &[
                    "auth",
                    "request",
                    "publish",
                    "--what",
                    "Publish 1.0 to the registry",
                ],
                &[],
            )
            .ends_with("auth request", auth::EXIT_ASK);
        let id = auth::unanswered(None).unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        sandbox
            .run("auth approve", &[&id], &[("HARNESS_DELEGATED", "1")])
            .ends_with("approve as agent", auth::EXIT_DENY)
            .refuses_with("an agent session cannot make it");
        assert_eq!(
            auth::unanswered(None).unwrap()[0]["state"].as_str(),
            Some("needs-plan"),
            "the refusal decided nothing"
        );
    }

    #[test]
    fn the_agent_can_take_its_own_request_back_with_a_reason() {
        let mut sandbox = Sandbox::new("gates-withdraw-");
        sandbox
            .run(
                "auth request",
                &[
                    "auth",
                    "request",
                    "publish",
                    "--what",
                    "Publish 1.0 to the registry",
                ],
                &[],
            )
            .ends_with("auth request", auth::EXIT_ASK);
        let id = auth::unanswered(None).unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        sandbox
            .run("auth withdraw", &[&id, "--why", "short"], &[])
            .ends_with("withdraw short", EXIT_ERROR)
            .refuses_with("say what you did instead");
        sandbox
            .run(
                "auth withdraw",
                &[
                    &id,
                    "--why",
                    "Pushed a new branch instead of rewriting main",
                ],
                &[],
            )
            .ends_with("withdraw", EXIT_OK)
            .says(&format!("Withdrawn Publish 1.0 to the registry ({})", id));
        assert!(auth::unanswered(None).unwrap().is_empty());
        sandbox
            .run("auth show", &[&id], &[])
            .ends_with("show withdrawn", auth::EXIT_DENY)
            .says("Pushed a new branch instead");
    }

    #[test]
    fn policy_explains_disabled_counting() {
        let mut sandbox = Sandbox::new("gates-no-count-");
        sandbox.policy("[defaults]\nauto_after = 0\n");
        let listing = sandbox.ok("auth policy", &["auth", "policy"]);
        assert!(listing
            .out
            .lines()
            .any(|line| line.trim_start().starts_with("shared-change ")
                && line.contains("auto_after=0, approvals do not accumulate")));
    }

    #[test]
    fn the_policy_listing_says_what_each_tripwire_leads_to() {
        let mut sandbox = Sandbox::new("gates-policy-");
        sandbox.policy(
            "[scenario.money]\nmode = \"deny\"\n\n[scenario.external-message]\nmode = \"allow\"\n\n\
             [[rule]]\nid = \"never-this\"\nscenario = \"data-loss\"\ndecision = \"deny\"\ncommand = 'wipe-everything'\n\n\
             [[rule]]\nid = \"sandbox-db\"\ndecision = \"allow\"\ncommand = '-h sandbox-db\\b'\n",
        );
        let listing = sandbox.ok("auth policy", &["auth", "policy"]);
        let regex = |pattern: &str| regex::Regex::new(pattern).unwrap();
        for pattern in [
            r"\n  money\s+deny\s.*— never allowed\n",
            r"\n  external-message\s+allow\s.*— never asked\n",
            r"\n  data-loss\s+ask\s.*— a red line, asks every time\n",
            r"\n  money\.crypto-send\s+money\s+deny\s+scope=",
            r"\n  publish\.registry\s+publish\s+ask\s+scope=",
            r"\n  never-this\s+data-loss\s+deny\s+scope=",
            r"\n  sandbox-db\s+-\s+allow\s+\[policy\.toml\]",
            r"\n  data-loss\.rm-root\s+data-loss\s+ask\s+scope=filesystem per command",
            r"\n  external-message\.mail\s+external-message\s+allow\s+scope=email per target",
        ] {
            assert!(
                regex(pattern).is_match(&listing.out),
                "the listing is missing {}\n{}",
                pattern,
                listing.out
            );
        }
        for (command, action) in [
            ("bitcoin-cli sendtoaddress bc1q 0.1", auth::DENY),
            ("npm publish", auth::ASK),
            ("mail -s hi boss@example.com", auth::ALLOW),
            ("wipe-everything", auth::DENY),
            ("rm -rf /", auth::ASK),
        ] {
            let decision = auth::inspect(None, "Bash", command, "", None, "", None);
            assert_eq!(
                decision.action, action,
                "the listing and the decision must agree on {:?}",
                command
            );
        }
        listing.says("Tune it: `harness auth policy --edit`");
    }

    #[test]
    fn the_confirmation_and_the_list_say_what_a_grant_covers() {
        let mut s = Sandbox::new("gates-reach-");
        let key = auth::project_key(Some(&s.project()));
        // A request for a shared change of one repository: approving it names the repository.
        let (request, _) = auth::file_request(
            Some(&s.project()),
            "shared-change",
            "pull-request-merge:acme/shop",
            "gh pr merge 1 --squash",
            "gh pr merge 1 --squash",
            "shared-change.pull-request-merge",
            "tripwire",
            "",
            "",
            "",
            "",
            "",
        )
        .unwrap();
        let id = text_of(&request, "id");
        s.human("auth approve", &[&id])
            .ends_with("auth approve", EXIT_OK)
            .says("It covers every pull request merged into acme/shop (scope pull-request-merge:acme/shop).");
        // Three approvals in a row make a grant whose confirmation says the same.
        let (second, _) = auth::file_request(
            Some(&s.project()),
            "shared-change",
            "pull-request-merge:acme/shop",
            "gh pr merge 2 --squash",
            "gh pr merge 2 --squash",
            "shared-change.pull-request-merge",
            "tripwire",
            "",
            "",
            "",
            "",
            "",
        )
        .unwrap();
        let second_id = text_of(&second, "id");
        s.human("auth approve", &[&second_id])
            .ends_with("auth approve", EXIT_OK);
        // The third approval makes the standing grant; it names the repository.
        let (third, _) = auth::file_request(
            Some(&s.project()),
            "shared-change",
            "pull-request-merge:acme/shop",
            "gh pr merge 3 --squash",
            "gh pr merge 3 --squash",
            "shared-change.pull-request-merge",
            "tripwire",
            "",
            "",
            "",
            "",
            "",
        )
        .unwrap();
        let third_id = text_of(&third, "id");
        let approved = s
            .human("auth approve", &[&third_id])
            .ends_with("auth approve", EXIT_OK);
        assert!(
            approved
                .out
                .contains("It covers every pull request merged into acme/shop"),
            "the grant confirmation names the repository: {}",
            approved.out
        );
        // `harness auth grants` says what it covers too.
        let listing = s.ok("auth grants", &["auth", "grants"]);
        assert!(
            listing
                .out
                .contains("every pull request merged into acme/shop"),
            "{}",
            listing.out
        );
        // A manual grant of a scenario: the list says the whole scenario.
        auth::add_grant("external-message", "email", &key, "", "", "").unwrap();
        let listing = s.ok("auth grants", &["auth", "grants"]);
        assert!(
            listing
                .out
                .contains("every email, to any recipient, in this project"),
            "{}",
            listing.out
        );
        // A manual core-path grant covers every line; the confirmation says so.
        let (core_request, _) = auth::file_request(
            Some(&s.project()),
            "owner-decision",
            "core-path:src/order.go#0123456789",
            "src/order.go:4 adds `c := client.New(ctx)`",
            "",
            "core-path",
            "declared",
            "",
            "",
            "",
            "",
            "",
        )
        .unwrap();
        let core_id = text_of(&core_request, "id");
        s.human("auth approve", &[&core_id])
            .ends_with("auth approve", EXIT_OK)
            .says("It covers only that dependency line in src/order.go (line digest 0123456789)");
        // `harness auth list` names the target a request is for.
        let (pending, _) = auth::file_request(
            Some(&s.project()),
            "external-message",
            "sms:+15555550100",
            "twilio api:core:messages:create --to +15555550100",
            "twilio api:core:messages:create --to +15555550100",
            "external-message.sms",
            "tripwire",
            "",
            "",
            "",
            "",
            "",
        )
        .unwrap();
        let pending_id = text_of(&pending, "id");
        let listed = s.ok("auth list", &["auth", "list"]);
        assert!(
            listed.out.contains(&format!(
                "({pending_id}) [pending] external-message/sms:+15555550100"
            )) && listed.out.contains("covers any text to +15555550100"),
            "{}",
            listed.out
        );
    }

    // --- the 0.3 adds: ask, tool note, bootstrap -------------------------------------------------

    #[test]
    fn an_ask_is_written_sent_and_answered() {
        let mut sandbox = Sandbox::new("gates-ask-");
        let task = sandbox.new_task("Publish the release", &["x"]);
        let added = sandbox
            .ok(
                "ask add",
                &[
                    "ask",
                    "add",
                    "Ask for the staging token",
                    "--who",
                    "the platform team",
                    "--for",
                    "D1",
                    "--why",
                    "only they can mint it",
                    "--task",
                    &task.id,
                ],
            )
            .says(&format!(
                "{} needs something from the platform team:",
                task.id
            ))
            .says("what: Ask for the staging token")
            .says("Written as draft");
        assert!(added.out.contains("Q-"), "{}", added.out);
        let ask_id = asks::load(&task.id)
            .unwrap()
            .first()
            .expect("the ask was written")
            .id
            .clone();
        sandbox
            .ok("ask list", &["ask", "list", "--task", &task.id])
            .says(&format!("{} [draft] — the platform team", ask_id));
        let sent = sandbox
            .run(
                "ask send",
                &[
                    "ask",
                    "send",
                    &ask_id,
                    "--channel",
                    "other",
                    "--where",
                    "the platform channel",
                    "--note",
                    "please",
                    "--task",
                    &task.id,
                ],
                &[],
            )
            .ends_with("ask send", EXIT_OK)
            .says("sent via other")
            .says("where: the platform channel");
        assert!(sent.out.contains("[asked]"), "{}", sent.out);
        sandbox
            .ok("ask board", &["ask", "board"])
            .says(&format!("{} ({})", task.title, task.id))
            .says("what: Ask for the staging token");
        sandbox
            .ok(
                "ask answer",
                &[
                    "ask",
                    "answer",
                    &ask_id,
                    "Minted and messaged",
                    "--task",
                    &task.id,
                ],
            )
            .says(&format!("Answered {} — Minted and messaged", ask_id));
        let board = sandbox.ok("ask board", &["ask", "board"]);
        assert!(
            !board.out.contains("Ask for the staging token"),
            "an answered ask is off the board:\n{}",
            board.out
        );
    }

    #[test]
    fn an_ask_is_refused_without_what_who_or_a_reason_to_go() {
        let mut sandbox = Sandbox::new("gates-ask-ref-");
        let task = sandbox.new_task("Publish the release", &["x"]);
        // On the command line a missing `what` or `--who` is clap's usage error, before any
        // command runs; the kernel keeps the same rule for whoever calls it.
        sandbox
            .run(
                "ask add",
                &["ask", "add", "--who", "someone", "--task", &task.id],
                &[],
            )
            .ends_with("ask add without what", 2)
            .refuses_with("required");
        sandbox
            .run(
                "ask add",
                &["ask", "add", "Something", "--task", &task.id],
                &[],
            )
            .ends_with("ask add without who", 2)
            .refuses_with("--who");
        let error = asks::add(&task.id, "", "someone", "", "", None).unwrap_err();
        assert_eq!(error.exit_code, EXIT_ERROR);
        assert!(
            error
                .message
                .starts_with("an ask says what must be done and who does it"),
            "{}",
            error.message
        );
        let error = asks::add(&task.id, "Something", "", "", "", None).unwrap_err();
        assert!(
            error
                .message
                .starts_with("an ask says what must be done and who does it"),
            "{}",
            error.message
        );
        let ask_id = {
            let added = sandbox
                .ok(
                    "ask add",
                    &[
                        "ask",
                        "add",
                        "Open the firewall",
                        "--who",
                        "netops",
                        "--task",
                        &task.id,
                    ],
                )
                .says("Written as draft");
            let ask = asks::load(&task.id).unwrap().remove(0);
            assert!(added.out.contains(&ask.id));
            ask.id
        };
        sandbox
            .run(
                "ask send",
                &[
                    "ask",
                    "send",
                    &ask_id,
                    "--channel",
                    "pigeon",
                    "--task",
                    &task.id,
                ],
                &[],
            )
            .ends_with("ask send bad channel", EXIT_ERROR)
            .refuses_with("`pigeon` is none of these");
        sandbox
            .run(
                "ask withdraw",
                &[
                    "ask", "withdraw", &ask_id, "--why", "short", "--task", &task.id,
                ],
                &[],
            )
            .ends_with("withdraw short", EXIT_ERROR)
            .refuses_with("say why it is no longer needed");
        sandbox
            .run(
                "ask withdraw",
                &[
                    "ask",
                    "withdraw",
                    &ask_id,
                    "--why",
                    "The firewall rule already existed",
                    "--task",
                    &task.id,
                ],
                &[],
            )
            .ends_with("withdraw", EXIT_OK)
            .says(&format!("Withdrawn {}", ask_id));
    }

    #[test]
    fn ask_send_with_no_id_sends_every_draft_of_the_task() {
        let mut sandbox = Sandbox::new("gates-ask-send-all-");
        let task = sandbox.new_task("Publish the release", &["x"]);
        for what in ["Ask for the staging token", "Ask for the route"] {
            sandbox
                .ok(
                    "ask add",
                    &[
                        "ask",
                        "add",
                        what,
                        "--who",
                        "the platform team",
                        "--task",
                        &task.id,
                    ],
                )
                .says("Written as draft");
        }
        let drafts: Vec<String> = asks::load(&task.id)
            .unwrap()
            .into_iter()
            .map(|ask| ask.id)
            .collect();
        assert_eq!(drafts.len(), 2);
        // No id: every draft goes, each printed the way a single send prints it.
        let sent = sandbox
            .run(
                "ask send",
                &[
                    "ask",
                    "send",
                    "--channel",
                    "other",
                    "--where",
                    "the platform channel",
                    "--task",
                    &task.id,
                ],
                &[],
            )
            .ends_with("ask send all", EXIT_OK)
            .says("sent via other")
            .says("where: the platform channel");
        for id in &drafts {
            assert!(sent.out.contains(&format!("{id} [asked]")), "{}", sent.out);
        }
        assert!(
            asks::load(&task.id)
                .unwrap()
                .iter()
                .all(|ask| ask.status == asks::ASKED),
            "every draft was sent"
        );
        // Again with nothing left to send: said plainly, exit 0.
        sandbox
            .run(
                "ask send",
                &["ask", "send", "--channel", "other", "--task", &task.id],
                &[],
            )
            .ends_with("ask send again", EXIT_OK)
            .says(&format!("No draft asks on {} — nothing to send.", task.id));
        // A bad channel is refused before anything is sent, even in a batch.
        let other = sandbox.new_task("Another task", &["x"]);
        sandbox.ok(
            "ask add",
            &[
                "ask",
                "add",
                "Something",
                "--who",
                "someone",
                "--task",
                &other.id,
            ],
        );
        sandbox
            .run(
                "ask send",
                &["ask", "send", "--channel", "pigeon", "--task", &other.id],
                &[],
            )
            .ends_with("ask send bad batch channel", EXIT_ERROR)
            .refuses_with("`pigeon` is none of these");
        assert_eq!(asks::load(&other.id).unwrap()[0].status, asks::DRAFT);
    }

    #[test]
    fn ask_followup_and_reschedule_record_the_act_and_move_the_date() {
        let mut sandbox = Sandbox::new("gates-ask-followup-");
        let task = sandbox.new_task("Publish the release", &["x"]);
        sandbox.ok(
            "ask add",
            &[
                "ask",
                "add",
                "Ask for the staging token",
                "--who",
                "the platform team",
                "--by",
                "2h",
                "--task",
                &task.id,
            ],
        );
        let id = asks::load(&task.id).unwrap().remove(0).id;
        sandbox.ok(
            "ask send",
            &[
                "ask",
                "send",
                &id,
                "--channel",
                "other",
                "--where",
                "the channel",
                "--task",
                &task.id,
            ],
        );
        // Neither a note nor a new date is refused.
        sandbox
            .run(
                "ask followup",
                &["ask", "followup", &id, "--task", &task.id],
                &[],
            )
            .ends_with("ask followup empty", EXIT_ERROR)
            .refuses_with("follow-up says who you contacted");
        sandbox.at("2026-12-18T13:00:00Z");
        sandbox
            .ok(
                "ask followup",
                &[
                    "ask",
                    "followup",
                    &id,
                    "--note",
                    "Called the platform team; they will look today",
                    "--task",
                    &task.id,
                ],
            )
            .says(&format!(
                "Followed up {} — Called the platform team; they will look today",
                id
            ));
        let followed = asks::load(&task.id).unwrap().remove(0);
        assert_eq!(followed.followups.len(), 1);
        assert_eq!(followed.reminded_by, "2026-12-18T12:00:00Z");
        // A past date is refused; a future one moves the deadline and clears the reminder.
        sandbox
            .run(
                "ask reschedule",
                &[
                    "ask",
                    "reschedule",
                    &id,
                    "--by",
                    "2026-12-18T09:00:00Z",
                    "--task",
                    &task.id,
                ],
                &[],
            )
            .ends_with("ask reschedule past", EXIT_ERROR)
            .refuses_with("in the future");
        sandbox
            .ok(
                "ask reschedule",
                &[
                    "ask",
                    "reschedule",
                    &id,
                    "--by",
                    "2d",
                    "--note",
                    "they promised Monday",
                    "--task",
                    &task.id,
                ],
            )
            .says(&format!(
                "Rescheduled {} — needed by 2026-12-20T13:00:00Z",
                id
            ));
        let moved = asks::load(&task.id).unwrap().remove(0);
        assert_eq!(moved.by.as_deref(), Some("2026-12-20T13:00:00Z"));
        assert!(moved.reminded_by.is_empty());
        // A follow-up on a draft is refused: it is for a sent ask.
        let other = sandbox.new_task("Another task", &["x"]);
        sandbox.ok(
            "ask add",
            &[
                "ask",
                "add",
                "Something",
                "--who",
                "someone",
                "--task",
                &other.id,
            ],
        );
        let draft = asks::load(&other.id).unwrap().remove(0).id;
        sandbox
            .run(
                "ask followup",
                &[
                    "ask",
                    "followup",
                    &draft,
                    "--note",
                    "called them",
                    "--task",
                    &other.id,
                ],
                &[],
            )
            .ends_with("ask followup draft", EXIT_ERROR)
            .refuses_with("is draft");
    }

    #[test]
    fn a_hand_fix_needs_a_reason_and_is_then_on_the_task() {
        let mut sandbox = Sandbox::new("gates-tool-note-");
        let task = sandbox.new_task("Fix the flaky build", &["x"]);
        // The same command fails and then passes on the same commit: the machine changed.
        sandbox
            .run(
                "prove",
                &["prove", "--", "sh", "-c", "test -f machine-ready"],
                &[],
            )
            .ends_with("the failing run", 1);
        fs::write(sandbox.repo.join("machine-ready"), "ready\n").unwrap();
        sandbox.ok(
            "prove",
            &["prove", "--", "sh", "-c", "test -f machine-ready"],
        );
        let fixes = tools::hand_fixes(&task);
        assert_eq!(fixes.len(), 1, "one failed then passed on the same commit");
        let fix = &fixes[0];
        // On the command line a missing `--because` is clap's usage error; the command keeps the
        // rule, in the stop gate's own words, for whatever reaches it without one.
        sandbox
            .run(
                "tool note",
                &["tool", "note", &fix.failed, &fix.passed, "--task", &task.id],
                &[],
            )
            .ends_with("note without a reason", 2)
            .refuses_with("--because");
        let without = Args::new("tool note");
        let error = cmd_tool_note(&without).unwrap_err();
        assert_eq!(error.exit_code, EXIT_ERROR);
        assert!(error
            .message
            .contains("say what changed between the two runs"));
        sandbox
            .run(
                "tool note",
                &[
                    "tool",
                    "note",
                    &fix.failed,
                    &fix.passed,
                    "--because",
                    "Bumped the toolchain pin; no code changed",
                    "--task",
                    &task.id,
                ],
                &[],
            )
            .ends_with("tool note", EXIT_OK)
            .says(&format!(
                "Noted {} → {} on {}",
                fix.failed, fix.passed, task.id
            ));
        let task = tasks::load(&task.id).unwrap();
        assert_eq!(
            tools::problems(&task),
            Vec::<String>::new(),
            "the note answers the stop gate's question"
        );
    }

    #[test]
    fn tool_change_and_declare_need_the_two_runs_and_are_recorded_on_the_task() {
        let mut sandbox = Sandbox::new("gates-tool-change-");
        let task = sandbox.new_task("Fix the flaky build", &["x"]);
        // The same command fails and then passes on the same commit: the machine changed.
        sandbox
            .run(
                "prove",
                &["prove", "--", "sh", "-c", "test -f machine-ready"],
                &[],
            )
            .ends_with("the failing run", 1);
        fs::write(sandbox.repo.join("machine-ready"), "ready\n").unwrap();
        sandbox.ok(
            "prove",
            &["prove", "--", "sh", "-c", "test -f machine-ready"],
        );
        let fix = &tools::hand_fixes(&task)[0];

        // Touching the manifest alone does not answer the gate; a tool change naming both runs does.
        fs::write(sandbox.repo.join(".harness/tools.toml"), "version = 1\n").unwrap();
        assert_eq!(
            tools::problems(&task).len(),
            1,
            "a touched manifest alone is not an answer"
        );
        let missing = sandbox.run(
            "tool change",
            &[
                "tool",
                "change",
                "--failed",
                &fix.failed,
                "--passed",
                &fix.passed,
                "--what",
                "the manifest now names the toolchain",
                "--task",
                &task.id,
            ],
            &[],
        );
        assert_eq!(missing.code, EXIT_OK, "{}", missing.err);
        let task = tasks::load(&task.id).unwrap();
        assert_eq!(
            tools::problems(&task),
            Vec::<String>::new(),
            "the tool change names both runs"
        );
        // A change without a reason is refused; a change without the pair is a usage error.
        let bare = sandbox.run(
            "tool change",
            &[
                "tool",
                "change",
                "--failed",
                &fix.failed,
                "--passed",
                &fix.passed,
                "--task",
                &task.id,
            ],
            &[],
        );
        assert_eq!(bare.code, 2, "a missing --what is a usage error");
        let without = Args::new("tool change");
        let error = cmd_tool_change(&without).unwrap_err();
        assert_eq!(error.exit_code, EXIT_ERROR);

        // `tool declare` writes a [[toolchain]] entry naming the two runs — never installs.
        let declared = sandbox.run(
            "tool declare",
            &[
                "tool",
                "declare",
                "--name",
                "harness-no-such-command-xyz",
                "--need",
                ">=1.0",
                "--runs",
                &fix.failed,
                "--runs",
                &fix.passed,
            ],
            &[],
        );
        assert_eq!(declared.code, EXIT_OK, "{}", declared.err);
        assert!(
            declared.out.contains(
                "Declared the toolchain `harness-no-such-command-xyz` in .harness/tools.toml"
            ),
            "{}",
            declared.out
        );
        let manifest = fs::read_to_string(sandbox.repo.join(".harness/tools.toml")).unwrap();
        assert!(
            manifest.contains("name = \"harness-no-such-command-xyz\""),
            "{manifest}"
        );
        assert!(
            manifest.contains(&format!(
                "learned_from = [\"{}\", \"{}\"]",
                fix.failed, fix.passed
            )),
            "{manifest}"
        );
        // The generated check script names what the machine lacks.
        let check = fs::read_to_string(sandbox.repo.join(".harness/tools/check")).unwrap();
        assert!(
            check.contains("harness-no-such-command-xyz --version | tool_ok '>=1.0'"),
            "{check}"
        );
        // Declaring with one run is refused.
        let one = sandbox.run(
            "tool declare",
            &["tool", "declare", "--name", "ghost", "--runs", &fix.failed],
            &[],
        );
        assert_ne!(one.code, EXIT_OK, "{}", one.out);
    }

    #[test]
    fn bootstrap_prints_the_detected_tool_and_write_writes_it_once() {
        let mut sandbox = Sandbox::new("gates-bootstrap-");
        fs::write(
            sandbox.repo.join("Makefile"),
            "test:\n\ttest -f app.txt\n\n.PHONY: test\n",
        )
        .unwrap();
        let printed = sandbox.ok("bootstrap", &["bootstrap"]);
        printed
            .says("version = 1")
            .says("[[step]]")
            .says("name = \"test\"")
            .says("run = \"make test\"");
        assert!(
            !sandbox.repo.join(".harness/tools.toml").exists(),
            "without --write nothing was written"
        );
        sandbox
            .ok("bootstrap", &["bootstrap", "--write"])
            .says("Wrote .harness/tools.toml");
        assert!(sandbox.repo.join(".harness/tools.toml").is_file());
        sandbox
            .ok("bootstrap", &["bootstrap", "--write"])
            .says("Kept .harness/tools.toml: it is already somebody's work");
    }

    /// The run id a receipt prints.
    fn run_id(out: &str) -> String {
        Regex::new(r"E-\d{8}-[0-9a-f]{6}")
            .unwrap()
            .find(out)
            .map(|found| found.as_str().to_string())
            .expect("a receipt names its run")
    }

    /// The sandbox with the fake provider of the testbed fixtures as `.harness/providers/fake`, and
    /// `items` added to the contract.
    fn testbed_sandbox(tag: &str, items: &str) -> Sandbox {
        let sandbox = Sandbox::new(tag);
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testbed");
        let providers = sandbox.repo.join(".harness/providers");
        fs::create_dir_all(&providers).unwrap();
        for name in ["fake.toml", "fake-provider.sh"] {
            fs::copy(fixtures.join(name), providers.join(name)).unwrap();
        }
        let mut contract = fs::read_to_string(sandbox.repo.join(".harness/project.toml")).unwrap();
        contract.push_str(items);
        fs::write(sandbox.repo.join(".harness/project.toml"), contract).unwrap();
        sandbox
    }

    #[test]
    fn a_provider_is_listed_identified_and_measured_against_the_protocol() {
        let mut sandbox = testbed_sandbox("gates-testbed-cli-", "");
        sandbox
            .ok("testbed list", &["testbed", "list"])
            .says("fake")
            .says("route, code");
        sandbox
            .ok("testbed discover", &["testbed", "discover", "fake"])
            .says("instance a")
            .says("instance b");
        sandbox
            .ok(
                "testbed identify",
                &[
                    "testbed",
                    "identify",
                    "fake",
                    "--instance",
                    "b",
                    "--key",
                    "route.lane",
                ],
            )
            .says("route.lane=lane-b (version 1)");
        sandbox
            .ok("testbed conform", &["testbed", "conform", "fake"])
            .says("L4 passed")
            .says("fake reaches L4");
        let task = sandbox.new_task("on the fake", &[]);
        sandbox
            .ok("testbed ledger", &["testbed", "ledger", "--task", &task.id])
            .says("nothing claimed, nothing to undo");
        sandbox
            .run("testbed identify", &["testbed", "identify", "nowhere"], &[])
            .ends_with("no such provider", EXIT_ERROR)
            .refuses_with("no provider `nowhere`");
    }

    #[test]
    fn a_project_item_on_a_provider_is_checked_validated_by_version_and_observed() {
        let items = "\n[[dod.item]]\nid = \"on-lane\"\ntext = \"Works in lane a\"\nrun = \"test -d .\"\nprovider = \"fake\"\n\
                     [dod.item.env]\n\"route.lane\" = \"lane-a\"\n\"observe.order\" = { within_s = 5, until = \"order seen\" }\n\
                     \n[[dod.item]]\nid = \"moved\"\ntext = \"Nothing moves under it\"\n\
                     run = \"echo 7 > .harness/providers/state/a.code.search.version\"\nprovider = \"fake\"\n\
                     [dod.item.env]\n\"code.search\" = \"search-v1\"\n";
        let mut sandbox = testbed_sandbox("gates-testbed-item-", items);
        let task = sandbox.new_task("in the lane", &[]);
        let checked = sandbox.run(
            "dod check",
            &["dod", "check", "--task", &task.id, "--json"],
            &[],
        );
        let verdicts: Value = serde_json::from_str(&checked.out).unwrap_or(Value::Null);
        let find = |id: &str| {
            verdicts
                .as_array()
                .or_else(|| verdicts.get("results").and_then(Value::as_array))
                .and_then(|items| items.iter().find(|item| item["id"] == id))
                .cloned()
                .unwrap_or_else(|| panic!("no {id} in {}", checked.out))
        };
        let on_lane = find("on-lane");
        assert_eq!(on_lane["status"], "pass", "{on_lane}");
        let evidence_id = on_lane["evidence"].as_str().unwrap().to_string();
        sandbox
            .ok("evidence show", &["evidence", "show", &evidence_id])
            .says("environment: observe.order within 5s until order seen, route.lane=lane-a")
            .says("provider: fake")
            .says("version: route.lane at 1")
            .says("validated: nothing it read changed during the run")
            .says("window: order seen within 5s — seen");
        let moved = find("moved");
        assert_eq!(moved["status"], "fail", "{moved}");
        assert!(
            moved["detail"]
                .as_str()
                .unwrap()
                .contains("void: code.search search-v1@1 → search-v1@7"),
            "{moved}"
        );
    }

    #[test]
    fn a_check_that_claims_a_party_runs_only_with_all_of_it_and_gives_it_back() {
        let items = "\n[[dod.item]]\nid = \"delivered\"\ntext = \"Delivered to every device\"\nrun = \"test -d .\"\n\
                     provider = \"fake\"\nclaim = [\"phone-old\", \"phone-new\", \"tablet\"]\n\
                     [dod.item.env]\n\"route.lane\" = \"lane-a\"\n";
        let mut sandbox = testbed_sandbox("gates-testbed-party-", items);
        let other = sandbox.new_task("someone else", &[]);
        sandbox
            .run(
                "testbed claim",
                &["testbed", "claim", "fake", "tablet", "--task", &other.id],
                &[],
            )
            .ends_with("asks", auth::EXIT_ASK);
        approve_everything();
        sandbox
            .ok(
                "testbed claim",
                &["testbed", "claim", "fake", "tablet", "--task", &other.id],
            )
            .says("claimed tablet");
        let task = sandbox.new_task("to every device", &[]);
        let item = |sandbox: &mut Sandbox| -> Value {
            let checked = sandbox.run(
                "dod check",
                &["dod", "check", "--task", &task.id, "--json"],
                &[],
            );
            let all: Value = serde_json::from_str(&checked.out).expect("json");
            all.as_array()
                .or_else(|| all.get("results").and_then(Value::as_array))
                .expect("a list of verdicts")
                .iter()
                .find(|item| item["id"] == "delivered")
                .cloned()
                .expect("the item")
        };
        assert!(item(&mut sandbox)["detail"]
            .as_str()
            .unwrap()
            .starts_with("waiting for authorization"));
        approve_everything();
        let blocked = item(&mut sandbox);
        assert_eq!(blocked["status"], "fail", "{blocked}");
        let detail = blocked["detail"].as_str().unwrap();
        assert!(
            detail.contains("tablet: held") && detail.contains("not run"),
            "{detail}"
        );
        assert_eq!(blocked["evidence"], "", "nothing ran");
        sandbox
            .ok("testbed ledger", &["testbed", "ledger", "--task", &task.id])
            .says("nothing claimed, nothing to undo");
        sandbox.run(
            "testbed claim",
            &[
                "testbed",
                "claim",
                "fake",
                "phone-old",
                "phone-new",
                "--task",
                &other.id,
            ],
            &[],
        );
        approve_everything();
        sandbox
            .ok(
                "testbed claim",
                &[
                    "testbed",
                    "claim",
                    "fake",
                    "phone-old",
                    "phone-new",
                    "--task",
                    &other.id,
                ],
            )
            .says("claimed phone-old")
            .says("claimed phone-new");
        sandbox.ok(
            "testbed unclaim",
            &[
                "testbed",
                "unclaim",
                "fake",
                "phone-old",
                "phone-new",
                "tablet",
                "--task",
                &other.id,
            ],
        );

        item(&mut sandbox);
        approve_everything();
        let passed = item(&mut sandbox);
        assert_eq!(passed["status"], "pass", "{passed}");
        assert!(
            passed["detail"]
                .as_str()
                .unwrap()
                .contains("0 undone, 3 given back"),
            "{passed}"
        );
        sandbox
            .ok("testbed ledger", &["testbed", "ledger", "--task", &task.id])
            .says("nothing claimed, nothing to undo");
    }

    #[test]
    fn a_check_that_prepares_and_acts_undoes_both_after_a_failed_run_too() {
        let items = "\n[[dod.item]]\nid = \"ordered\"\ntext = \"The order shows in lane x\"\nrun = \"false\"\nprovider = \"fake\"\n\
                     prepare = { \"route.lane\" = \"lane-x\" }\nact = { order = \"1\" }\n\
                     [dod.item.env]\n\"route.lane\" = \"lane-x\"\n";
        let mut sandbox = testbed_sandbox("gates-testbed-act-", items);
        let task = sandbox.new_task("an order", &[]);
        let item = |sandbox: &mut Sandbox| -> Value {
            let checked = sandbox.run(
                "dod check",
                &["dod", "check", "--task", &task.id, "--json"],
                &[],
            );
            let all: Value = serde_json::from_str(&checked.out).expect("json");
            all.as_array()
                .or_else(|| all.get("results").and_then(Value::as_array))
                .expect("a list of verdicts")
                .iter()
                .find(|item| item["id"] == "ordered")
                .cloned()
                .expect("the item")
        };
        let waiting = item(&mut sandbox);
        assert_eq!(waiting["status"], "fail", "{waiting}");
        assert!(
            waiting["detail"]
                .as_str()
                .unwrap()
                .starts_with("waiting for authorization"),
            "{waiting}"
        );
        assert!(
            waiting["detail"].as_str().unwrap().contains("not run"),
            "{waiting}"
        );
        assert_eq!(
            auth::unanswered(None).unwrap().len(),
            3,
            "prepare, act and compensate are asked about at once"
        );
        assert_eq!(
            sandbox
                .ok("testbed ledger", &["testbed", "ledger", "--task", &task.id])
                .out
                .contains("nothing claimed"),
            true
        );

        approve_everything();
        let failed = item(&mut sandbox);
        assert_eq!(failed["status"], "fail", "{failed}");
        let detail = failed["detail"].as_str().unwrap();
        assert!(
            detail.contains("2 undone, 0 given back"),
            "the run failed and both were undone: {detail}"
        );
        assert_ne!(failed["evidence"], "", "the run happened");
        sandbox
            .ok("testbed ledger", &["testbed", "ledger", "--task", &task.id])
            .says("an order placed");
        sandbox
            .ok(
                "testbed identify",
                &[
                    "testbed",
                    "identify",
                    "fake",
                    "--instance",
                    "a",
                    "--key",
                    "route.lane",
                ],
            )
            .says("route.lane=lane-a");

        let again = item(&mut sandbox);
        assert!(
            again["detail"]
                .as_str()
                .unwrap()
                .starts_with("waiting for authorization"),
            "a yes is spent by the run it allowed: {again}"
        );
    }

    #[test]
    fn a_task_starts_by_reading_what_its_checks_need_and_asks_for_what_only_a_person_gives() {
        let items = "\n[[dod.item]]\nid = \"on-lane\"\nrun = \"true\"\nprovider = \"fake\"\n\
                     [dod.item.env]\n\"route.lane\" = \"lane-a\"\n\"code.*\" = { bound = \"task\" }\n\
                     \n[[dod.item]]\nid = \"supplier\"\nrun = \"true\"\nread = { \"ext.supplier\" = \"cat supplier\" }\n\
                     [dod.item.env]\n\"ext.supplier\" = \"sandbox\"\n\
                     \n[[dod.item]]\nid = \"account\"\nrun = \"true\"\nprovider = \"fake\"\n\
                     [dod.item.env]\n\"identity.account\" = \"addon\"\n";
        let mut sandbox = testbed_sandbox("gates-testbed-resolve-", items);
        fs::write(sandbox.repo.join("supplier"), "real\n").unwrap();
        fs::create_dir_all(sandbox.repo.join(".harness/providers/state")).unwrap();
        fs::write(
            sandbox.repo.join(".harness/providers/state/needs_human"),
            "identity.account\n",
        )
        .unwrap();
        let started = sandbox.ok(
            "task new",
            &["task", "new", "Book on the sandbox", "--dod", "booked"],
        );
        started
            .says("environment: on-lane — ready: route.lane=lane-a; 1 more checked when it runs")
            .says("environment: supplier — ext.supplier=sandbox wanted, found ext.supplier=real (read by `cat supplier`)")
            .says("environment: account — needs addon on the account from supplier manager: an ask is drafted")
            .says("reads them again");
        sandbox
            .ok("ask list", &["ask", "list"])
            .says("addon on the account (for account)");
        fs::write(sandbox.repo.join("supplier"), "sandbox\n").unwrap();
        sandbox
            .run("testbed resolve", &["testbed", "resolve"], &[])
            .ends_with("one gap left", EXIT_ERROR)
            .says("ready supplier");
        let asks = sandbox.ok("ask list", &["ask", "list"]).out;
        assert_eq!(
            asks.matches("addon on the account").count(),
            1,
            "asked once: {asks}"
        );
    }

    fn approve_everything() {
        for request in auth::unanswered(None).unwrap() {
            auth::approve_as_human(request["id"].as_str().unwrap());
        }
    }

    #[test]
    fn a_run_on_hardware_a_cannot_attest_an_item_that_wants_hardware_b() {
        let mut sandbox = Sandbox::new("gates-under-test-");
        let task = sandbox.new_task("works on revision B", &[]);
        sandbox
            .ok(
                "dod add",
                &[
                    "dod",
                    "add",
                    "passes on hardware B",
                    "--on",
                    "hw=B",
                    "--task",
                    &task.id,
                ],
            )
            .says("on hw=B: attest it with a passing run");

        fs::write(sandbox.repo.join("rev"), "A\n").unwrap();
        let on_a = sandbox.ok(
            "prove",
            &[
                "prove",
                "--on-read",
                "hw=cat rev",
                "--task",
                &task.id,
                "--",
                "grep",
                "-q",
                ".",
                "rev",
            ],
        );
        let on_a = run_id(&on_a.says("on hw=A").out);
        // The task names no layer, so the run is cited with the words that show the item (#433);
        // with them, what is refused here is the hardware, not the missing words.
        sandbox
            .run(
                "dod attest",
                &[
                    "dod",
                    "attest",
                    "D1",
                    "--evidence",
                    &format!("{on_a}: the board"),
                    "--quote",
                    "grep -q . rev",
                    "--task",
                    &task.id,
                ],
                &[],
            )
            .ends_with("attest on A", EXIT_ERROR)
            .refuses_with(&format!(
                "hw=B wanted; {on_a} ran on hw=A (read by `cat rev`)"
            ));

        fs::write(sandbox.repo.join("rev"), "B\n").unwrap();
        let on_b = sandbox.ok(
            "prove",
            &[
                "prove",
                "--on-read",
                "hw=cat rev",
                "--on",
                "bench=lab-1",
                "--task",
                &task.id,
                "--",
                "grep",
                "-q",
                ".",
                "rev",
            ],
        );
        let on_b = run_id(&on_b.says("on bench=lab-1, hw=B").out);
        sandbox.ok(
            "dod attest",
            &[
                "dod",
                "attest",
                "D1",
                "--evidence",
                &format!("{on_b}: the board"),
                "--quote",
                "grep -q . rev",
                "--task",
                &task.id,
            ],
        );
        sandbox
            .ok("evidence show", &["evidence", "show", &on_b])
            .says("on: bench=lab-1 (declared, not read)")
            .says("on: hw=B (read by `cat rev`)");
        sandbox
            .run(
                "dod check",
                &["dod", "check", "--no-run", "--task", &task.id],
                &[],
            )
            .says("attested (on hw=B)");
    }

    #[test]
    fn what_a_run_is_about_is_refused_when_it_cannot_be_read_or_is_given_twice() {
        let mut sandbox = Sandbox::new("gates-under-test-refused-");
        let task = sandbox.new_task("refusals", &[]);
        sandbox
            .run(
                "prove",
                &[
                    "prove",
                    "--on-read",
                    "hw=false",
                    "--",
                    "test",
                    "-f",
                    "app.txt",
                ],
                &[],
            )
            .ends_with("unreadable", EXIT_ERROR)
            .refuses_with("cannot read hw: `false` failed");
        sandbox
            .run(
                "prove",
                &[
                    "prove",
                    "--on-read",
                    "hw=true",
                    "--",
                    "test",
                    "-f",
                    "app.txt",
                ],
                &[],
            )
            .ends_with("prints nothing", EXIT_ERROR)
            .refuses_with("printed nothing");
        sandbox
            .run(
                "prove",
                &[
                    "prove",
                    "--on",
                    "hw=A",
                    "--on-read",
                    "hw=echo B",
                    "--",
                    "test",
                    "-f",
                    "app.txt",
                ],
                &[],
            )
            .ends_with("twice", EXIT_ERROR)
            .refuses_with("hw is given twice");
        sandbox
            .run(
                "prove",
                &["prove", "--on", "hw", "--", "test", "-f", "app.txt"],
                &[],
            )
            .ends_with("no value", EXIT_ERROR)
            .refuses_with("is not KEY=VALUE");
        sandbox
            .run(
                "dod add",
                &[
                    "dod",
                    "add",
                    "x",
                    "--on",
                    "hw=B",
                    "--check",
                    "test -f app.txt",
                    "--task",
                    &task.id,
                ],
                &[],
            )
            .ends_with("check and on", EXIT_ERROR)
            .refuses_with("drop --check");
        // The gate runs through the same path, and a run that names nothing reads as it always did.
        sandbox
            .ok(
                "prove",
                &["prove", "--on", "env=ci", "--", "test -f app.txt"],
            )
            .says("on env=ci");
        let plain = run_id(&sandbox.ok("prove", &["prove", "--", "test", "-d", "."]).out);
        let shown = sandbox.ok("evidence show", &["evidence", "show", &plain, "--json"]);
        assert!(!shown.out.contains("under_test"), "{}", shown.out);
    }

    #[test]
    fn bootstrap_environments_lists_what_the_repository_describes_and_writes_nothing() {
        let mut sandbox = Sandbox::new("gates-environments-");
        fs::write(
            sandbox.repo.join("Makefile"),
            "test:\n\ttrue\ntest-integration:\n\ttrue\n",
        )
        .unwrap();
        fs::write(
            sandbox.repo.join("compose.yaml"),
            "services:\n  db:\n    image: postgres\n",
        )
        .unwrap();
        sandbox
            .ok("bootstrap", &["bootstrap", "--environments"])
            .says("nothing was run")
            .says("make test-integration")
            .says("a compose file that starts db")
            .says("Nothing here names: api, e2e.")
            .says("harness playbook verifiable-environment");
        assert!(
            !sandbox.repo.join(".harness/tools.toml").exists(),
            "listing environments writes nothing"
        );
    }

    #[test]
    fn rsi_sample_takes_a_relative_directory() {
        let mut sandbox = Sandbox::new("gates-rsi-relative-");
        let at = sandbox.tree.path().to_path_buf();
        let made = sandbox.run_in(
            &at,
            "rsi sample",
            &["rsi", "sample", "./relative-sample"],
            &[],
        );
        assert_eq!(made.code, EXIT_OK, "{}\n{}", made.out, made.err);
        let sample = at.join("relative-sample");
        sandbox
            .ok("rsi check", &["rsi", "check", &sample.to_string_lossy()])
            .says("ok cand_sample_v1");
    }

    #[test]
    fn rsi_sample_pr_and_rollback_work_through_the_cli_without_touching_main() {
        let mut sandbox = Sandbox::new("gates-rsi-source-");
        let sample_dir = sandbox.tree.path().join("sample");
        let sample = sample_dir.to_string_lossy().into_owned();
        sandbox
            .ok("rsi sample", &["rsi", "sample", &sample])
            .says("sample source candidate in");
        let checked = sandbox.ok("rsi check", &["rsi", "check", &sample]);
        checked
            .says("ok cand_sample_v1")
            .says("source base=")
            .says("main checkout untouched");
        let candidate_repo = sample_dir.join("repo");
        let main_sample_before = util::git_head(&candidate_repo);
        let candidate_before = util::git_head(&sample_dir.join("candidate"));
        assert_ne!(
            main_sample_before, candidate_before,
            "sample has base and candidate commits"
        );

        sandbox.ok(
            "task new",
            &[
                "task",
                "new",
                "Review the sample RSI candidate",
                "--due",
                "2h",
                "--dod",
                "PR draft reviewed",
            ],
        );
        // Without an independent reverification report the owner-decision ask is refused, and the
        // refusal names the report it looked for.
        sandbox
            .run("rsi adopt", &["rsi", "adopt", &sample], &[])
            .ends_with("rsi adopt", EXIT_ERROR)
            .refuses_with("needs an independent reverification report");

        // The verifier's accept report, bound to this candidate's base/candidate SHAs and diff.
        let manifest: Value =
            serde_json::from_str(&fs::read_to_string(sample_dir.join("manifest.json")).unwrap())
                .unwrap();
        let binding = crate::rsi_reverify::Binding {
            candidate_id: "cand_sample_v1".to_string(),
            base_sha: manifest["source"]["base_sha"].as_str().unwrap().to_string(),
            candidate_sha: manifest["source"]["candidate_sha"]
                .as_str()
                .unwrap()
                .to_string(),
            diff_sha256: manifest["source"]["diff_sha256"]
                .as_str()
                .unwrap()
                .to_string(),
            fold: "fold-a".to_string(),
        };
        // The verifier's runs are real: engineer `owl` keeps one record per point per arm per
        // repeat in their own store, which is what the adoption gate reads the verdict against.
        let candidate_repo_for_runs = candidate_repo.clone();
        let accept = crate::rsi_reverify::backed_report(
            &mut sandbox.home,
            &candidate_repo_for_runs,
            "owl",
            "example",
            &binding,
            &[("prints-fixed", "check"), ("keeps-the-gate", "check")],
            2,
            1.0,
        );
        let report_path = sample_dir.join("reverify").join("report.json");
        fs::create_dir_all(report_path.parent().unwrap()).unwrap();
        fs::write(&report_path, serde_json::to_string_pretty(&accept).unwrap()).unwrap();
        sandbox
            .run("rsi adopt", &["rsi", "adopt", &sample], &[])
            .ends_with("rsi adopt", EXIT_NOT_DONE)
            .says("adopted prep for cand_sample_v1")
            .says("independent reverification")
            .says("evidence backing: 8 kept run(s)")
            .says("owner decision still required — harness did not write the base branch and did not merge");
        assert_eq!(
            util::git_head(&candidate_repo),
            main_sample_before,
            "adopt did not write main"
        );
        assert_ne!(
            util::git(
                &candidate_repo,
                &["merge-base", "--is-ancestor", &candidate_before, "main"]
            )
            .0,
            0,
            "adopt did not merge the candidate"
        );

        let draft_path = sandbox.tree.path().join("pr.md");
        let draft = draft_path.to_string_lossy().into_owned();
        sandbox
            .ok("rsi pr", &["rsi", "pr", &sample, "--out", &draft])
            .says("wrote PR draft");
        let text = fs::read_to_string(&draft_path).unwrap();
        assert!(text.contains("cand_sample_v1"), "{text}");
        assert!(text.contains(&main_sample_before), "{text}");
        assert!(text.contains(&candidate_before), "{text}");
        assert!(text.contains("harness rsi rollback"), "{text}");
        assert!(
            text.contains("harness does not push, merge or adopt"),
            "{text}"
        );
        let printed = sandbox.ok("rsi pr", &["rsi", "pr", &sample]);
        printed.says("# RSI candidate cand_sample_v1");

        sandbox
            .ok("rsi rollback", &["rsi", "rollback", &sample])
            .says("rollback demo for cand_sample_v1")
            .says("restored (identical)")
            .says("base branch main stayed at");
        assert_eq!(
            util::git_head(&candidate_repo),
            main_sample_before,
            "rollback left main alone"
        );
        assert_eq!(
            util::git_head(&sample_dir.join("candidate")),
            candidate_before,
            "rollback left the candidate worktree alone"
        );

        // Tamper with the manifest: an auto-adopt request and an out-of-scope path are refused.
        let manifest_path = sample_dir.join("manifest.json");
        let original: Value =
            serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        let mut auto = original.clone();
        auto["auto_adopt"] = json!(true);
        fs::write(&manifest_path, serde_json::to_string_pretty(&auto).unwrap()).unwrap();
        sandbox
            .run("rsi check", &["rsi", "check", &sample], &[])
            .ends_with("rsi check", EXIT_ERROR)
            .refuses_with("auto_adopt");
        let mut scope = original.clone();
        scope["source"]["allowed_paths"] = json!(["docs/**"]);
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&scope).unwrap(),
        )
        .unwrap();
        sandbox
            .run("rsi check", &["rsi", "check", &sample], &[])
            .ends_with("rsi check", EXIT_ERROR)
            .refuses_with("outside the allowed scope");
        let mut drift = original.clone();
        drift["source"]["base_sha"] = json!("0".repeat(40));
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&drift).unwrap(),
        )
        .unwrap();
        sandbox
            .run("rsi check", &["rsi", "check", &sample], &[])
            .ends_with("rsi check", EXIT_ERROR)
            .refuses_with("baseline drift");
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&original).unwrap(),
        )
        .unwrap();
        sandbox.ok("rsi check", &["rsi", "check", &sample]);
    }

    #[test]
    fn rsi_check_still_accepts_a_v0_sample() {
        let mut sandbox = Sandbox::new("gates-rsi-v0-");
        let evidence = paths::home().join("evidence/demo/2026-12-18");
        fs::create_dir_all(evidence.join("ev_bad")).unwrap();
        fs::create_dir_all(evidence.join("ev_good")).unwrap();
        let dir = sandbox.tree.path().join("v0");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("manifest.json"),
            r#"{"schema":"harness.rsi.candidate/v0","id":"cand_v0_cli","host":"gear","hypothesis":"old sample still passes","targets":["playbook:intake"],"bad_evidence":["ev_bad"],"good_evidence":["ev_good"]}"#,
        )
        .unwrap();
        let sample = dir.to_string_lossy().into_owned();
        sandbox
            .ok("rsi check", &["rsi", "check", &sample])
            .says("ok cand_v0_cli host=gear targets=1 bad=1 good=1");
    }

    #[test]
    fn a_repository_that_holds_no_contract_is_verified_and_tooled_all_the_same() {
        // The model: a repository needs nothing installed. Where it holds no contract, what
        // `verify` runs and what its tools are is found by detection; only a work order, which is
        // written from the contract, still asks for one.
        let mut sandbox = Sandbox::new("gates-no-contract-");
        fs::remove_file(sandbox.repo.join(".harness/project.toml")).unwrap();
        fs::write(
            sandbox.repo.join("Makefile"),
            "test:\n\ttest -f app.txt\n\n.PHONY: test\n",
        )
        .unwrap();
        testutil::git(&sandbox.repo, &["git", "add", "-A"]);
        testutil::git(
            &sandbox.repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "no contract",
            ],
        );
        sandbox
            .ok("bootstrap", &["bootstrap", "--write"])
            .says("Wrote .harness/tools.toml");
        sandbox
            .ok("tool check", &["tool", "check"])
            .says(".harness/tools is as .harness/tools.toml generates it.");
        sandbox.ok("verify", &["verify"]).says("PASS verify [E-");
        sandbox
            .ok("prove", &["prove", "--", "./.harness/tools/test"])
            .says("PASS");
        sandbox
            .ok("evidence list", &["evidence", "list"])
            .says("verify — make test")
            .says("./.harness/tools/test");
        sandbox
            .run("delegate", &["delegate", "--dry-run", "do something"], &[])
            .ends_with("delegate", EXIT_ERROR)
            .refuses_with("has no .harness/project.toml yet");
    }

    #[test]
    fn economics_scores_a_layer_across_the_engineers_here() {
        let mut sandbox = Sandbox::new("gates-econ-layer-");
        let task = sandbox.new_task("Route the gift endpoint", &["Route decided"]);
        let mut layered = task.clone();
        tasks::amend(
            &mut layered,
            "layer system",
            &[("layer", Value::String("system".to_string()))],
        )
        .unwrap();
        // A second engineer on this machine with a task at the same layer.
        let grace = machine::engineer_home("grace");
        fs::create_dir_all(grace.join("tasks")).unwrap();
        fs::write(
            grace.join("engineer.toml"),
            "[engineer]\nid = \"grace-sre\"\nname = \"Grace\"\n",
        )
        .unwrap();
        util::atomic_write(&machine::roster_path(), "default = \"default\"\n", 0o644).unwrap();
        let theirs = Task {
            id: "T-grace-20261218-route".to_string(),
            title: "Route the gift endpoint".to_string(),
            state: "active".to_string(),
            owner: "grace-sre".to_string(),
            root: sandbox.repo.to_string_lossy().into_owned(),
            created: NOW.to_string(),
            started: Some(NOW.to_string()),
            updated: NOW.to_string(),
            layer: "system".to_string(),
            ..Task::default()
        };
        let grace_dir = grace.join("tasks").join(&theirs.id);
        fs::create_dir_all(&grace_dir).unwrap();
        util::write_json(
            &grace_dir.join("task.json"),
            &serde_json::to_value(&theirs).unwrap(),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let outcome = sandbox.run(
            "economics score",
            &["economics", "score", "--layer", "P7"],
            &[],
        );
        assert!(
            outcome
                .out
                .contains("Economics layer — P7 system — 2 task(s)"),
            "{}",
            outcome.out
        );
        assert!(
            outcome.out.contains("owners: default, grace"),
            "{}",
            outcome.out
        );
        assert!(
            outcome.out.contains("T-grace-20261218-route"),
            "{}",
            outcome.out
        );
        assert_eq!(
            outcome.code, EXIT_NOT_DONE,
            "open tasks are not done: {}",
            outcome.out
        );
        let json = sandbox.run(
            "economics score",
            &["economics", "score", "--layer", "system", "--json"],
            &[],
        );
        let value: Value = serde_json::from_str(json.out.trim()).expect("layer score JSON");
        assert_eq!(value["layer"], "system");
        assert_eq!(value["tasks"].as_array().unwrap().len(), 2);
        assert_eq!(value["indicators"]["dod_ok"], false);
        assert!(
            !grace.join("tasks/index.json").exists(),
            "scoring must not write into another engineer's home"
        );
        // Without `--layer`, `economics score` still scores the task in hand.
        let plain = sandbox.run("economics score", &["economics", "score"], &[]);
        assert!(plain.out.contains("Economics — "), "{}", plain.out);
        assert!(!plain.out.contains("Economics layer"), "{}", plain.out);
    }
    #[test]
    fn verify_in_a_sibling_worktree_does_not_take_the_main_checkouts_task() {
        let mut sandbox = Sandbox::new("gates-verify-checkout-");
        let task = sandbox.new_task("Add retry", &["x"]);
        // A linked worktree of the same repository, on its own branch, with the same gate.
        let wt = sandbox.tree.path().join("sibling");
        testutil::git(
            &sandbox.repo,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                wt.to_str().unwrap(),
                "-b",
                "sibling",
            ],
        );
        let wt = util::realpath(&wt);
        let _cwd = CwdGuard(std::env::current_dir().unwrap());
        std::env::set_current_dir(&wt).unwrap();
        let outcome = sandbox.ok("verify", &["verify"]);
        drop(_cwd);
        assert!(outcome.out.contains("PASS"), "{}", outcome.out);
        // The evidence the gate recorded in the sibling names no task of the main checkout.
        let recorded: Vec<Value> = evidence::entries(&sandbox.project(), 0, "")
            .into_iter()
            .filter(|entry| entry.get("label").and_then(Value::as_str) == Some("verify"))
            .collect();
        assert!(!recorded.is_empty(), "verify recorded evidence");
        let last = recorded.last().unwrap();
        assert_eq!(
            last.get("task").and_then(Value::as_str),
            Some(""),
            "the sibling has no task in hand, so verify is recorded against none: {last}"
        );
        let main_focused = tasks::focused_in(&sandbox.repo).unwrap();
        assert_eq!(
            main_focused.id, task.id,
            "the main checkout keeps its task in hand"
        );
    }

    #[test]
    fn economics_round_budgets_enforce_caps_dedupe_and_reconcile_through_the_cli() {
        let mut sandbox = Sandbox::new("gates-econ-round-");
        // Start a capped round: 100k tokens, $10.00; split 50/10/40.
        sandbox
            .ok(
                "economics round",
                &[
                    "economics",
                    "round",
                    "--id",
                    "round-1",
                    "--tokens",
                    "100000",
                    "--cost",
                    "10",
                ],
            )
            .says("Round round-1")
            .says("rsi    50%")
            .says("seller 10%")
            .says("org    40%");
        // A round cannot be overwritten.
        sandbox
            .run(
                "economics round",
                &["economics", "round", "--id", "round-1", "--tokens", "5"],
                &[],
            )
            .ends_with("economics round again", EXIT_ERROR);

        // Reserve two parallel rsi calls: both holds count before either settles.
        sandbox
            .ok(
                "economics reserve",
                &[
                    "economics",
                    "reserve",
                    "--round",
                    "round-1",
                    "--call",
                    "c1",
                    "--run",
                    "run-1",
                    "--candidate",
                    "cand-1",
                    "--model",
                    "sonnet",
                    "--session",
                    "rsi",
                    "--tokens",
                    "20000",
                ],
            )
            .says("RESERVED R-c1");
        sandbox
            .ok(
                "economics reserve",
                &[
                    "economics",
                    "reserve",
                    "--round",
                    "round-1",
                    "--call",
                    "c2",
                    "--run",
                    "run-1",
                    "--candidate",
                    "cand-2",
                    "--model",
                    "sonnet",
                    "--session",
                    "rsi",
                    "--tokens",
                    "20000",
                ],
            )
            .says("RESERVED R-c2");
        // The rsi share (50k) is full: a third reservation is refused before dispatch, exit 2.
        sandbox
            .run(
                "economics reserve",
                &[
                    "economics",
                    "reserve",
                    "--round",
                    "round-1",
                    "--call",
                    "c3",
                    "--run",
                    "run-1",
                    "--candidate",
                    "cand-3",
                    "--model",
                    "sonnet",
                    "--session",
                    "rsi",
                    "--tokens",
                    "20000",
                ],
                &[],
            )
            .ends_with("economics reserve over budget", EXIT_NOT_DONE)
            .says("REFUSED (over_budget)");
        // Settling a call never reserved is refused too.
        sandbox
            .run(
                "economics settle",
                &[
                    "economics",
                    "settle",
                    "--round",
                    "round-1",
                    "--call",
                    "ghost",
                    "--input",
                    "10",
                    "--output",
                    "1",
                ],
                &[],
            )
            .ends_with("economics settle ghost", EXIT_NOT_DONE)
            .says("REFUSED (no_reservation)");

        // Settle c1: input 10k, output 2k, cache read 5k → estimate $0.06. Then retry larger and
        // a repeated event id: one call, one charge, the larger figure stands.
        sandbox
            .ok(
                "economics settle",
                &[
                    "economics",
                    "settle",
                    "--round",
                    "round-1",
                    "--call",
                    "c1",
                    "--input",
                    "10000",
                    "--output",
                    "2000",
                    "--cache-read",
                    "5000",
                    "--attempt",
                    "1",
                    "--event-id",
                    "e1",
                ],
            )
            .says("SETTLED c1")
            .says("estimate $0.061500");
        sandbox
            .ok(
                "economics settle",
                &[
                    "economics",
                    "settle",
                    "--round",
                    "round-1",
                    "--call",
                    "c1",
                    "--input",
                    "10000",
                    "--output",
                    "2000",
                    "--cache-read",
                    "5000",
                    "--attempt",
                    "1",
                    "--event-id",
                    "e1",
                ],
            )
            .says("folded into the one charge");
        let retry = sandbox.ok(
            "economics settle",
            &[
                "economics",
                "settle",
                "--round",
                "round-1",
                "--call",
                "c1",
                "--input",
                "12000",
                "--output",
                "3000",
                "--cache-read",
                "5000",
                "--attempt",
                "2",
                "--event-id",
                "e2",
            ],
        );
        retry.says("kept the larger");

        // Settle c2 as unknown: listed apart, holds the cap, blocks further dispatch.
        sandbox
            .ok(
                "economics settle",
                &[
                    "economics",
                    "settle",
                    "--round",
                    "round-1",
                    "--call",
                    "c2",
                    "--usage-unknown",
                    "--event-id",
                    "e-lost",
                ],
            )
            .says("usage unknown");
        sandbox
            .run(
                "economics reserve",
                &[
                    "economics",
                    "reserve",
                    "--round",
                    "round-1",
                    "--call",
                    "org-1",
                    "--run",
                    "run-2",
                    "--model",
                    "haiku",
                    "--session",
                    "org",
                    "--tokens",
                    "1000",
                ],
                &[],
            )
            .ends_with("economics reserve while unknown", EXIT_NOT_DONE)
            .says("REFUSED (unknown_usage)");

        // Reconcile: actual vs estimated, unknown apart, zero delivery named.
        sandbox
            .ok(
                "economics reconcile",
                &[
                    "economics",
                    "reconcile",
                    "--round",
                    "round-1",
                    "--effective",
                    "run-1:cand-1",
                ],
            )
            .says("Dedupe: 4 raw event(s) → 2 unique call(s), 1 duplicate event(s), 1 retr(y/ies)")
            .says("Unknown: 1 call(s)")
            .says("? c2")
            // c2 is unknown, not zero-delivery: it may have delivered; it is listed under Unknown.
            .says("Zero delivery: none")
            .says("Effective deliveries: 1")
            // c1: 12k*3 + 3k*15 + 5k*0.3 = 36000 + 45000 + 1500 = 82500 micro-USD = $0.082500.
            .says("estimated $0.082500");

        // The JSON form parses and agrees.
        let json = sandbox.ok(
            "economics reconcile",
            &[
                "economics",
                "reconcile",
                "--round",
                "round-1",
                "--effective",
                "run-1:cand-1",
                "--json",
            ],
        );
        let value: Value = serde_json::from_str(json.out.trim()).expect("reconcile JSON");
        assert_eq!(value["round"], "round-1");
        assert_eq!(value["estimated_cost_micro"], 82_500);
        assert_eq!(value["unknown"].as_array().unwrap().len(), 1);
        assert_eq!(value["sessions"].as_array().unwrap().len(), 3);
        assert_eq!(value["zero_delivery"], serde_json::json!([]));
        assert_eq!(value["cost_per_effective_micro"], 82_500);

        // Void the unknown call: the hold is gone and org can dispatch again.
        sandbox
            .ok(
                "economics void",
                &[
                    "economics",
                    "void",
                    "--round",
                    "round-1",
                    "--target",
                    "c2",
                    "--reason",
                    "lost response",
                ],
            )
            .says("VOIDED");
        sandbox
            .ok(
                "economics reserve",
                &[
                    "economics",
                    "reserve",
                    "--round",
                    "round-1",
                    "--call",
                    "org-1",
                    "--run",
                    "run-2",
                    "--model",
                    "haiku",
                    "--session",
                    "org",
                    "--tokens",
                    "1000",
                ],
            )
            .says("RESERVED R-org-1");
        // Release the hold: nothing charged.
        sandbox
            .ok(
                "economics release",
                &[
                    "economics",
                    "release",
                    "--round",
                    "round-1",
                    "--target",
                    "org-1",
                    "--reason",
                    "cancelled",
                ],
            )
            .says("RELEASED");

        // Offline replay: an uncapped round only replays; events are deduped, unknown listed apart,
        // and nothing is written to the ledger.
        sandbox
            .ok(
                "economics round",
                &["economics", "round", "--id", "replay-1", "--uncapped"],
            )
            .says("Uncapped: replay-only");
        sandbox
            .ok(
                "economics reconcile",
                &[
                    "economics", "reconcile", "--round", "replay-1", "--offline", "--events",
                    r#"[{"event_id":"x1","call_id":"a","run":"r","candidate":"c","model":"sonnet","session":"rsi","usage":{"input":1000,"output":100}},
                        {"event_id":"x1","call_id":"a","run":"r","candidate":"c","model":"sonnet","session":"rsi","usage":{"input":1000,"output":100}},
                        {"event_id":"x2","call_id":"b","run":"r","candidate":"c","model":"sonnet","session":"rsi","usage":null}]"#,
                ],
            )
            .says("Round replay-1 — offline")
            .says("duplicate event(s)")
            .says("Unknown: 1 call(s)");
        let home_rounds = sandbox.home.engineer().join("rounds");
        assert!(
            !home_rounds.join("replay-1/calls.jsonl").exists(),
            "offline replay must not write a ledger"
        );
        // A replay-only round refuses to dispatch.
        sandbox
            .run(
                "economics reserve",
                &[
                    "economics",
                    "reserve",
                    "--round",
                    "replay-1",
                    "--call",
                    "z",
                    "--model",
                    "sonnet",
                    "--session",
                    "rsi",
                    "--tokens",
                    "10",
                ],
                &[],
            )
            .ends_with("economics reserve replay-only", EXIT_NOT_DONE)
            .says("REFUSED (replay_only)");
        // List shows both rounds.
        sandbox
            .ok("economics round", &["economics", "round", "--list"])
            .says("replay-1")
            .says("round-1");
    }

    #[test]
    fn the_economics_round_sample_example_replays_to_the_50_10_40_settlement() {
        let mut sandbox = Sandbox::new("gates-econ-sample-");
        sandbox.ok(
            "economics round",
            &[
                "economics",
                "round",
                "--id",
                "demo",
                "--tokens",
                "200000",
                "--cost",
                "4",
            ],
        );
        let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("examples/economics-round-sample.json");
        assert!(sample.is_file(), "{}", sample.display());
        let sample = sample.to_string_lossy().into_owned();
        sandbox
            .ok(
                "economics reconcile",
                &[
                    "economics",
                    "reconcile",
                    "--round",
                    "demo",
                    "--offline",
                    "--events",
                    &sample,
                    "--effective",
                    "rsi-run-1:cand-1",
                    "--effective",
                    "seller-run-1:cand-3",
                    "--effective",
                    "mainline:org-run-1",
                ],
            )
            .says("Round demo — offline")
            .says("Dedupe: 8 raw event(s) → 6 unique call(s), 1 duplicate event(s), 1 retr(y/ies)")
            .says("actual $0.200000")
            .says("estimated $0.258000")
            .says("Unknown: 1 call(s)")
            .says("? org-u1")
            .says("rsi    50%")
            .says("seller 10%")
            .says("org    40%")
            .says("Zero delivery: rsi-run-1:cand-2, mainline:org-run-2")
            .says("Effective deliveries: 3")
            .says("their cost $0.350000")
            .says("cost per effective delivery: $0.116666")
            .says("zero-delivery spend $0.108000");
        // The replay wrote nothing into the round.
        let dir = sandbox.home.engineer().join("rounds/demo");
        assert!(dir.join("budget.json").is_file());
        assert!(
            !dir.join("calls.jsonl").exists(),
            "offline replay writes no ledger"
        );
    }

    #[test]
    fn a_changed_metadata_or_missing_sealed_record_is_altered_and_names_the_file() {
        let mut sandbox = Sandbox::new("gates-altered-");
        let task = sandbox.new_task("Check item", &[]);
        sandbox
            .ok(
                "dod add",
                &[
                    "dod",
                    "add",
                    "app exists",
                    "--check",
                    "test -f app.txt",
                    "--task",
                    &task.id,
                ],
            )
            .says("D1");
        sandbox.ok(
            "checkpoint",
            &["checkpoint", "-m", "ready", "--task", &task.id],
        );
        let checked = sandbox.run(
            "dod check",
            &["dod", "check", "--json", "--task", &task.id],
            &[],
        );
        assert_eq!(checked.code, 0, "{}", checked.out);
        let payload: Value = serde_json::from_str(&checked.out).unwrap();
        let id = payload["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "D1")
            .and_then(|item| item["evidence"].as_str())
            .unwrap()
            .to_string();
        let directory = evidence::locate(&sandbox.project(), &id).unwrap();

        // meta.json is no longer JSON: shown as altered, exit 2, the file named.
        let original = fs::read(directory.join("meta.json")).unwrap();
        let original_log = fs::read(directory.join("output.log")).unwrap();
        fs::write(directory.join("meta.json"), "{broken").unwrap();
        let shown = sandbox.run("evidence show", &["evidence", "show", &id], &[]);
        shown
            .ends_with("evidence show", EXIT_NOT_DONE)
            .says("ALTERED since it was recorded")
            .says("meta.json was changed")
            .says("meta.json cannot be read");
        sandbox
            .run(
                "dod check",
                &["dod", "check", "--no-run", "--task", &task.id],
                &[],
            )
            .ends_with("dod check", EXIT_NOT_DONE)
            .says("meta.json cannot be read");
        sandbox
            .run(
                "dod check",
                &["dod", "check", "--no-run", "--task", &task.id],
                &[],
            )
            .says("meta.json was changed");
        let as_json = sandbox.run("evidence show", &["evidence", "show", &id, "--json"], &[]);
        as_json
            .ends_with("evidence show --json", EXIT_NOT_DONE)
            .says("\"state\": \"altered\"");

        // The directory is gone while the chain still holds its digests.
        fs::remove_dir_all(&directory).unwrap();
        sandbox
            .run("evidence show", &["evidence", "show", &id], &[])
            .ends_with("evidence show", EXIT_NOT_DONE)
            .says("seals.jsonl holds digests");
        sandbox
            .run(
                "dod check",
                &["dod", "check", "--no-run", "--task", &task.id],
                &[],
            )
            .ends_with("dod check", EXIT_NOT_DONE)
            .says("holds digests for 2 file(s), and the record is gone or unreadable");

        // Restored, it verifies again.
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("meta.json"), &original).unwrap();
        fs::write(directory.join("output.log"), &original_log).unwrap();
        sandbox
            .ok("evidence show", &["evidence", "show", &id])
            .says("unchanged since it was recorded");
    }

    #[test]
    fn a_legacy_record_without_a_seal_line_is_unverified_not_altered() {
        let mut sandbox = Sandbox::new("gates-legacy-");
        sandbox.ok("prove", &["prove", "--", "true"]);
        let id = evidence::entries(&sandbox.project(), 0, "").last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let directory = evidence::locate(&sandbox.project(), &id).unwrap();
        let mut meta: Value =
            serde_json::from_str(&fs::read_to_string(directory.join("meta.json")).unwrap())
                .unwrap();
        meta.as_object_mut().unwrap().remove("sealed");
        fs::write(
            directory.join("meta.json"),
            serde_json::to_string_pretty(&meta).unwrap(),
        )
        .unwrap();
        let seals = paths::evidence_dir(&sandbox.project().id()).join("seals.jsonl");
        let kept: Vec<String> = fs::read_to_string(&seals)
            .unwrap()
            .lines()
            .filter(|line| !line.contains(&id))
            .map(|line| format!("{line}\n"))
            .collect();
        fs::write(&seals, kept.join("")).unwrap();
        let shown = sandbox.ok("evidence show", &["evidence", "show", &id]);
        assert!(!shown.out.contains("ALTERED"), "{}", shown.out);
        shown.says("not verified: recorded before harness kept digests");
    }

    #[test]
    fn evidence_mirror_redacts_queues_and_verifies_a_local_copy() {
        let mut sandbox = Sandbox::new("gates-mirror-");
        sandbox.ok(
            "prove",
            &[
                "prove",
                "--label",
                "secret",
                "--",
                "echo",
                "token=sk-abcdefghijklmnop1234 phone=13800000000",
            ],
        );
        let id = evidence::entries(&sandbox.project(), 0, "").last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let mirror = TempDir::new("gates-mirror-dir-").unwrap();
        let target = format!("dir:{}", mirror.path().display());
        sandbox
            .ok(
                "evidence mirror",
                &["evidence", "mirror", &id, "--to", &target],
            )
            .says("mirrored");
        let copy = mirror.path().join("demo").join("2026-12-18").join(&id);
        let log = fs::read_to_string(copy.join("output.log")).unwrap();
        assert!(!log.contains("sk-abcdefghijklmnop1234"), "{log}");
        assert!(!log.contains("13800000000"), "{log}");
        assert!(log.contains("[redacted:api-key]"), "{log}");
        let manifest: Value =
            serde_json::from_str(&fs::read_to_string(copy.join("MIRROR.json")).unwrap()).unwrap();
        assert!(manifest["redacted"]
            .as_array()
            .unwrap()
            .contains(&Value::String("output.log".into())));
        assert!(!manifest["seal"].as_str().unwrap().is_empty());
        sandbox
            .ok(
                "evidence mirror",
                &["evidence", "mirror", "--verify", "--to", &target],
            )
            .says("1 mirrored record(s) checked; 0 problem(s)");
        fs::write(copy.join("output.log"), "rewritten\n").unwrap();
        sandbox
            .run(
                "evidence mirror",
                &["evidence", "mirror", "--verify", "--to", &target],
                &[],
            )
            .ends_with("evidence mirror --verify", EXIT_NOT_DONE)
            .says("output.log was changed");

        // A failing target queues the record; the local one is untouched; flush sends it later.
        let local = fs::read_to_string(
            evidence::locate(&sandbox.project(), &id)
                .unwrap()
                .join("output.log"),
        )
        .unwrap();
        sandbox
            .run(
                "evidence mirror",
                &["evidence", "mirror", &id, "--to", "false"],
                &[],
            )
            .ends_with("evidence mirror", EXIT_NOT_DONE)
            .says("queued; the local record is untouched");
        assert_eq!(
            fs::read_to_string(
                evidence::locate(&sandbox.project(), &id)
                    .unwrap()
                    .join("output.log")
            )
            .unwrap(),
            local
        );
        sandbox
            .ok("evidence show", &["evidence", "show", &id])
            .says("unchanged since it was recorded");
        let later = TempDir::new("gates-mirror-later-").unwrap();
        let later_target = format!("dir:{}", later.path().display());
        sandbox
            .ok(
                "evidence mirror",
                &["evidence", "mirror", "--flush", "--to", &later_target],
            )
            .says("mirrored 1 queued record(s); 0 still pending");
        sandbox
            .ok(
                "evidence mirror",
                &["evidence", "mirror", "--verify", "--to", &later_target],
            )
            .says("1 mirrored record(s) checked; 0 problem(s)");
    }
}
