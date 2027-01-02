//! `harness team`: a small team's network ([`crate::team`]). Setting it up and what it shares is the human's.
mod desktop;

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::bail;
use crate::cli::Args;
use crate::commands::{say, EXIT_OK};
use crate::paths;
use crate::team::hub::{self, Hub};
use crate::team::overlay::{self, EASYTIER};
use crate::team::{self, features, node, service, Invitation, Offer, State, Use};
use crate::util::{self, HarnessError, Result};

fn humans_terminal(action: &str) -> Result<()> {
    if crate::commands::human(action)? != "tty" {
        return Err(HarnessError::refused("run this in your own terminal"));
    }
    Ok(())
}

fn is_human() -> bool {
    !crate::commands::is_agent() && crate::auth::human_channel() == "tty"
}

fn confirmed(answer: &str, default_yes: bool) -> bool {
    match answer.trim().to_ascii_lowercase().as_str() {
        "" => default_yes && answer.ends_with('\n'),
        "y" | "yes" => true,
        _ => false,
    }
}

fn confirm(question: &str, default_yes: bool) -> Result<()> {
    let choices = if default_yes { "[Y/n]" } else { "[y/N]" };
    say(&format!("{question} {choices}"));
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !confirmed(&answer, default_yes) {
        bail!("Nothing was changed.");
    }
    Ok(())
}

#[test]
fn team_setup_enter_confirms_but_eof_and_removal_do_not() {
    assert!(confirmed("\n", true));
    assert!(confirmed("\r\n", true));
    assert!(!confirmed("\n", false));
    for default in [true, false] {
        for answer in ["", "n\n", "no\n", "oops\n"] {
            assert!(!confirmed(answer, default));
        }
        assert!(confirmed("Y\n", default));
    }
}

fn switch(args: &Args) -> Result<bool> {
    match args.first("").as_str() {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => bail!("say `on` or `off`"),
    }
}

fn rest(args: &Args) -> String {
    args.positionals
        .iter()
        .skip(1)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
}

fn when(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|m| {
            m.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// Send what waits, if the network is up.
pub(crate) fn nudge() {
    for trouble in node::nudge(&paths::home()) {
        say(&trouble);
    }
}

fn wait_for(port: u16, patience: Duration) -> bool {
    let end = Instant::now() + patience;
    while Instant::now() < end {
        if TcpStream::connect_timeout(
            &(std::net::Ipv4Addr::LOCALHOST, port).into(),
            Duration::from_millis(300),
        )
        .is_ok()
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

fn undo(home: &Path) {
    overlay::reap_stale(home, &team::dir(home).join("easytier.toml"));
    let _ = std::fs::remove_dir_all(team::dir(home));
}

fn cmd_team_server(args: &Args) -> Result<i32> {
    humans_terminal("Setting up a team server")?;
    let home = paths::home();
    let fresh = !Hub::exists(&home);
    let address = args.first("");
    let direct = args.flag("direct");
    let followup = match args.opt("followup") {
        "" => String::new(),
        given => util::realpath(&paths::expand_user(given))
            .to_string_lossy()
            .into_owned(),
    };
    if fresh && !direct {
        overlay::endpoint(&address)?;
        confirm(&format!(
            "This downloads EasyTier {} from {} and runs it with the team's mailbox as a service. Go on?",
            overlay::VERSION,
            overlay::release_url()?
        ), true)?;
    }
    let made = (|| -> Result<()> {
        let hub = hub::create(&home, &address, direct, &followup)?;
        let mut temporary = None;
        if args.flag("foreground") {
            hub::set_service(&home, true)?;
            if hub.overlay.kind == EASYTIER
                && !wait_for(hub.overlay.rpc, Duration::from_millis(300))
            {
                temporary = hub::start_overlay(&home, &hub)?;
            }
        } else if !hub.service
            || !service::path(&home, true).is_file()
            || !wait_for(hub.port, Duration::from_millis(300))
        {
            hub::set_service(&home, true)?;
            service::install(&home, true)?;
            let ready = if hub.overlay.kind == EASYTIER {
                hub.overlay.rpc
            } else {
                hub.port
            };
            if !wait_for(ready, Duration::from_secs(30)) {
                bail!(
                    "team: the server did not start; see {}",
                    team::dir(&home).join("service.log").display()
                );
            }
        }
        if hub.overlay.kind == EASYTIER {
            let at = hub
                .overlay
                .endpoint
                .to_socket_addrs()
                .ok()
                .and_then(|mut all| all.next());
            let open = at.is_some_and(|at| {
                (0..5).any(|_| {
                    let reached = TcpStream::connect_timeout(&at, Duration::from_secs(2)).is_ok();
                    if !reached {
                        std::thread::sleep(Duration::from_millis(500));
                    }
                    reached
                })
            });
            let port = hub.overlay.listen;
            if open {
                say(&format!("Port {port} answers. Members need TCP and UDP {port} open in the firewall or security group."));
            } else {
                say(&format!("{} does not answer from here: open TCP and UDP port {port} in the firewall or security group.", hub.overlay.endpoint));
            }
        }
        let hub = Hub::load(&home)?;
        if hub.owner.is_empty() {
            let name = match args.opt("owner") {
                "" => "owner",
                name => name,
            };
            let claim = hub::claim(&home, name, args.opt("org"))?;
            say(&format!(
                "On your own machine, in your own terminal:\n\n    harness team join {}\n\nThe claim works once, for 24 hours.",
                claim.encode()?
            ));
        } else {
            say(&format!("Team server {} is running.", hub.team));
        }
        drop(temporary);
        Ok(())
    })();
    if made.is_err() && fresh {
        service::stop(&home, true);
        undo(&home);
    }
    made?;
    Ok(EXIT_OK)
}

fn start_listener(home: &Path, foreground: bool) -> Result<()> {
    State::edit(home, |state| {
        state.settings.service = true;
        state.settings.listen_off = false;
        Ok(())
    })?;
    let state = State::load(home)?;
    if foreground {
        say("Run the listener with `harness peer serve`.");
        return Ok(());
    }
    if node::listening(&state) && service::path(home, false).is_file() {
        return Ok(());
    }
    service::install(home, false)?;
    if !wait_for(state.port, Duration::from_secs(30)) {
        bail!(
            "team: the listener did not start; see {}",
            team::dir(home).join("service.log").display()
        );
    }
    Ok(())
}

fn cmd_team_join(args: &Args) -> Result<i32> {
    humans_terminal("Joining a team")?;
    let home = paths::home();
    let foreground = args.flag("foreground");
    let given = args.first("");
    if given.is_empty() {
        let state = State::load(&home)?;
        if state.overlay.kind == EASYTIER {
            overlay::install(&home)?;
        }
        start_listener(&home, foreground)?;
        say_adopt(&home);
        report(&home);
        return Ok(EXIT_OK);
    }
    let invitation = Invitation::decode(&given)?;
    if State::joined(&home) {
        bail!("team: this engineer is in a team already: `harness team leave` first");
    }
    say(&format!(
        "Join team {} as @{}.",
        invitation.team, invitation.name
    ));
    if invitation.overlay.kind == EASYTIER {
        say(&format!(
            "  Downloads EasyTier {} from {} and runs it without administrator rights.",
            overlay::VERSION,
            overlay::release_url()?
        ));
        say(&format!("  Connects to {}.", invitation.overlay.endpoint));
    }
    say("  Starts a listener at login that only members of this team can reach.");
    confirm("Join this team? Press Enter to continue.", true)?;
    let joined = (|| -> Result<()> {
        let chosen = match args.opt("port") {
            "" => 0,
            given => port_of(given)?,
        };
        let state = node::prepare_on(&home, &invitation, chosen)?;
        if foreground || state.overlay.kind != EASYTIER {
            let _running = if overlay::up(&state.overlay) {
                None
            } else {
                node::start_overlay(&home, &state)?
            };
            if !node::settle(&state, Duration::from_secs(30)) {
                bail!("team: the server cannot be reached");
            }
            node::finish_join(&home)?;
        }
        start_listener(&home, foreground)?;
        if !foreground {
            let end = Instant::now() + Duration::from_secs(40);
            while Instant::now() < end && !State::load(&home)?.joining.is_empty() {
                std::thread::sleep(Duration::from_millis(500));
            }
            let state = State::load(&home)?;
            if !state.joining.is_empty() && !node::settle(&state, Duration::from_secs(3)) {
                bail!("team: the server cannot be reached");
            }
        }
        Ok(())
    })();
    if let Err(error) = joined {
        service::stop(&home, false);
        undo(&home);
        return Err(error);
    }
    say(&format!("Joined as @{}.", invitation.name));
    say_adopt(&home);
    report(&home);
    Ok(EXIT_OK)
}

fn say_adopt(home: &Path) {
    match features::adopt_exchange(home) {
        Ok(Some(text)) => say(&text),
        Ok(None) => {}
        Err(error) => say(&error.message),
    }
}

fn report(home: &Path) {
    match node::online(home, || node::status(home)) {
        Ok(lines) => lines.iter().for_each(|line| say(line)),
        Err(error) => say(&error.message),
    }
}

/// The listener of a member, or the server.
pub(crate) fn serve(home: &Path, own: bool) -> Result<i32> {
    let server = Hub::exists(home);
    let allowed = if server {
        Hub::load(home)?.service
    } else {
        let settings = State::load(home)?.settings;
        settings.service && !settings.listen_off
    };
    if allowed {
        crate::commands::not_an_agent("Running the team listener")?;
    } else {
        humans_terminal("Running the team listener")?;
    }
    if own {
        crate::commands::peer::serve_own()?;
    }
    if server {
        hub::serve(home, say)?;
    } else {
        node::serve(home, say)?;
    }
    Ok(EXIT_OK)
}

fn cmd_team_invite(args: &Args) -> Result<i32> {
    humans_terminal("Inviting a member")?;
    let home = paths::home();
    let state = State::load(&home)?;
    let org = match args.opt("org") {
        "" => state.org.clone(),
        org => org.to_string(),
    };
    let invitation = node::online(&home, || node::invite(&home, &args.first(""), &org))?;
    say(&format!(
        "Give this to @{} for their own terminal:\n\n    harness team join {}\n\nIt works once, for 24 hours.",
        invitation.name,
        invitation.encode()?
    ));
    Ok(EXIT_OK)
}

fn cmd_team_remove(args: &Args) -> Result<i32> {
    humans_terminal("Removing a member")?;
    let home = paths::home();
    let name = team::check_name(&args.first(""))?;
    node::online(&home, || node::remove(&home, &name))?;
    say(&format!(
        "Removed @{name}. What they already received stays with them."
    ));
    Ok(EXIT_OK)
}

fn cmd_team_leave(_: &Args) -> Result<i32> {
    humans_terminal("Leaving the team")?;
    let home = paths::home();
    if Hub::exists(&home) {
        confirm(
            "Remove this team server and what waits in its mailbox?",
            false,
        )?;
        service::stop(&home, true);
        undo(&home);
        say("The team server is removed.");
        return Ok(EXIT_OK);
    }
    let state = State::load(&home)?;
    if let Some(held) = features::frozen(&home).first() {
        bail!(
            "team: {} is being handed on; `harness team cancel {}` first",
            held.task,
            held.id
        );
    }
    service::stop(&home, false);
    if state.settings.publish {
        let _ = features::publish(&home, false);
        let _ = node::online(&home, || node::flush(&home));
    }
    match features::leave_team_exchange(&home) {
        Ok(Some(text)) => say(&text),
        Ok(None) => {}
        Err(error) => say(&error.message),
    }
    undo(&home);
    say("Left the team. What setup created is removed.");
    Ok(EXIT_OK)
}

fn cmd_team_status(_: &Args) -> Result<i32> {
    let home = paths::home();
    let state = State::load(&home)?;
    if !is_human() {
        say(&format!("@{} in team {}", state.name, state.team));
        for member in team::roster(&home, &state)?.members {
            say(&format!("  @{}", member.name));
        }
        return Ok(EXIT_OK);
    }
    report(&home);
    Ok(EXIT_OK)
}

fn cmd_team_sync(_: &Args) -> Result<i32> {
    let home = paths::home();
    let said = node::online(&home, || node::round(&home))?;
    said.iter().for_each(|line| say(line));
    say("Synced with the team.");
    Ok(EXIT_OK)
}

fn cmd_team_listen(args: &Args) -> Result<i32> {
    humans_terminal("Switching the team listener")?;
    let home = paths::home();
    State::load(&home)?;
    if switch(args)? {
        start_listener(&home, args.flag("foreground"))?;
        say("The team listener is on.");
    } else {
        State::edit(&home, |state| {
            state.settings.listen_off = true;
            state.settings.service = false;
            Ok(())
        })?;
        service::stop(&home, false);
        say("The team listener is off. `harness team sync` sends and fetches.");
    }
    Ok(EXIT_OK)
}

fn cmd_team_publish(args: &Args) -> Result<i32> {
    humans_terminal("Publishing your progress")?;
    let on = switch(args)?;
    features::publish(&paths::home(), on)?;
    nudge();
    let sharing = features::sharing::status(&paths::home())?;
    if on && sharing["pending"] != 0 {
        say(&format!(
            "Progress sharing: {} of {} members pending automatic retry.",
            sharing["pending"], sharing["total"]
        ));
        return Ok(EXIT_OK);
    }
    say(if on {
        "Your progress summary goes to the team."
    } else {
        "Your progress summary is withdrawn."
    });
    Ok(EXIT_OK)
}

fn cmd_team_progress(args: &Args) -> Result<i32> {
    let stale = match args.opt("stale_after") {
        "" => crate::summary::DEFAULT_STALE_AFTER,
        given => given,
    };
    let merged = features::progress(&paths::home(), util::parse_duration(stale)?)?;
    if args.flag("json") {
        say(&util::json_text(&merged)?);
    } else {
        say(&crate::summary::render_merge(&merged, util::now()));
    }
    Ok(EXIT_OK)
}

/// An agent's message to people waits for the human's yes.
pub(crate) fn authorized(to: &str, what: &str, content: &str) -> Result<Option<i32>> {
    if is_human() {
        return Ok(None);
    }
    let project = crate::commands::maybe_project();
    if crate::auth::load_policy(project.as_ref(), false).mode("external-message") == "deny" {
        return Err(HarnessError::refused(
            "team: sending messages is forbidden by local policy",
        ));
    }
    let mark = util::digest(&format!("team\0{to}\0{content}"), 16);
    let (request, status) = crate::auth::file_request(
        project.as_ref(),
        "external-message",
        &format!("team:{to}"),
        &util::one_line(what, 300),
        "",
        "",
        "declared",
        "",
        &crate::commands::gates::session(),
        "",
        "",
        &mark,
    )?;
    if status == "approved" || status == "granted" {
        return Ok(None);
    }
    crate::commands::gates::approval_help(&request);
    Ok(Some(crate::auth::EXIT_ASK))
}

fn cmd_team_announce(args: &Args) -> Result<i32> {
    let home = paths::home();
    State::load(&home)?;
    let title = args.first("");
    let text = args.opt("text");
    let lasts = match args.opt("for") {
        "" => "1d",
        given => given,
    };
    let lasts = util::parse_duration(lasts)?.num_seconds();
    team::screened(&json!({ "title": title, "text": text }))?;
    if let Some(code) = authorized(
        "team",
        &format!("Announce to the team: {title} {text}"),
        &format!("{title}\0{text}"),
    )? {
        return Ok(code);
    }
    let news = features::announce(&home, &title, text, lasts)?;
    nudge();
    say(&format!(
        "Announced {} until {}.",
        news.id,
        when(news.expires)
    ));
    Ok(EXIT_OK)
}

fn cmd_team_announcements(_: &Args) -> Result<i32> {
    let home = paths::home();
    State::load(&home)?;
    let all = features::announcements(&home);
    if all.is_empty() {
        say("No announcements.");
    }
    for news in all {
        say(&format!(
            "{} @{}: {} (until {})",
            news.id,
            news.from,
            news.title,
            when(news.expires)
        ));
        if !news.text.is_empty() {
            say(&format!("  {}", news.text.replace('\n', "\n  ")));
        }
    }
    Ok(EXIT_OK)
}

fn cmd_team_retract(args: &Args) -> Result<i32> {
    features::retract(&paths::home(), &args.first(""))?;
    nudge();
    say("Withdrawn.");
    Ok(EXIT_OK)
}

fn cmd_team_exchange(args: &Args) -> Result<i32> {
    humans_terminal("Setting the team's exchange repository")?;
    let home = paths::home();
    let given = args.first("");
    if given.is_empty() {
        let current = node::exchange_of(&home)?;
        if current.is_empty() {
            say("The team has no exchange repository.");
        } else {
            say(&format!("The team shares {current}."));
        }
        say_adopt(&home);
        return Ok(EXIT_OK);
    }
    node::online(&home, || node::set_exchange(&home, &given))?;
    let current = node::exchange_of(&home)?;
    say(&format!("The team shares {current}."));
    say_adopt(&home);
    Ok(EXIT_OK)
}

fn cmd_team_assist(args: &Args) -> Result<i32> {
    let home = paths::home();
    let action = args.first("");
    let data = if action == "status" {
        if !args.opt("member").is_empty() {
            bail!("team: status takes no member");
        }
        json!({"settings": features::assist::settings(&home)?, "receiver": features::receiver::status(&home)?})
    } else {
        humans_terminal("Changing who can start work in this project")?;
        let name = args.opt("member").trim_start_matches('@');
        if name.is_empty() {
            bail!("team: specify --member NAME");
        }
        features::assist::configure(&home, &crate::commands::project()?, name, action == "grant")?
    };
    say(&util::json_text(&data)?);
    Ok(EXIT_OK)
}

fn cmd_team_wake(args: &Args) -> Result<i32> {
    let home = paths::home();
    let action = args.first("");
    if action != "status" {
        humans_terminal("Changing automatic task resumption")?;
    }
    if action != "on" && (!args.opt("check").is_empty() || !args.opt("daily_limit").is_empty()) {
        bail!("team: --check and --daily-limit require on");
    }
    if !args.opt("task").is_empty() && !matches!(action.as_str(), "pause" | "resume") {
        bail!("team: --task applies to pause and resume");
    }
    let task = crate::commands::task_arg(args)?;
    let mut status = match action.as_str() {
        "status" => features::wakeup::desktop(&home, "wake_status", &Value::Null)?,
        "pause" | "resume" => features::wakeup::desktop(
            &home,
            "pause_wake",
            &json!({"task":task,"paused":action=="pause"}),
        )?,
        _ => {
            let mut input = json!({"enabled": action == "on"});
            if let Some(limit) = args.given("daily_limit").filter(|v| !v.is_empty()) {
                input["daily_limit"] = json!(limit
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=50).contains(n))
                    .ok_or_else(|| HarnessError::new("daily limit must be 1 to 50"))?);
            }
            if let Some(check) = args.given("check").filter(|v| !v.is_empty()) {
                features::assist::set_check(&home, &crate::commands::project()?, check)?;
            }
            features::wakeup::desktop(&home, "enable_wake", &input)?
        }
    };
    status["checks"] = features::assist::settings(&home)?["checks"].clone();
    say(&util::json_text(&status)?);
    Ok(EXIT_OK)
}

fn cmd_team_follow(args: &Args) -> Result<i32> {
    humans_terminal("Following the exchange")?;
    let on = switch(args)?;
    State::edit(&paths::home(), |state| {
        state.settings.follow_exchange = on;
        Ok(())
    })?;
    say(if on {
        "When a member's exchange sync pushes something new, this machine syncs from git."
    } else {
        "Notices of the exchange are ignored."
    });
    Ok(EXIT_OK)
}

pub(crate) fn transfer(task: &crate::tasks::Task, to: &str) -> Result<i32> {
    let held = features::offer(&paths::home(), task, to)?;
    nudge();
    say(&format!(
        "Offered {} to @{} as {}. It is frozen here until they answer.",
        held.task, held.other, held.id
    ));
    if !held.commit.is_empty() {
        say(&format!("  expects commit {}", held.commit));
    }
    Ok(EXIT_OK)
}

fn cmd_team_transfers(_: &Args) -> Result<i32> {
    let home = paths::home();
    State::load(&home)?;
    let all = features::transfers(&home);
    if all.is_empty() {
        say("No transfers.");
    }
    for t in all {
        let arrow = if t.way == "out" { "to" } else { "from" };
        say(&format!(
            "{} {} {arrow} @{} [{}] {}",
            t.id, t.task, t.other, t.stage, t.title
        ));
        if !t.commit.is_empty() {
            say(&format!("  expects commit {}", t.commit));
        }
        if !t.note.is_empty() {
            say(&format!("  {}", t.note));
        }
    }
    Ok(EXIT_OK)
}

fn cmd_team_accept(args: &Args) -> Result<i32> {
    humans_terminal("Taking on a task")?;
    let cwd = std::env::current_dir()?;
    let root = match args.opt("root") {
        "" => String::new(),
        given => {
            let root = paths::expand_user(given);
            if !root.is_dir() {
                bail!("--root {} is not a directory", root.display());
            }
            util::realpath(&root).to_string_lossy().into_owned()
        }
    };
    let t = features::decide(&paths::home(), &args.first(""), true, &root, &cwd)?;
    nudge();
    say(&format!(
        "Accepted {}; it arrives when @{} sends it.",
        t.task, t.other
    ));
    Ok(EXIT_OK)
}

fn cmd_team_refuse(args: &Args) -> Result<i32> {
    humans_terminal("Refusing a task")?;
    let t = features::decide(&paths::home(), &args.first(""), false, "", Path::new("/"))?;
    nudge();
    say(&format!("Refused {}.", t.task));
    Ok(EXIT_OK)
}

fn cmd_team_cancel(args: &Args) -> Result<i32> {
    humans_terminal("Taking a task back")?;
    let t = features::cancel(&paths::home(), &args.first(""), args.flag("force"))?;
    nudge();
    say(&format!("{} is back: {}.", t.task, t.note));
    Ok(EXIT_OK)
}

fn audience(text: &str) -> Result<String> {
    if matches!(text.trim(), "channel" | "#channel" | "@channel") {
        Ok("channel".into())
    } else {
        team::check_name(text)
    }
}

fn cmd_team_say(args: &Args) -> Result<i32> {
    let home = paths::home();
    State::load(&home)?;
    let to = audience(&args.first(""))?;
    let text = features::message_text(&rest(args))?;
    if to != "channel" {
        node::member(&home, &to)?;
    }
    team::screened(&json!({ "text": text }))?;
    if let Some(code) = authorized(&to, &format!("Message to {to}: {text}"), &text)? {
        return Ok(code);
    }
    features::send_message(&home, &to, &text)?;
    nudge();
    say(&format!("Sent to {to}."));
    Ok(EXIT_OK)
}

fn cmd_team_messages(args: &Args) -> Result<i32> {
    let home = paths::home();
    let state = State::load(&home)?;
    let with = audience(&args.first("channel"))?;
    if !is_human() && !state.settings.readable.contains(&with) {
        return Err(HarnessError::refused(format!(
            "team messages are the human's; they may allow this with `harness team allow {with}`"
        )));
    }
    let all = features::messages(&home, &with);
    if all.is_empty() {
        say("No messages.");
    }
    for message in all {
        say(&format!(
            "{} @{}: {}",
            when(message.at),
            message.from,
            message.text
        ));
    }
    Ok(EXIT_OK)
}

fn cmd_team_allow(args: &Args) -> Result<i32> {
    humans_terminal("Letting agents read team messages")?;
    let with = audience(&args.first(""))?;
    let off = args.flag("off");
    State::edit(&paths::home(), |state| {
        state.settings.readable.retain(|r| *r != with);
        if !off {
            state.settings.readable.push(with.clone());
        }
        Ok(())
    })?;
    say(&format!(
        "Agents {} read messages of {with}.",
        if off { "may not" } else { "may" }
    ));
    Ok(EXIT_OK)
}

fn port_of(text: &str) -> Result<u16> {
    match text.trim().parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => bail!("team: `{text}` is not a port"),
    }
}

fn cmd_team_offer(args: &Args) -> Result<i32> {
    humans_terminal("Opening a service to members")?;
    let home = paths::home();
    let state = State::load(&home)?;
    let name = team::check_name(&args.first(""))?;
    let port = port_of(args.opt("port"))?;
    if port == state.port
        || port == crate::peer::PORT
        || port == state.overlay.rpc
        || port == state.overlay.socks
    {
        bail!("team: port {port} belongs to harness itself");
    }
    let mut to = Vec::new();
    for one in args
        .opt("to")
        .split(',')
        .filter(|one| !one.trim().is_empty())
    {
        to.push(node::member(&home, one)?.name);
    }
    if to.is_empty() {
        bail!("team: name who may reach it: `--to @name`");
    }
    let names = to.join(", ");
    State::edit(&home, |state| {
        state
            .settings
            .offers
            .insert(name.clone(), Offer { port, to });
        Ok(())
    })?;
    say(&format!("{name} (127.0.0.1:{port}) is open to {names}."));
    Ok(EXIT_OK)
}

fn cmd_team_unoffer(args: &Args) -> Result<i32> {
    humans_terminal("Closing a service")?;
    let name = args.first("");
    State::edit(&paths::home(), |state| {
        let offered = state.settings.offers.remove(&name).is_some();
        let used = state.settings.uses.remove(&name).is_some();
        if !offered && !used {
            bail!("team: no service {name}");
        }
        Ok(())
    })?;
    say(&format!("{name} is closed."));
    Ok(EXIT_OK)
}

fn cmd_team_use(args: &Args) -> Result<i32> {
    humans_terminal("Reaching another member's service")?;
    let home = paths::home();
    let given = args.first("");
    let Some((member, name)) = given.split_once('/') else {
        bail!("team: name it as `@member/service`");
    };
    let member = node::member(&home, member)?.name;
    let name = team::check_name(name)?;
    let port = match args.opt("port") {
        "" => overlay::free_port()?,
        given => port_of(given)?,
    };
    let key = format!("{member}-{name}");
    State::edit(&home, |state| {
        state.settings.uses.insert(
            key.clone(),
            Use {
                member: member.clone(),
                name: name.clone(),
                port,
            },
        );
        Ok(())
    })?;
    say(&format!(
        "@{member}'s {name} is at 127.0.0.1:{port} while the listener runs ({key})."
    ));
    Ok(EXIT_OK)
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn cmd_team_followup(args: &Args) -> Result<i32> {
    humans_terminal("Connecting the follow-up service")?;
    let home = paths::home();
    State::load(&home)?;
    let project =
        crate::commands::maybe_project().ok_or_else(|| HarnessError::new("project required"))?;
    let folder = crate::followup::dir(&project).map_err(HarnessError::new)?;
    let named = match args.opt("project_name") {
        "" => project.id(),
        given => given.to_string(),
    };
    let transport: PathBuf = team::dir(&home).join("followup-transport");
    let exe = std::env::current_exe()?;
    let script = format!(
        "#!/bin/sh\nHARNESS_HOME={} HARNESS_ENGINEER={} exec {} team transport\n",
        shell_quote(&crate::machine::machine_home().to_string_lossy()),
        shell_quote(&service::engineer()?),
        shell_quote(&exe.to_string_lossy())
    );
    util::atomic_write(&transport, &script, 0o700)?;
    let client = json!({ "transport": transport.to_string_lossy(), "project": named });
    util::atomic_write(
        &folder.join("team-client.json"),
        &client.to_string(),
        util::PRIVATE_MODE,
    )?;
    say(&format!(
        "Follow-up facts of {named} go through the team server."
    ));
    Ok(EXIT_OK)
}

fn cmd_team_transport(_: &Args) -> Result<i32> {
    let mut bytes = Vec::new();
    std::io::stdin().take(8193).read_to_end(&mut bytes)?;
    if bytes.len() > 8192 {
        bail!("team fact unavailable");
    }
    let request: Value =
        serde_json::from_slice(&bytes).map_err(|_| HarnessError::new("team fact unavailable"))?;
    let home = paths::home();
    let answer =
        node::followup(&home, request).map_err(|_| HarnessError::new("team fact unavailable"))?;
    let mut out = std::io::stdout();
    out.write_all(answer.to_string().as_bytes())?;
    out.write_all(b"\n")?;
    Ok(EXIT_OK)
}

fn cmd_desktop_team(args: &Args) -> Result<i32> {
    let mut bytes = Vec::new();
    std::io::stdin().take(65_537).read_to_end(&mut bytes)?;
    if bytes.len() > 65_536 {
        bail!("desktop team request exceeds 64 KiB");
    }
    let mut request: Value = serde_json::from_slice(&bytes)
        .map_err(|_| HarnessError::new("invalid desktop team request"))?;
    if !request.is_object() {
        bail!("expected a desktop team operation");
    }
    request["foreground"] = Value::Bool(args.flag("foreground"));
    let result = desktop::run(&paths::home(), &request)?;
    say(&result.to_string());
    Ok(EXIT_OK)
}

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "desktop-team" => cmd_desktop_team,
        "team server" => cmd_team_server,
        "team join" => cmd_team_join,
        "team invite" => cmd_team_invite,
        "team remove" => cmd_team_remove,
        "team leave" => cmd_team_leave,
        "team status" => cmd_team_status,
        "team sync" => cmd_team_sync,
        "team listen" => cmd_team_listen,
        "team publish" => cmd_team_publish,
        "team progress" => cmd_team_progress,
        "team announce" => cmd_team_announce,
        "team announcements" => cmd_team_announcements,
        "team retract" => cmd_team_retract,
        "team assist" => cmd_team_assist,
        "team wake" => cmd_team_wake,
        "team follow" => cmd_team_follow,
        "team exchange" => cmd_team_exchange,
        "team transfers" => cmd_team_transfers,
        "team accept" => cmd_team_accept,
        "team refuse" => cmd_team_refuse,
        "team cancel" => cmd_team_cancel,
        "team say" => cmd_team_say,
        "team messages" => cmd_team_messages,
        "team allow" => cmd_team_allow,
        "team offer" => cmd_team_offer,
        "team unoffer" => cmd_team_unoffer,
        "team use" => cmd_team_use,
        "team followup" => cmd_team_followup,
        "team transport" => cmd_team_transport,
        _ => return None,
    };
    Some(run(args))
}
