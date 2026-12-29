//! `harness peer`: this human's own machines ([`crate::peer`]). Who is paired is the human's to say, and so is
//! opening a port: an agent may only ask the machines already paired.
use std::net::{TcpListener, UdpSocket};
use std::time::Duration;

use crate::bail;
use crate::cli::Args;
use crate::commands::{say, EXIT_OK};
use crate::paths;
use crate::peer;
use crate::util::{HarnessError, Result};

/// How long a code is good for.
const PAIRING: Duration = Duration::from_secs(600);
const EVERY: Duration = Duration::from_secs(30);

fn humans_terminal(action: &str) -> Result<()> {
    if crate::commands::human(action)? != "tty" {
        return Err(HarnessError::refused("run this in your own terminal"));
    }
    Ok(())
}

fn this_machine() -> String {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is ours and its length is passed with it.
    let failed = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) } != 0;
    let name = String::from_utf8_lossy(buffer.split(|byte| *byte == 0).next().unwrap_or_default())
        .into_owned();
    if failed || name.is_empty() {
        "a machine".to_string()
    } else {
        name
    }
}

fn cmd_peer_pair(_: &Args) -> Result<i32> {
    humans_terminal("Pairing a machine")?;
    let home = paths::home();
    let listener = TcpListener::bind(("0.0.0.0", peer::PORT)).map_err(|error| {
        HarnessError::new(format!(
            "port {}: {error} (stop `harness peer serve` first)",
            peer::PORT
        ))
    })?;
    let id = peer::my_id(&home)?;
    if let Ok(socket) = UdpSocket::bind(("0.0.0.0", peer::PORT)) {
        std::thread::spawn(move || peer::announce(&socket, &id, peer::PORT));
    }
    let code = peer::new_code()?;
    say(&format!("On your other machine, in your own terminal:\n\n    harness peer join {code}\n\nThe code works once, for ten minutes. Waiting…"));
    let paired = peer::pair(&listener, &home, &code, &this_machine(), PAIRING)?;
    say(&format!(
        "Paired with {} ({}). Run `harness peer serve` on both to keep them the same.",
        paired.name, paired.id
    ));
    Ok(EXIT_OK)
}

fn cmd_peer_join(args: &Args) -> Result<i32> {
    humans_terminal("Pairing a machine")?;
    let home = paths::home();
    let code = args.first("").to_string();
    let targets = match args.opt("at") {
        "" => peer::discover(peer::everybody(), Duration::from_secs(2))?
            .into_iter()
            .map(|(_, at)| at)
            .collect(),
        at => vec![peer::address(at)?],
    };
    let mut wrong = None;
    for target in targets {
        match peer::join(&home, target, &code, &this_machine()) {
            Ok(paired) => {
                say(&format!(
                    "Paired with {} ({}). Run `harness peer serve` on both to keep them the same.",
                    paired.name, paired.id
                ));
                return Ok(EXIT_OK);
            }
            Err(error) => wrong = Some(error),
        }
    }
    match wrong {
        Some(error) => Err(error),
        None => bail!("no machine answered on this network: name it with --at <address>"),
    }
}

fn cmd_peer_serve(args: &Args) -> Result<i32> {
    let home = paths::home();
    if crate::team::State::joined(&home) || crate::team::hub::Hub::exists(&home) {
        return crate::commands::team::serve(&home, args.flag("own"));
    }
    humans_terminal("Opening this machine to your others")?;
    say(&format!(
        "Listening on port {} and syncing with your paired machines. Stop with Ctrl-C.",
        peer::PORT
    ));
    peer::serve(&paths::home(), &this_machine(), EVERY, say)?;
    Ok(EXIT_OK)
}

/// Keep one's own machines the same beside the team listener.
pub(crate) fn serve_own() -> Result<()> {
    humans_terminal("Opening this machine to your others")?;
    std::thread::spawn(|| {
        if let Err(error) = peer::serve(&paths::home(), &this_machine(), EVERY, say) {
            say(&error.message);
        }
    });
    Ok(())
}

fn cmd_peer_sync(args: &Args) -> Result<i32> {
    let home = paths::home();
    if peer::peers(&home)?.is_empty() {
        say("No paired machine: `harness peer pair` in your own terminal.");
        return Ok(EXIT_OK);
    }
    match args.opt("at") {
        "" => peer::sync_all(&home, peer::everybody())?
            .iter()
            .for_each(|line| say(line)),
        at => {
            let (who, changed) = peer::sync_with(&home, peer::address(at)?)?;
            say(&format!(
                "{who}: taken {}, removed {}",
                changed.taken, changed.removed
            ));
        }
    }
    Ok(EXIT_OK)
}

fn cmd_peer_list(_: &Args) -> Result<i32> {
    let peers = peer::peers(&paths::home())?;
    for one in &peers {
        let synced = if one.synced.is_empty() {
            "never"
        } else {
            &one.synced
        };
        say(&format!("{} {} — last synced {synced}", one.id, one.name));
    }
    if peers.is_empty() {
        say("No paired machine.");
    }
    Ok(EXIT_OK)
}

fn cmd_peer_remove(args: &Args) -> Result<i32> {
    humans_terminal("Removing a paired machine")?;
    let id = args.first("").to_string();
    peer::remove(&paths::home(), &id)?;
    say(&format!("Removed {id}. What it already holds stays on it."));
    Ok(EXIT_OK)
}

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "peer pair" => cmd_peer_pair,
        "peer join" => cmd_peer_join,
        "peer serve" => cmd_peer_serve,
        "peer sync" => cmd_peer_sync,
        "peer list" => cmd_peer_list,
        "peer remove" => cmd_peer_remove,
        _ => return None,
    };
    Some(run(args))
}
