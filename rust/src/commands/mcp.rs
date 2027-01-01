//! `harness mcp serve`: what this engineer knows, for an agent tool that speaks MCP and has no hook to hand it
//! over. Newline-delimited JSON-RPC on stdin and stdout. It reads the brief and the memory, and adds candidates
//! ([`crate::candidates`]); it confirms nothing, approves nothing and changes no setting.
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

use crate::candidates::{self, Proposed};
use crate::cli::Args;
use crate::commands::EXIT_OK;
use crate::memory::{self, EVERYWHERE};
use crate::paths::{self, Project};
use crate::util::{self, Result};

/// The protocol versions answered in kind; a client that asks for another is offered the first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const FOUND: usize = 8;

fn tools() -> Value {
    let directory = json!({"type": "string", "description": "The project's directory (absolute). Default: where the server was started."});
    json!([
        {
            "name": "harness_brief",
            "description": "Call this first in a session: who you are working as, the task in hand, what waits, and what to remember.",
            "inputSchema": {"type": "object", "properties": {"directory": directory}},
        },
        {
            "name": "harness_search",
            "description": "Search what was remembered and the lessons learned before.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "directory": directory}, "required": ["query"]},
        },
        {
            "name": "harness_remember",
            "description": "Note a preference or correction of the human's (kind memory), or a mistake and how to avoid it (kind lesson). One sentence. It is kept unconfirmed until the human agrees.",
            "inputSchema": {
                "type": "object",
                "properties": {"text": {"type": "string"}, "kind": {"type": "string", "enum": ["memory", "lesson"]}, "directory": directory},
                "required": ["text"],
            },
        },
    ])
}

/// What one tool call says.
fn call(name: &str, arguments: &Value) -> std::result::Result<String, String> {
    let text = |key: &str| arguments[key].as_str().unwrap_or("").trim().to_string();
    let directory = match text("directory") {
        given if given.is_empty() => std::env::current_dir().map_err(|error| error.to_string())?,
        given => PathBuf::from(given),
    };
    if !directory.is_dir() {
        return Err(format!("no directory {}", directory.display()));
    }
    let project = paths::find_project(Some(&directory));
    paths::settled(&directory)
        .and_then(|()| project.as_ref().map_or(Ok(()), Project::settled))
        .map_err(|error| error.message)?;
    let project = project.map(|project| project.id());
    match name {
        "harness_brief" => {
            // A process of its own: the brief reads where it is run.
            let binary = std::env::current_exe().map_err(|error| error.to_string())?;
            let (code, out, err) = util::capture(
                &[binary.to_string_lossy().into_owned(), "brief".into()],
                &directory,
                Duration::from_secs(60),
                &[],
            );
            if code == 0 {
                Ok(out)
            } else {
                Err(err)
            }
        }
        "harness_search" => {
            let query = text("query").to_lowercase();
            if query.is_empty() {
                return Err("a search needs a query".into());
            }
            let words: Vec<&str> = query.split_whitespace().collect();
            let scope = project.as_deref();
            let mut found: Vec<String> = memory::search(&query, scope)
                .into_iter()
                .take(FOUND)
                .map(|m| format!("memory {}: {}", m.name, util::one_line(&m.text, 300)))
                .collect();
            found.extend(
                memory::lessons(scope, false)
                    .into_iter()
                    .filter(|lesson| {
                        words
                            .iter()
                            .any(|word| lesson.text.to_lowercase().contains(word))
                    })
                    .take(FOUND)
                    .map(|lesson| format!("lesson {}: {}", lesson.id, lesson.text)),
            );
            Ok(if found.is_empty() {
                "Nothing matches.".into()
            } else {
                found.join("\n")
            })
        }
        "harness_remember" => {
            let kind = match text("kind").as_str() {
                "" | "memory" => "memory",
                "lesson" => "lesson",
                _ => return Err("kind is memory or lesson".into()),
            };
            let said = text("text");
            if said.is_empty() {
                return Err("nothing to remember".into());
            }
            let project = project.unwrap_or_else(|| EVERYWHERE.to_string());
            match candidates::propose(kind, &said, &said, &project, candidates::FROM_MCP)
                .map_err(|error| error.message)?
            {
                Proposed::New(id) => Ok(format!("Noted as {id}, unconfirmed.")),
                Proposed::Known => Ok("Already noted.".into()),
                Proposed::Off => {
                    Err("not noted: local candidates are disabled by the engineer settings".into())
                }
                Proposed::Refused => {
                    Err("not noted: too long, or it looks like a secret or personal data".into())
                }
            }
        }
        _ => Err(format!("no tool {name}")),
    }
}

/// The answer to one message; `None` to a notification.
fn answer(line: &str) -> Option<Value> {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "not JSON"}}),
        );
    };
    let id = message.get("id").filter(|id| !id.is_null())?.clone();
    let params = &message["params"];
    let outcome: std::result::Result<Value, (i64, String)> = match message["method"]
        .as_str()
        .unwrap_or("")
    {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or("");
            let version = if VERSIONS.contains(&asked) {
                asked
            } else {
                VERSIONS[0]
            };
            Ok(
                json!({"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": {"name": "harness", "version": env!("CARGO_PKG_VERSION")}}),
            )
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let (text, failed) = match call(name, &params["arguments"]) {
                Ok(text) => (text, false),
                Err(text) => (text, true),
            };
            crate::telemetry::record(
                "mcp",
                if failed {
                    "request_error"
                } else {
                    "request_ok"
                },
                1,
            );
            Ok(json!({"content": [{"type": "text", "text": text}], "isError": failed}))
        }
        method => Err((-32601, format!("no method {method}"))),
    };
    Some(match outcome {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    })
}

fn cmd_mcp_serve(_: &Args) -> Result<i32> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = answer(&line) {
            if writeln!(out, "{reply}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    }
    Ok(EXIT_OK)
}

/// `harness mcp relay [--service NAME] -- <command> [args]`: record a launch receipt and exec the
/// server with stdio untouched, so harness can reclaim it if orphaned (#637).
fn cmd_mcp_relay(args: &Args) -> Result<i32> {
    crate::mcp_instances::cmd_relay(args)
}

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "mcp serve" => cmd_mcp_serve,
        "mcp relay" => cmd_mcp_relay,
        _ => return None,
    };
    Some(run(args))
}
