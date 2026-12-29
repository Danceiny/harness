//! Move a team's authority, without moving members' private keys. The new
//! service stages an inert snapshot. Activation requires the old service's
//! signed receipt, written only after its permanent redirect is durable.
use super::*;
use hub::{Hub, Waiting};
use node::Request;
use serde_json::json;
use std::sync::RwLock;
use std::time::Duration;

pub(super) const MOVE: &[u8] = b"harness-team-1 move";
pub(super) static CUTOVER: RwLock<()> = RwLock::new(());

pub(super) fn namespace<'a>(overlay: &'a Overlay, team: &'a str) -> &'a str {
    if overlay.network.is_empty() {
        team
    } else {
        &overlay.network
    }
}

fn file(home: &Path, name: &str) -> PathBuf {
    hub::hub_dir(home).join(name)
}
pub(super) fn retired(home: &Path) -> bool {
    file(home, "redirect.json").exists()
}

#[derive(Serialize, Deserialize)]
struct Archive {
    team: String,
    owner: String,
    authority: String,
    roster: Signed,
    claims: Vec<Value>,
    mail: Vec<Waiting>,
    joins: Vec<hub::Join>,
    transport: String,
}

fn revision(archive: &Archive, target: &str) -> Result<String> {
    Ok(seal::sha(
        &serde_json::to_vec(&(archive, target)).map_err(failed)?,
    ))
}

fn snapshot(home: &Path, hub: &Hub, roster: &Roster) -> Result<Archive> {
    let mut mail: Vec<_> = roster
        .members
        .iter()
        .flat_map(|m| hub::waiting(home, &m.name))
        .map(|(_, w)| w)
        .collect();
    mail.sort_by(|a, b| (&a.to, &a.from, &a.id).cmp(&(&b.to, &b.from, &b.id)));
    Ok(Archive {
        team: hub.team.clone(),
        owner: hub.owner.clone(),
        authority: hub.keys.sign_public.clone(),
        roster: hub.roster.clone(),
        claims: load(&file(home, "claims.json"))?,
        mail,
        joins: hub.joins.clone(),
        transport: hub.overlay.kind.clone(),
    })
}

pub(super) fn source(home: &Path, member: &Member, request: &Request) -> Result<Value> {
    let hub = Hub::load(home)?;
    let roster = hub.roster()?;
    if member.sign != hub.owner || roster.member(&member.name) != Some(member) {
        bail!("team: only the current owner can move this team");
    }
    let to = text_of(&request.body, "target");
    if to == hub.keys.link_public || seal::bytes32(&to).is_none() {
        bail!("team: select a different server");
    }
    let path = file(home, "redirect.json");
    if retired(home) {
        let mut saved: Value = load(&path)?;
        if saved["target"] == to && saved["revision"] == request.body["revision"] {
            if request.op == "migration_finish" {
                saved["active"] = json!(true);
                save(&path, &saved)?;
            }
            return Ok(saved);
        }
        bail!("team: this server has already moved");
    }
    if !roster.live() {
        bail!("team: renew the roster before moving");
    }
    let archive = snapshot(home, &hub, &roster)?;
    let rev = revision(&archive, &to)?;
    if request.op == "migration_snapshot" {
        let out = json!({"revision":rev,"archive":archive});
        if serde_json::to_vec(&out).map_err(failed)?.len() > WIRE - MESSAGE {
            bail!("team: pending data exceeds the migration limit; sync members first");
        }
        return Ok(out);
    }
    if request.op != "migration_freeze" {
        bail!("team: the source has not yet been frozen");
    }
    let codes = &request.body["codes"];
    if request.body["revision"] != rev || roster.members.iter().any(|m| !codes[&m.name].is_string())
    {
        bail!("team: the team changed; check the destination again");
    }
    let receipt = Signed::of(&hub.keys, "move", &rev)?;
    let frozen = json!({"revision":rev,"target":to,"codes":codes,"receipt":receipt});
    save(&path, &frozen)?;
    Ok(frozen)
}

pub(super) fn redirect(home: &Path, member: &Member, op: &str) -> Result<Value> {
    if op == "roster" {
        let frozen: Value = load(&file(home, "redirect.json"))?;
        if frozen["active"] == true {
            return Ok(json!({"redirect":frozen["codes"][&member.name]}));
        }
    }
    bail!("team: the team moved; sync before continuing")
}

#[derive(Serialize, Deserialize)]
struct Destination {
    team: String,
    from: String,
    name: String,
    hub: String,
    link: String,
    overlay: Overlay,
}

fn validate(archive: &Archive, link: &str, hub: &Hub) -> Result<Roster> {
    let roster = Roster::open(&archive.roster, &archive.owner, &archive.team)?;
    if archive.transport != hub.overlay.kind
        || roster.by_link(link).is_none_or(|m| m.sign != archive.owner)
    {
        bail!("team: use the owner's machine and the same transport");
    }
    for item in &archive.mail {
        check_name(&item.to)?;
        check_name(&item.from)?;
        if roster.member(&item.to).is_none()
            || item.id.len() != 24
            || !item.id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            bail!("team: invalid mailbox entry");
        }
    }
    Ok(roster)
}

pub(super) fn target(home: &Path, link: &str, request: &Request) -> Result<Value> {
    let body = &request.body;
    let mut hub = Hub::load(home)?;
    let rev = text_of(body, "revision");
    let staged = file(home, "staged.json");
    if request.op == "activate" {
        let saved: Value = load(&staged)?;
        if saved["revision"] != rev || saved["link"] != link || retired(home) {
            bail!("team: check this server first");
        }
        if !hub.owner.is_empty() {
            if hub.owner == saved["archive"]["owner"] && hub.team == saved["archive"]["team"] {
                return Ok(json!({"revision":rev}));
            }
            bail!("team: the destination is in use");
        }
        let archive: Archive = serde_json::from_value(saved["archive"].clone()).map_err(failed)?;
        validate(&archive, link, &hub)?;
        let receipt: Signed = serde_json::from_value(body["receipt"].clone()).map_err(failed)?;
        if receipt.open::<String>(&archive.authority, "move")? != rev
            || revision(&archive, &hub.keys.link_public)? != rev
        {
            bail!("team: inconsistent migration receipt");
        }
        for item in &archive.mail {
            let name = if item.slot == "summary" {
                format!("summary-{}.json", item.from)
            } else {
                format!("{}-{}.json", item.from, item.id)
            };
            save(&hub::mailbox(home, &item.to).join(name), item)?;
        }
        save(&file(home, "claims.json"), &archive.claims)?;
        hub.overlay.network = hub.team;
        hub.team = archive.team;
        hub.owner = archive.owner;
        hub.roster = archive.roster;
        hub.joins = archive.joins;
        hub.claim.clear();
        save(&file(home, "hub.json"), &hub)?;
        return Ok(json!({"revision":rev}));
    }
    if !hub.owner.is_empty()
        || hub.claim.is_empty()
        || !seal::same(&hub.claim, &seal::sha(text_of(body, "secret").as_bytes()))
    {
        bail!("team: supply the claim of an unowned destination");
    }
    if staged.exists() && load::<Value>(&staged)?["link"] != link {
        bail!("team: another owner is staging a move here");
    }
    let archive: Archive = serde_json::from_value(body["archive"].clone()).map_err(failed)?;
    let roster = validate(&archive, link, &hub)?;
    if !roster.live() || revision(&archive, &hub.keys.link_public)? != rev {
        bail!("team: inconsistent migration snapshot");
    }
    if request.op == "probe" {
        save(&file(home, "preflight.json"), &rev)?;
        return Ok(
            json!({"revision":rev,"members":roster.members.len(),"claims":archive.claims.len(),"pending":archive.mail.len()}),
        );
    }
    if request.op != "stage" {
        bail!("team: unknown migration operation");
    }
    let mut routes = BTreeMap::new();
    for member in &roster.members {
        let mut overlay = hub::issue(home, &mut hub, &member.name, overlay::CREDENTIAL_DAYS * DAY)?;
        overlay.network = hub.team.clone();
        let route = Destination {
            team: archive.team.clone(),
            from: text_of(body, "from"),
            name: member.name.clone(),
            hub: hub.addr.clone(),
            link: hub.keys.link_public.clone(),
            overlay,
        };
        routes.insert(
            member.name.clone(),
            seal::seal(&member.link, &serde_json::to_vec(&route).map_err(failed)?)?,
        );
    }
    save(&file(home, "hub.json"), &hub)?;
    save(
        &staged,
        &json!({"link":link,"archive":archive,"revision":rev}),
    )?;
    let staged_copy: Value = load(&staged)?;
    let restored: Archive =
        serde_json::from_value(staged_copy["archive"].clone()).map_err(failed)?;
    if revision(&restored, &hub.keys.link_public)? != rev {
        bail!("team: the staged copy did not verify");
    }
    Ok(json!({"revision":rev,"routes":routes}))
}

fn address(overlay: &Overlay, hub: &str) -> String {
    if overlay.endpoint.is_empty() {
        hub.to_owned()
    } else {
        overlay.endpoint.clone()
    }
}

pub(super) fn recover(home: &Path, code: &str) -> Result<Value> {
    let state = State::load(home)?;
    let signed: Signed = serde_json::from_str(code).map_err(failed)?;
    let sealed: String = signed.open(&state.owner, "redirect")?;
    let route: Destination =
        serde_json::from_slice(&seal::open(&state.keys.link, &sealed, MESSAGE)?).map_err(failed)?;
    if route.team != state.team
        || route.name != state.name
        || route.overlay.kind != state.overlay.kind
    {
        bail!("team: this recovery code is for another membership");
    }
    State::edit(home, |current| {
        if current.hub_link == route.link {
            return Ok(());
        }
        if current.hub_link != route.from || current.keys.link_public != state.keys.link_public {
            bail!("team: this recovery code is stale");
        }
        current.hub = route.hub.clone();
        current.hub_link = route.link.clone();
        current.overlay = Overlay {
            socks: current.overlay.socks,
            rpc: current.overlay.rpc,
            listen: current.overlay.listen,
            ..route.overlay.clone()
        };
        Ok(())
    })?;
    Ok(json!({"status":"moved","address":address(&route.overlay,&route.hub)}))
}

fn contact(
    home: &Path,
    state: &State,
    target: &Invitation,
    work: impl FnOnce(&State) -> Result<Value>,
) -> Result<Value> {
    let mut remote = State {
        team: target.team.clone(),
        hub: target.hub.clone(),
        hub_link: target.hub_link.clone(),
        overlay: target.overlay.clone(),
        ..state.clone()
    };
    if remote.overlay.kind == overlay::DIRECT {
        let addr: std::net::SocketAddr = remote.hub.parse().map_err(failed)?;
        if !addr.ip().is_loopback() || addr.port() == 0 {
            bail!("team: direct pairing requires a service address");
        }
        return work(&remote);
    }
    if remote.overlay.kind != overlay::EASYTIER {
        bail!("team: unsupported transport");
    }
    overlay::endpoint(&remote.overlay.endpoint)?;
    overlay::ports(&mut remote.overlay)?;
    let scratch = util::TempDir::new("team-target-")?;
    private_dir(&dir(scratch.path()))?;
    std::os::unix::fs::symlink(overlay::bin_dir(home), overlay::bin_dir(scratch.path()))?;
    let _running = node::start_overlay(scratch.path(), &remote)?;
    if !node::settle(&remote, Duration::from_secs(20)) {
        bail!("team: destination unreachable");
    }
    work(&remote)
}

fn send(remote: &State, op: &str, body: Value) -> Result<Value> {
    node::call(remote, MOVE, &remote.hub, &remote.hub_link, op, body)
}

pub fn desktop(home: &Path, action: &str, input: &Value) -> Result<Value> {
    let state = State::load(home)?;
    if action == "migration_recover" {
        return recover(home, &text_of(input, "code"));
    }
    if !state.is_owner() {
        bail!("team: only the owner can move this team");
    }
    let history = dir(home).join("migration.json");
    let saved: Value = load(&history)?;
    if action == "migration_status" {
        if saved["target"] == state.hub_link {
            return Ok(saved["view"].clone());
        }
        return Ok(
            json!({"status":"current","address":address(&state.overlay,&state.hub),"recovery":[]}),
        );
    }
    if !matches!(action, "migration_check" | "migration_commit") {
        bail!("team: unknown migration action");
    }
    let target = Invitation::decode(&text_of(input, "target"))?;
    if !target.claim
        || target.overlay.kind != state.overlay.kind
        || target.hub_link == state.hub_link
    {
        bail!("team: choose a new, unclaimed service on the same transport");
    }
    let address = address(&target.overlay, &target.hub);
    node::online(home, || {
        contact(home, &state, &target, |remote| {
            let requested = text_of(input, "revision");
            let mut snapshot = node::hub(
                &state,
                "migration_snapshot",
                json!({"target":target.hub_link,"revision":requested}),
            )?;
            let rev = text_of(&snapshot, "revision");
            let frozen = if snapshot["receipt"].is_object() {
                snapshot
            } else {
                snapshot["secret"] = json!(target.secret);
                snapshot["from"] = json!(state.hub_link);
                if action == "migration_check" {
                    let mut checked = send(remote, "probe", snapshot)?;
                    checked["address"] = json!(address);
                    return Ok(checked);
                }
                if rev != requested || rev.is_empty() {
                    bail!("team: the team changed; check the destination again");
                }
                let stage = send(remote, "stage", snapshot)?;
                if stage["revision"] != rev {
                    bail!("team: destination did not confirm this snapshot");
                }
                let mut codes = BTreeMap::new();
                for (name, route) in stage["routes"]
                    .as_object()
                    .ok_or_else(|| failed("missing routes"))?
                {
                    let signed = Signed::of(&state.keys, "redirect", route)?;
                    codes.insert(name, serde_json::to_string(&signed).map_err(failed)?);
                }
                node::hub(
                    &state,
                    "migration_freeze",
                    json!({"target":target.hub_link,"revision":rev,"codes":codes}),
                )?
            };
            let deployed = send(
                remote,
                "activate",
                json!({"revision":rev,"receipt":frozen["receipt"]}),
            )?;
            if deployed["revision"] != rev {
                bail!("team: activation not confirmed; retry switching");
            }
            // Keep the old address read-only between the cut and activation. In
            // particular the owner's background sync must not redirect a retry.
            node::hub(
                &state,
                "migration_finish",
                json!({"target":target.hub_link,"revision":rev}),
            )?;
            let recovery: Vec<_> = frozen["codes"]
                .as_object()
                .ok_or_else(|| failed("missing recovery codes"))?
                .iter()
                .map(|(name, code)| json!({"name":name,"code":code}))
                .collect();
            let view = json!({"status":"moved","address":address,"recovery":recovery});
            save(&history, &json!({"target":target.hub_link,"view":view}))?;
            recover(home, &text_of(&frozen["codes"], &state.name))?;
            Ok(view)
        })
    })
}
