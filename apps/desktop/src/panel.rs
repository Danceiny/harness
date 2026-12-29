//! Private, line-delimited pipe between Orca's worker and this executable.
//! No Tauri runtime, window, command lines from the panel, or background phone listener.
use super::*;
use std::io::{self, BufRead, Read, Write};

#[derive(serde::Deserialize)]
#[serde(tag = "command", content = "args", rename_all = "snake_case")]
enum Command {
    Board {},
    Impact {
        days: u32,
        usage: bool,
    },
    Handoff {
        id: String,
    },
    Evidence {
        id: String,
        root: String,
    },
    CheckMerge {
        id: String,
        revision: String,
        number: u32,
    },
    ContinueTask {
        id: String,
        revision: String,
    },
    Accept {
        step: harness::Step,
    },
    SetupApprovals {},
    Decide {
        id: String,
        digest: String,
        approve: bool,
        target: String,
    },
    Team {
        input: Value,
    },
    OrcaChats {
        id: String,
    },
    OrcaRead {
        id: String,
        session: String,
        tree: String,
    },
    OrcaSend {
        id: String,
        session: String,
        tree: String,
        text: String,
        direct: Option<bool>,
    },
    TakeTaskLink {},
    Phones {},
    PhonePair {},
    PhoneStop {},
    PhoneRemove {
        id: String,
    },
}

impl Command {
    fn writes(&self) -> bool {
        match self {
            Self::Team { input } => !team_read(input),
            Self::Accept { .. }
            | Self::ContinueTask { .. }
            | Self::Decide { .. }
            | Self::SetupApprovals {}
            | Self::OrcaSend { .. }
            | Self::PhonePair {}
            | Self::PhoneStop {}
            | Self::PhoneRemove { .. } => true,
            _ => false,
        }
    }
}

struct Panel {
    desk: Desk,
    phones: Phones,
}

impl Panel {
    fn new() -> Self {
        // A phone read must never replace the set of tasks the panel actually saw.
        let phone = Desk::default();
        Self {
            desk: Desk::default(),
            phones: Phones::new(
                move |ask, with| phone_answer(&phone, || read_board(&phone, |_| {}), ask, with),
                || {},
            ),
        }
    }

    fn invoke(&self, command: Command) -> Result<Value, Value> {
        use Command::*;
        let desk = &self.desk;
        let result = match command {
            Board {} => {
                let reading = read_board(desk, |_| {});
                if let Some(home) = reading.home() {
                    self.phones.inspect(home);
                }
                Ok(json!(reading))
            }
            Impact { days, usage } => impact(days, usage),
            Handoff { id } => handoff_shown(desk, &id),
            Evidence { id, root } => evidence_shown(desk, &id, &root),
            CheckMerge {
                id,
                revision,
                number,
            } => Ok(json!(lookup_shown(desk, &id, &revision, number))),
            ContinueTask { id, revision } => continue_shown(desk, &id, &revision),
            Accept { step } => accept_shown(desk, step),
            SetupApprovals {} => {
                team_action(desk, &json!({"action":"enable"})).map(|_| Value::Null)
            }
            Decide {
                id,
                digest,
                approve,
                target,
            } => decide_shown(desk, harness::DESKTOP, &id, &digest, approve, &target)
                .map(|_| Value::Null),
            Team { input } => team_action(desk, &input),
            OrcaChats { id } => return Ok(orca::list(&on_board(desk, &id, false)?)?),
            OrcaRead { id, session, tree } => {
                on_board(desk, &id, false)?;
                return Ok(orca::read(&session, &tree)?);
            }
            OrcaSend {
                id,
                session,
                tree,
                text,
                direct,
            } => {
                send_shown(desk, &id, &session, &tree, &text, direct)?;
                Ok(Value::Null)
            }
            TakeTaskLink {} => Ok(Value::Null),
            Command::Phones {} => Ok(self.phones.show()),
            PhonePair {} => self.phones.pair().map(|_| self.phones.show()),
            PhoneStop {} => {
                self.phones.stop_pairing();
                Ok(self.phones.show())
            }
            PhoneRemove { id } => self.phones.remove(&id).map(|_| self.phones.show()),
        };
        result.map_err(|e| json!(e))
    }
}

#[derive(Default)]
struct Calls {
    last_id: Option<u64>,
    readers: usize,
    writing: bool,
}

impl Calls {
    // Reserve before dispatch. A long acceptance can coexist with reads but cannot be
    // re-enqueued, and a saturated reader pool leaves one slot for an explicit action.
    fn reserve(&mut self, id: u64, write: bool) -> Result<(), Problem> {
        if self.last_id.is_some_and(|prev| id <= prev) {
            return Err(harness::failed("Duplicate or out-of-order request"));
        }
        self.last_id = Some(id);
        if write {
            if self.writing {
                return Err(harness::failed("Another action is still running."));
            }
            self.writing = true;
        } else if self.readers < 8 {
            self.readers += 1;
        } else {
            return Err(harness::failed("Too many pending reads."));
        }
        Ok(())
    }
    fn release(&mut self, write: bool) {
        if write {
            self.writing = false;
        } else {
            self.readers -= 1;
        }
    }
}

pub(super) fn serve() -> io::Result<()> {
    run(io::stdin().lock(), io::stdout())
}

fn run(mut input: impl BufRead, output: impl Write + Send) -> io::Result<()> {
    let output = Mutex::new(output);
    let send = |response: Value| -> io::Result<()> {
        let mut line = serde_json::to_vec(&response)?;
        line.push(b'\n');
        let mut out = output.lock().unwrap();
        out.write_all(&line)?;
        out.flush()
    };
    send(json!({"protocol":"harness.orca/v1"}))?;
    let panel = Panel::new();
    let calls = Mutex::new(Calls::default());
    let mut line = Vec::new();
    // Drain already accepted calls on EOF. There is no unattended process or retry loop.
    std::thread::scope(|scope| loop {
        const LIMIT: u64 = 256 * 1024;
        line.clear();
        if Read::by_ref(&mut input)
            .take(LIMIT + 1)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        if line.len() as u64 > LIMIT {
            return send(
                json!({"id":null,"ok":false,"error":harness::failed("Request too large")}),
            );
        }
        let request: Value = serde_json::from_slice(&line).unwrap_or_default();
        let id = request["id"].as_u64();
        let command = request["args"]
            .is_object()
            .then(|| serde_json::from_value::<Command>(request).ok())
            .flatten();
        let (Some(id), Some(command)) = (id, command) else {
            send(json!({"id":id,"ok":false,"error":harness::failed("Invalid panel request")}))?;
            continue;
        };
        let write = command.writes();
        let reserved = calls.lock().unwrap().reserve(id, write);
        if let Err(e) = reserved {
            send(json!({"id":id,"ok":false,"error":e}))?;
            continue;
        }
        let (panel, calls) = (&panel, &calls);
        scope.spawn(move || {
            let response = match panel.invoke(command) {
                Ok(value) => json!({"id":id,"ok":true,"value":value}),
                Err(error) => json!({"id":id,"ok":false,"error":error}),
            };
            // Serialize the acknowledgement with freeing its slot so a follow-up write
            // can start when the worker sees it, even under output backpressure.
            let mut active = calls.lock().unwrap();
            active.release(write);
            let _ = send(response);
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(panel: &Panel, command: &str, args: Value) -> Result<Value, Value> {
        let request = json!({"id":1,"command":command,"args":args});
        panel.invoke(serde_json::from_value(request).unwrap())
    }

    #[test]
    fn pipe_handshakes_once_and_drains_each_line_on_eof() {
        let input = br#"{"id":1,"command":"take_task_link","args":{}}
{"id":2,"command":"phones","args":{}}
{"id":3,"command":"unknown","args":{}}
{"id":4,"command":"phone_pair","args":[]}
{"id":2,"command":"phone_stop","args":{}}
"#;
        let mut output = Vec::new();
        run(&input[..], &mut output).unwrap();
        let mut lines = output
            .as_slice()
            .lines()
            .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
        assert_eq!(lines.next(), Some(json!({"protocol":"harness.orca/v1"})));
        let replies: Vec<_> = lines.collect();
        assert_eq!(replies.len(), 5);
        assert!(replies.contains(&json!({"id":1,"ok":true,"value":null})));
        assert!(replies
            .iter()
            .any(|r| r["id"] == 2 && r["value"]["phones"] == json!([])));
        for id in [2, 3, 4] {
            assert!(replies
                .iter()
                .any(|r| r["id"] == id && r["ok"] == false && r["error"]["text"].is_string()));
        }
    }

    #[test]
    fn panel_protocol_only_dispatches_named_commands() {
        let panel = Panel::new();
        assert_eq!(invoke(&panel, "take_task_link", json!({})), Ok(Value::Null));
        assert_eq!(
            invoke(&panel, "phones", json!({})).unwrap()["pairing"],
            Value::Null
        );
        for request in [
            json!({"command":"shell","args":{}}),
            json!({"command":"accept","args":{"root":"/"}}),
            json!({"command":"decide","args":{"id":"R-1","approve":true}}),
        ] {
            assert!(serde_json::from_value::<Command>(request).is_err());
        }
    }

    #[test]
    fn panel_requires_visible_tasks_and_the_shown_request() {
        let panel = Panel::new();
        let board = json!({
            "open":[{"id":"T-1","root":"/project"}],
            "closed":[{"id":"T-2","root":"/other"}],
            "requests":[{"id":"R-1","digest":"current"}]
        });
        let mut shown = panel.desk.lock();
        shown.board = board.clone();
        shown.recent = Some((
            Instant::now(),
            Reading {
                board: Some(board),
                problem: None,
            },
        ));
        drop(shown);
        assert_eq!(on_board(&panel.desk, "T-1", true).unwrap(), "/project");
        assert_eq!(on_board(&panel.desk, "T-2", false).unwrap(), "/other");
        assert_eq!(
            invoke(&panel, "orca_chats", json!({"id":"T-3"})),
            Err(json!("stale"))
        );
        for (name, args, text) in [
            (
                "accept",
                json!({"step":{"id":"T-2","action":"check"}}),
                "Task changed",
            ),
            (
                "continue_task",
                json!({"id":"T-1","revision":"old"}),
                "Task changed",
            ),
            ("handoff", json!({"id":"T-3"}), "stale"),
            (
                "team",
                json!({"input":{"action":"compact","task":"T-3"}}),
                "stale",
            ),
            (
                "evidence",
                json!({"id":"E-1","root":"/project/subdir"}),
                "not the folder",
            ),
            (
                "decide",
                json!({"id":"R-1","digest":"old","target":"","approve":false}),
                "Request changed",
            ),
            (
                "decide",
                json!({"id":"R-2","digest":"current","target":"","approve":false}),
                "Request changed",
            ),
        ] {
            let error = invoke(&panel, name, args).unwrap_err();
            assert!(
                error["text"].as_str().unwrap().contains(text),
                "{name}: {error}"
            );
        }
        panel.desk.lock().recent = None;
        assert!(on_board(&panel.desk, "T-1", false).is_err());
    }

    #[test]
    fn independent_windows_cannot_start_the_same_job_together() {
        let home = std::env::temp_dir().join(format!("harness-panel-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let first = exclusive(&home, "desktop-action.lock").unwrap();
        assert!(exclusive(&home, "desktop-action.lock").is_err());
        // A concurrent spawn can still hold a duplicate between fork and exec.
        #[cfg(unix)]
        let _inherited = first._file.try_clone().unwrap();
        drop(first);
        assert!(exclusive(&home, "desktop-action.lock").is_ok());
        std::fs::remove_file(home.join("desktop-action.lock")).unwrap();
        std::fs::remove_dir(home).unwrap();
    }

    #[test]
    fn long_actions_allow_bounded_reads_without_replaying_writes() {
        let mut calls = Calls::default();
        calls.reserve(1, true).unwrap();
        for i in 2..=9 {
            calls.reserve(i, false).unwrap();
        }
        assert!(calls.reserve(10, false).is_err());
        assert!(calls.reserve(11, true).is_err());
        calls.release(true);
        assert!(calls.reserve(1, true).is_err());
        assert!(calls.reserve(11, true).is_err());
        calls.reserve(12, true).unwrap();
        calls.release(false);
        calls.reserve(13, false).unwrap();
    }
}
