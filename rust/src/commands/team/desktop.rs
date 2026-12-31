//! Structured desktop operations. The desktop relays one human decision per write.
//! No command line or executable path comes from the webview.
use super::*;

fn required<'a>(input: &'a Value, key: &str) -> Result<&'a str> {
    input[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HarnessError::new(format!("team: missing {key}")))
}

fn flag(input: &Value, key: &str) -> Result<bool> {
    input[key]
        .as_bool()
        .ok_or_else(|| HarnessError::new(format!("team: missing {key} switch")))
}

pub(super) fn run(home: &Path, input: &Value) -> Result<Value> {
    let action = required(input, "action")?;
    match action {
        "snapshot" => return snapshot(home),
        "compact" => return crate::commands::work::desktop_note(input),
        "preview" => return preview(&Invitation::decode(required(input, "invitation")?)?),
        "enable" => {
            crate::commands::gates::enable_desktop_channel()?;
            return Ok(json!({"enabled":true}));
        }
        "claim_list" | "claim_verify" => return team::claims::desktop(home, action, input),
        "wake_status" => return features::wakeup::desktop(home, action, input),
        _ => {}
    }
    if crate::commands::human("Desktop team changes")? != "channel:desktop"
        || input["confirmed"] != true
    {
        return Err(HarnessError::refused(
            "Confirm this action in the registered desktop app.",
        ));
    }
    let _lock = util::locked(&home.join("desktop-team"), Duration::from_secs(5))?;
    match action {
        "capture" | "checkpoint" => return crate::commands::work::desktop_note(input),
        "create" | "server" => return setup(home, input, action == "create"),
        "join" => {
            let invitation = Invitation::decode(required(input, "invitation")?)?;
            join(home, &invitation, input)?;
            return snapshot(home);
        }
        "sync" => {
            // Retry a failed login service registration without replacing the
            // member keys or reusing a consumed invitation.
            let state = State::load(home)?;
            if input["foreground"] != true
                && state.settings.service
                && !state.settings.listen_off
                && !service::path(home, false).is_file()
            {
                start_listener(home, false)?;
            }
            let issues = node::online(home, || node::round(home))?;
            return Ok(json!({"issues":issues}));
        }
        "invite" => {
            let state = State::load(home)?;
            let org = input["org"].as_str().unwrap_or(&state.org);
            let ticket = node::online(home, || node::invite(home, required(input, "name")?, org))?;
            return invitation(&ticket);
        }
        "remove" => node::online(home, || {
            node::remove(home, &team::check_name(required(input, "name")?)?)
        })?,
        "leave" => return leave(home),
        "publish" => features::publish(home, flag(input, "enabled")?)?,
        "announce" => {
            let title = required(input, "title")?;
            let text = input["text"].as_str().unwrap_or_default();
            let days = input["days"].as_i64().unwrap_or(1);
            if !(1..=team::WAIT_DAYS).contains(&days)
                || title.chars().count() > 120
                || text.chars().count() > 1000
            {
                bail!("team: use 1–14 days, a title up to 120 characters and text up to 1000");
            }
            team::screened(&json!({"title":title,"text":text}))?;
            let news = features::announce(home, title, text, team::DAY * days)?;
            return Ok(json!({"id":news.id,"issues":node::nudge(home)}));
        }
        "retract" => features::retract(home, required(input, "id")?)?,
        "offer" => {
            let id = required(input, "task")?;
            if !id.starts_with("T-") || id.contains(['/', '\\']) {
                bail!("team: expected a task id");
            }
            let task = crate::tasks::load(id)?;
            if task.id != id {
                bail!("team: task id mismatch");
            }
            let transfer = features::offer(home, &task, required(input, "to")?)?;
            return Ok(json!({"id":transfer.id,"issues":node::nudge(home)}));
        }
        "accept" => {
            let root = Path::new(required(input, "root")?);
            if !root.is_absolute() || !root.is_dir() {
                bail!("team: select an existing directory for this task");
            }
            let root = util::realpath(root);
            features::decide(
                home,
                required(input, "id")?,
                true,
                &root.to_string_lossy(),
                &root,
            )?;
        }
        "refuse" => {
            features::decide(home, required(input, "id")?, false, "", Path::new("/"))?;
        }
        "cancel" => {
            features::cancel(home, required(input, "id")?, false)?;
        }
        "claim_publish" | "claim_take" | "claim_park" | "claim_reopen" | "claim_result" => {
            return team::claims::desktop(home, action, input)
        }
        "enable_wake" | "pause_wake" => return features::wakeup::desktop(home, action, input),
        "migration_check" | "migration_commit" | "migration_recover" | "migration_status" => {
            return team::migration::desktop(home, action, input)
        }
        _ => bail!("unknown desktop team action"),
    }
    Ok(json!({"issues":node::nudge(home)}))
}

fn invitation(invite: &Invitation) -> Result<Value> {
    Ok(
        json!({"invitation":invite.encode()?,"team":invite.team,"name":invite.name,"expires":invite.expires}),
    )
}

fn preview(invite: &Invitation) -> Result<Value> {
    let overlay = invite.overlay.kind == EASYTIER;
    let server = if overlay {
        &invite.overlay.endpoint
    } else {
        &invite.hub
    };
    let download = if overlay {
        overlay::release_url()?
    } else {
        String::new()
    };
    Ok(
        json!({"team":invite.team,"name":invite.name,"org":invite.org,"server":server,
              "download":download,"overlay":overlay,"claim":invite.claim,"expires":invite.expires}),
    )
}

// Never serialize a State, Hub or Invitation into a snapshot. They hold private keys
// and single-use secrets. The progress merge also contains local file names.
fn snapshot(home: &Path) -> Result<Value> {
    let enabled = crate::config::load_engineer()?
        .auth
        .channels
        .iter()
        .any(|name| name == "desktop");
    let hosted = service::hosted_home(home);
    let mut out = json!({"enabled":enabled,"joined":false,"waiting":false,"name":"","team":"",
        "owner":false,"hosted":Hub::exists(&hosted),"server":"","publish":false,"label":"",
        "members":[],"pending":[],"announcements":[],"transfers":[],"progress":{"items":[],"sources":[]}});
    if !State::joined(home) {
        if Hub::exists(&hosted) {
            let hub = Hub::load(&hosted)?;
            out["server"] = json!(endpoint(&hub));
            out["team"] = json!(hub.team);
        }
        return Ok(out);
    }
    let state = State::load(home)?;
    let waiting = !state.joining.is_empty();
    let server = if state.overlay.kind == EASYTIER {
        &state.overlay.endpoint
    } else {
        &state.hub
    };
    out["label"] =
        json!(std::fs::read_to_string(team::dir(home).join("desktop-label")).unwrap_or_default());
    out["joined"] = json!(true);
    out["waiting"] = json!(waiting);
    out["owner"] = json!(state.is_owner());
    out["publish"] = json!(state.settings.publish);
    out["sharing"] = features::sharing::status(home)?;
    out["team"] = json!(state.team);
    out["name"] = json!(state.name);
    out["server"] = json!(server);
    out["wake"] = features::wakeup::desktop(home, "wake_status", &Value::Null)?;
    if waiting {
        return Ok(out);
    }
    let roster = team::roster(home, &state)?;
    out["members"] = Value::Array(
        roster
            .members
            .iter()
            .map(|m| json!({"name":m.name,"org":m.org,"owner":m.name==roster.owner}))
            .collect(),
    );
    out["pending"] = Value::Array(
        state
            .invites
            .iter()
            .filter(|p| p.expires > team::now())
            .map(|p| json!({"name":p.name,"expires":p.expires}))
            .collect(),
    );
    out["announcements"] = Value::Array(features::announcements(home).into_iter().map(|a| {
        json!({"id":a.id,"from":a.from,"title":a.title,"text":a.text,"expires":a.expires})
    }).collect());
    out["transfers"] = Value::Array(
        features::transfers(home)
            .into_iter()
            .map(|t| {
                json!({"id":t.id,"way":t.way,"other":t.other,"task":t.task,
               "title":t.title,"stage":t.stage,"note":t.note,"at":t.at})
            })
            .collect(),
    );
    match features::progress(
        home,
        util::parse_duration(crate::summary::DEFAULT_STALE_AFTER)?,
    ) {
        Ok(progress) => {
            // The local board already holds this member's work. Only add
            // summaries signed by others, and show their team handles.
            let other = |row: &&Value| row["engineer"]["id"] != state.name;
            let source = |s: &Value| json!({"stale":s["stale"], "generated_at":s["generated_at"]});
            let by = |r: &Value| json!({"id":r["engineer"]["id"], "name":r["engineer"]["id"]});
            out["progress"]["items"] = Value::Array(
                progress["items"].as_array().into_iter().flatten().filter(other).map(|p| {
                    json!({"id":p["id"],"title":p["title"],"engineer":by(p),"source":source(&p["source"]),
                        "state":p["state"],"priority":p["priority"],"deadline":p["deadline"],
                        "overdue":p["overdue"],"blocked":p["blocked"]})
                }).collect()
            );
            out["progress"]["sources"] = Value::Array(
                progress["sources"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(other)
                    .map(|p| {
                        let mut s = source(p);
                        s["engineer"] = by(p);
                        s["compact"] = p["compact"].clone();
                        s
                    })
                    .collect(),
            );
        }
        Err(error) => out["progress"]["error"] = json!(error.message),
    }
    Ok(out)
}

fn endpoint(hub: &Hub) -> &str {
    if hub.overlay.kind == EASYTIER {
        &hub.overlay.endpoint
    } else {
        &hub.addr
    }
}

fn setup(home: &Path, input: &Value, local: bool) -> Result<Value> {
    if State::joined(home) || Hub::exists(home) {
        bail!("team: this engineer already belongs to a team");
    }
    let name = team::check_name(required(input, "name")?)?;
    let given = required(input, "address")?;
    let org = input["org"].as_str().unwrap_or_default();
    let overlay = input["overlay"] == true;
    let foreground = input["foreground"] == true;
    let address = if !overlay {
        let addr: std::net::SocketAddr = given
            .parse()
            .map_err(|_| HarnessError::new("team: use ip:port"))?;
        if addr.port() == 0 || addr.ip() != std::net::Ipv4Addr::LOCALHOST {
            bail!("team: use 127.0.0.1:port locally, or enable the overlay for other machines");
        }
        addr.to_string()
    } else {
        if foreground {
            bail!("team: enable the service to run the overlay");
        }
        overlay::endpoint(given)?.0
    };
    let server = service::hosted_home(home);
    let fresh = !Hub::exists(&server);
    if !fresh {
        let hub = Hub::load(&server)?;
        if !hub.owner.is_empty()
            || address != endpoint(&hub)
            || overlay != (hub.overlay.kind == EASYTIER)
        {
            bail!("team: another server is already hosted here");
        }
    } else if !overlay {
        // Don't tell the user a port already in use belongs to their new service.
        std::net::TcpListener::bind(&address).map_err(team::failed)?;
    }
    let start = || {
        let hub = hub::create(&server, &address, !overlay, "")?;
        hub::set_service(&server, true)?;
        if !foreground {
            let port = if overlay { hub.overlay.rpc } else { hub.port };
            if !service::path(&server, true).is_file()
                || !wait_for(port, Duration::from_millis(300))
            {
                service::install(&server, true)?;
                if !wait_for(port, Duration::from_secs(30)) {
                    bail!("team: the server did not start");
                }
            }
        }
        hub::claim(&server, &name, org)
    };
    let ticket = match start() {
        Err(error) if fresh => {
            if !foreground {
                service::stop(&server, true);
            }
            undo(&server);
            return Err(error);
        }
        other => other?,
    };
    if !local {
        return invitation(&ticket);
    }
    join(home, &ticket, input)?;
    snapshot(home)
}

fn join(home: &Path, invite: &Invitation, input: &Value) -> Result<()> {
    let foreground = input["foreground"] == true;
    let port = match input.get("port") {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or_else(|| HarnessError::new("team: invalid port"))?,
    };
    // A local overlay hub already listens on the default member port.
    let port =
        if port == 0 && invite.overlay.kind == EASYTIER && Hub::exists(&service::hosted_home(home))
        {
            overlay::free_port()?
        } else {
            port
        };
    let state = node::prepare_on(home, invite, port)?;
    if let Some(label) = input["label"].as_str() {
        util::atomic_write(
            &team::dir(home).join("desktop-label"),
            &util::one_line(label.trim(), 100),
            util::DEFAULT_MODE,
        )?;
    }
    // Keep the identity if the server has accepted it but the listener fails to
    // start. Once used, a claim cannot enroll a different public key.
    if state.overlay.kind != EASYTIER || foreground {
        if let Err(error) = node::online(home, || node::finish_join(home)) {
            undo(home);
            return Err(error);
        }
    }
    if foreground {
        State::edit(home, |state| {
            state.settings.service = true;
            Ok(())
        })
    } else {
        start_listener(home, false)
    }
}

fn leave(home: &Path) -> Result<Value> {
    let state = State::load(home)?;
    if state.is_owner() {
        bail!("team: leaving would erase the only owner key");
    }
    if let Some(held) = features::frozen(home).first() {
        bail!(
            "team: {} is being handed on; cancel {} first",
            held.task,
            held.id
        );
    }
    if service::path(home, false).is_file() {
        service::stop(home, false);
    }
    if state.settings.publish {
        let _ = features::publish(home, false);
        let _ = node::online(home, || node::flush(home));
    }
    undo(home);
    snapshot(home)
}
