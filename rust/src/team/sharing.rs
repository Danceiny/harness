//! Size the redacted sharing copy only. Local exports and the wire limit stay unchanged.
use super::*;

fn size(value: &impl Serialize) -> Result<usize> {
    Ok(serde_json::to_vec(value).map_err(failed)?.len())
}

fn count(v: &Value) -> usize {
    v["pending_decisions"].as_array().map_or(0, Vec::len)
}

fn important(v: &Value) -> bool {
    !v["blocked"].is_null()
        || count(v) > 0
        || v["overdue"] == true
        || matches!(v["priority"].as_str(), Some("P0" | "P1"))
}

fn shorten(v: &mut Value) {
    match v {
        Value::String(s) if s.len() > 256 => {
            let mut end = 253;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
            s.push('…');
        }
        Value::Array(a) => a.iter_mut().for_each(shorten),
        Value::Object(o) => {
            for (k, val) in o {
                if !matches!(k.as_str(), "id" | "state" | "deadline" | "by" | "priority") {
                    shorten(val)
                }
            }
        }
        _ => (),
    }
}

pub(super) fn fit(mut body: Value, budget: usize) -> Result<Value> {
    if size(&body)? <= budget {
        return Ok(body);
    }
    let Value::Array(mut items) = body["items"].take() else {
        bail!("team: expected a task list in progress summary")
    };
    items.sort_by_cached_key(|v| (!important(v), text_of(v, "priority"), text_of(v, "id")));
    let focus = items.partition_point(important);
    for task in &mut items[focus..] {
        *task = json!({"id":task["id"],"title":task["title"],"state":task["state"]});
    }
    body["compact"] = json!({"tasks":0,"decisions":0});
    body["items"] = Value::Array(items);
    if size(&body)? <= budget {
        return Ok(body);
    }
    let items = body["items"].as_array_mut().unwrap();
    for v in &mut items[..focus] {
        v["evidence"] = json!([]);
        shorten(&mut v["goal"]);
    }
    shorten(&mut body["pending_decisions"]);
    // Remove whole records, accounting for commas and the changing count widths.
    for (key, keep) in [("items", focus), ("items", 0), ("pending_decisions", 0)] {
        if key == "items" && keep == 0 {
            shorten(&mut body["items"]);
        }
        let mut bytes = size(&body)?;
        while bytes > budget && body[key].as_array().is_some_and(|a| a.len() > keep) {
            let a = body[key].as_array_mut().unwrap();
            let removed = a.pop().unwrap();
            bytes -= size(&removed)? + usize::from(!a.is_empty());
            let meta = &mut body["compact"];
            bytes -= size(meta)?;
            let tasks = usize::from(key == "items");
            meta["tasks"] = json!(meta["tasks"].as_u64().unwrap() + tasks as u64);
            meta["decisions"] = json!(
                meta["decisions"].as_u64().unwrap()
                    + if tasks == 1 {
                        count(&removed) as u64
                    } else {
                        1
                    }
            );
            bytes += size(meta)?;
        }
        if bytes <= budget {
            return Ok(body);
        }
    }
    bail!("team: even the minimum progress summary exceeds the message limit")
}

fn prepare(state: &State, members: &[Member], body: Value) -> Result<Value> {
    // Reserve the widest possible order; queue_until verifies the actual signed
    // body again. The four bytes of JSON null are replaced by the sharing copy.
    let mut budget = limit_of("summary");
    for m in members {
        let mut e = Envelope::new(&state.team, &state.name, &m.name, "summary", Value::Null)?;
        e.order = u64::MAX;
        budget = budget.min(limit_of("summary").saturating_sub(size(&e)? - 4));
    }
    let body = fit(body, budget)?;
    screened(&body)?;
    Ok(body)
}

#[derive(Default, Serialize, Deserialize)]
struct Retry {
    // Public identity, not just display name: a rejoined member is a new recipient.
    pending: BTreeMap<String, String>,
    started: i64,
    previous_order: u64,
    total: usize,
    after: i64,
    delay: i64,
}

fn path(home: &Path) -> PathBuf {
    file(home, "summary-retry.json")
}

pub fn status(home: &Path) -> Result<Value> {
    let r: Retry = load(&path(home))?;
    Ok(json!({"pending":r.pending.len(),"total":r.total}))
}

pub(super) fn cancel(home: &Path) -> Result<()> {
    save(&path(home), &Retry::default())
}

pub(super) fn due(home: &Path, members: usize) -> Result<bool> {
    let r: Retry = load(&path(home))?;
    if !r.pending.is_empty() {
        return Ok(now() >= r.after || now() >= r.started + SUMMARY_EVERY);
    }
    let last: i64 = load(&file(home, "published.json"))?;
    let told: usize = load(&file(home, "published-to.json"))?;
    Ok(last < now() - SUMMARY_EVERY || members > told)
}

pub(super) fn send(home: &Path, state: &State, body: Value, first: bool) -> Result<()> {
    distribute(home, state, body, first, |m, v| {
        queue_until(home, &m.name, "summary", v.clone(), 0).map(|_| ())
    })
}

fn distribute(
    home: &Path,
    state: &State,
    body: Value,
    first: bool,
    mut enqueue: impl FnMut(&Member, &Value) -> Result<()>,
) -> Result<()> {
    let mut r: Retry = load(&path(home))?;
    let mut members = others(home)?;
    let total = members.len();
    // A failed recipient must not prevent the next regular update for everyone.
    if !first && !r.pending.is_empty() && now() < r.started + SUMMARY_EVERY {
        members.retain(|m| r.pending.get(&m.name) == Some(&m.sign));
        // A crash can leave an outbox write ahead of the retry journal.
        for out in node::outgoing(home)
            .into_iter()
            .filter(|o| o.kind == "summary")
        {
            if let Ok(e) = out.signed.peek::<Envelope>() {
                if e.order > r.previous_order {
                    members.retain(|m| m.name != out.to || m.sign != out.recipient);
                }
            }
        }
    } else {
        r = Retry {
            total,
            started: now(),
            previous_order: load(&file(home, "summary-order.json"))?,
            ..Default::default()
        };
    }
    let body = prepare(state, &members, body)?;
    r.pending = members
        .iter()
        .map(|m| (m.name.clone(), m.sign.clone()))
        .collect();
    r.delay = (r.delay * 2).clamp(10, 300);
    r.after = now() + r.delay;
    let mut error = None;
    save(&path(home), &r)?;
    for m in &members {
        match enqueue(m, &body) {
            Ok(()) => {
                r.pending.remove(&m.name);
                save(&path(home), &r)?;
            }
            Err(e) => error = Some(e),
        }
    }
    if let Some(e) = error {
        if r.pending.len() == members.len() {
            if first {
                cancel(home)?;
            }
            return Err(e);
        }
        return Ok(());
    }
    save(&file(home, "published-to.json"), &total.min(r.total))?;
    save(&file(home, "published.json"), &now())?;
    cancel(home)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::seal::Keys;
    use crate::team::tests::{member, scratch, summary_of};
    use crate::testutil::Env;

    /// With the environment held: another test may pin the clock that these read twice.
    fn team(n: usize) -> (Env, PathBuf, State, Roster) {
        let env = Env::none();
        let home = scratch(&format!("progress-{}", util::random_hex(6).unwrap()));
        let keys = Keys::new().unwrap();
        let state = State {
            team: "test".into(),
            name: "owner".into(),
            owner: keys.sign_public.clone(),
            keys,
            ..Default::default()
        };
        save(&State::path(&home), &state).unwrap();
        let mut members = vec![member("owner", &state.keys)];
        for i in 1..=n {
            members.push(member(&format!("person{i}"), &Keys::new().unwrap()));
        }
        let roster = Roster {
            team: state.team.clone(),
            version: 1,
            expires: now() + DAY,
            owner: state.name.clone(),
            members,
            exchange: String::new(),
        };
        take_roster(&home, &state, &roster.signed(&state.keys).unwrap()).unwrap();
        (env, home, state, roster)
    }

    #[test]
    fn wire_boundary_is_measured_after_json_escaping() {
        let (_env, home, state, roster) = team(1);
        let mut e = Envelope::new("test", "owner", "person1", "summary", Value::Null).unwrap();
        e.order = u64::MAX;
        let budget = limit_of("summary") - (size(&e).unwrap() - 4);
        for bytes in [65535, 65536, 65537, 108230] {
            let mut v = summary_of("owner");
            v["items"] = json!([{"id":"x","title":"旅行🚀\"\n","goal":"","state":"active"}]);
            v["items"][0]["goal"] = json!("x".repeat(bytes + budget - 65536 - size(&v).unwrap()));
            e.body = v.clone();
            assert_eq!(size(&e).unwrap(), bytes);
            e.body = prepare(&state, &roster.members[1..], v.clone()).unwrap();
            assert_eq!(v == e.body, bytes <= 65536);
            let signed = e.signed(&state.keys).unwrap();
            let opened = Envelope::open(&signed, &roster, "person1").unwrap();
            take_summary(&home, &roster.members[0], &opened.body).unwrap();
            assert_eq!(opened.body["items"][0]["title"], "旅行🚀\"\n");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn keeps_focus_and_counts_omissions() {
        let mut v = summary_of("owner");
        v["items"] = json!([{"id":"ordinary","title":"x".repeat(400),"priority":"P4"},{"id":"urgent","priority":"P0","goal":"中文".repeat(5000),"pending_decisions":[{"id":"a"}]}]);
        v["pending_decisions"] = json!([{"id":"b"}]);
        let reduced = fit(v.clone(), 650).unwrap();
        assert_eq!(reduced["items"][0]["id"], "urgent");
        assert!(reduced["items"][0]["goal"].as_str().unwrap().ends_with('…'));
        assert_eq!(reduced["compact"], json!({"tasks":1,"decisions":0}));
        assert!(size(&reduced).unwrap() <= 650);
        assert!(fit(v, 1).is_err());
    }

    #[test]
    fn only_failed_recipient_retries_with_current_data() {
        let (_env, home, state, _) = team(10);
        let mut v = summary_of("owner");
        v["items"] = json!([{"id":"now-done"}]);
        let mut attempts = 0;
        distribute(&home, &state, v, true, |m, b| {
            attempts += 1;
            if m.name == "person6" {
                bail!("injected write failure")
            }
            queue_until(&home, &m.name, "summary", b.clone(), 0).map(|_| ())
        })
        .unwrap();
        assert_eq!(attempts, 10);
        assert_eq!(status(&home).unwrap()["pending"], 1);
        assert!(!file(&home, "published.json").exists());
        let previous = node::outgoing(&home);
        assert_eq!(previous.len(), 9);
        let mut fresh = summary_of("owner");
        fresh["items"] = json!([]);
        send(&home, &State::load(&home).unwrap(), fresh, false).unwrap();
        let out = node::outgoing(&home);
        assert_eq!(out.len(), 10);
        assert!(previous
            .iter()
            .all(|old| out.iter().any(|o| o.id == old.id)));
        let retry: Envelope = out
            .iter()
            .find(|o| o.to == "person6")
            .unwrap()
            .signed
            .peek()
            .unwrap();
        assert_eq!(retry.body["items"], json!([]));
        assert_eq!(status(&home).unwrap()["pending"], 0);
        assert!(!due(&home, 10).unwrap());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn retry_checks_identity_and_does_not_starve_the_next_round() {
        let (_env, home, state, roster) = team(2);
        let mut r = Retry {
            total: 2,
            started: now(),
            previous_order: 0,
            ..Default::default()
        };
        r.pending.insert("person1".into(), "former member".into());
        r.pending
            .insert("person2".into(), roster.members[2].sign.clone());
        queue_until(&home, "person2", "summary", summary_of("owner"), 0).unwrap();
        save(&path(&home), &r).unwrap();
        distribute(&home, &state, summary_of("owner"), false, |_, _| {
            panic!("already queued or replaced")
        })
        .unwrap();
        r.started -= SUMMARY_EVERY;
        save(&path(&home), &r).unwrap();
        let mut sent = 0;
        distribute(&home, &state, summary_of("owner"), false, |_, _| {
            sent += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(sent, 2);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn failures_do_not_advance_success_or_survive_stop() {
        let (_env, home, state, _) = team(1);
        save(&file(&home, "published.json"), &1i64).unwrap();
        for first in [true, false] {
            assert!(
                distribute(&home, &state, summary_of("owner"), first, |_, _| bail!(
                    "offline"
                ))
                .is_err()
            );
            assert_eq!(load::<i64>(&file(&home, "published.json")).unwrap(), 1);
            assert_eq!(status(&home).unwrap()["pending"], usize::from(!first));
        }
        publish(&home, false).unwrap();
        assert_eq!(status(&home).unwrap()["pending"], 0);
        std::fs::remove_dir_all(home).unwrap();
    }
}
