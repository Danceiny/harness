//! Direct, member-to-member replication. Each source replaces only its own authorized
//! view for a project. Neither peer summaries nor an offline mailbox are a graph store.
//! Network I/O is left to the existing team listener. Hooks only use `visible`.
use super::*;
use crate::relations::Fact;

pub(super) const KIND: &str = "relations.v1";
const REFRESH: i64 = 3600;

#[derive(Default, Deserialize, Serialize)]
struct Grant {
    project: String,
    name: String,
    org: String,
    sign: String,
    link: String,
    mode: String,
    generation: String,
    since: i64,
    // Outbound state. Changing a grant invalidates its queued disclosures.
    revision: u64,
    last: i64,
    digest: String,
    withdraw: bool,
    // The latest view received directly from this source, including empty views.
    received: u64,
    expires: i64,
    facts: Vec<Fact>,
}

impl Grant {
    fn reads(&self) -> bool {
        matches!(self.mode.as_str(), "view" | "both" | "all")
    }
    fn shares(&self) -> bool {
        matches!(self.mode.as_str(), "share" | "both" | "all")
    }
    fn works(&self) -> bool {
        matches!(self.mode.as_str(), "work" | "all")
    }
    fn matches(&self, peer: &Member, project: &str) -> bool {
        self.project == project
            && self.name == peer.name
            && self.org == peer.org
            && self.sign == peer.sign
            && self.link == peer.link
    }
}

fn path(home: &Path) -> PathBuf {
    dir(home).join("relations.json")
}

pub(super) fn peer<'a>(state: &State, roster: &'a Roster, name: &str) -> Option<&'a Member> {
    let me = roster.member(&state.name)?;
    let other = roster.member(name)?;
    (roster.live()
        && me.sign == state.keys.sign_public
        && !me.org.trim().is_empty()
        && me.org == other.org
        && me.name != other.name
        && !other.sign.is_empty()
        && !other.link.is_empty())
    .then_some(other)
}

fn refused() -> HarnessError {
    failed("no current relation permission for this member and project")
}

/// Only the human-facing configuration command calls this. Reusing a member name
/// after removal does not give the replacement the old member's grant.
pub(crate) fn configure(home: &Path, project: &str, member: &str, mode: &str) -> Result<()> {
    if !matches!(mode, "off" | "view" | "share" | "both" | "work" | "all") {
        bail!("team: choose view, share, both, work, all or off");
    }
    if project.trim().is_empty() || project.len() > 1024 || project.chars().any(char::is_control) {
        bail!("team: a project identity is required");
    }
    let name = check_name(member)?;
    let state = State::load(home)?;
    let who = if mode == "off" {
        // A local revocation must remain possible with a stale roster.
        None
    } else {
        let roster = live_roster(home, &state)?;
        Some(peer(&state, &roster, &name).ok_or_else(refused)?.clone())
    };
    edit(&path(home), |grants: &mut Vec<Grant>| {
        let g = if let Some(index) = grants
            .iter()
            .position(|g| g.name == name && g.project == project)
        {
            &mut grants[index]
        } else {
            if who.is_none() {
                return Ok(());
            }
            grants.push(Grant::default());
            grants.last_mut().expect("just pushed")
        };
        if let Some(m) = who {
            if !g.matches(&m, project) {
                *g = Grant {
                    project: project.into(),
                    name: m.name,
                    org: m.org,
                    sign: m.sign,
                    link: m.link,
                    ..Grant::default()
                };
            }
        }
        if g.mode == mode {
            return Ok(());
        }
        let shared = g.shares();
        g.mode = mode.into();
        g.generation = util::random_hex(12)?;
        g.since = now();
        g.last = 0;
        g.withdraw = (shared || g.withdraw) && !g.shares();
        if !g.reads() {
            g.facts.clear();
            g.expires = 0;
        }
        Ok(())
    })
}

/// Local view only. Never combine this cache into the local publisher's observations.
pub(crate) fn visible(home: &Path) -> Result<Vec<Fact>> {
    if !path(home).is_file() {
        return Ok(Vec::new());
    }
    let state = State::load(home)?;
    let Ok(roster) = live_roster(home, &state) else {
        // An offline or removed member retains access to their own local work.
        return Ok(Vec::new());
    };
    let grants: Vec<Grant> = load(&path(home))?;
    Ok(grants
        .into_iter()
        .filter(|g| {
            g.reads()
                && g.expires > now()
                && peer(&state, &roster, &g.name).is_some_and(|m| g.matches(m, &g.project))
        })
        .flat_map(|g| g.facts)
        .collect())
}

#[derive(Serialize, Deserialize)]
struct Packet {
    project: String,
    org: String,
    receiver: String,
    generation: String,
    expires: i64,
    content: Content,
}

#[derive(Serialize, Deserialize)]
enum Content {
    Snapshot { revision: u64, facts: Vec<Fact> },
    Work(Value),
}

fn queue(home: &Path, g: &Grant, expires: i64, content: Content) -> Result<()> {
    let packet = Packet {
        project: g.project.clone(),
        org: g.org.clone(),
        receiver: g.sign.clone(),
        generation: g.generation.clone(),
        expires,
        content,
    };
    let body = serde_json::to_value(&packet).map_err(failed)?;
    node::queue_until(home, &g.name, KIND, body, expires)?;
    Ok(())
}

fn work_grant(home: &Path, project: &str, name: &str) -> Result<(Member, Grant)> {
    let state = State::load(home)?;
    let roster = live_roster(home, &state)?;
    let who = peer(&state, &roster, &check_name(name)?).ok_or_else(refused)?;
    let grants: Vec<Grant> = load(&path(home))?;
    let g = grants
        .into_iter()
        .find(|g| g.matches(who, project) && g.works())
        .ok_or_else(refused)?;
    Ok((who.clone(), g))
}

pub(crate) fn work_peer(home: &Path, project: &str, name: &str) -> Result<Member> {
    work_grant(home, project, name).map(|(m, _)| m)
}

/// Dispatch owns durable intent and application receipts. The outbox owns transport only.
pub(crate) fn send(home: &Path, to: &str, project: &str, body: Value) -> Result<()> {
    let (_, grant) = work_grant(home, project, to)?;
    queue(home, &grant, now() + WAIT_DAYS * DAY, Content::Work(body))
}

/// Run once explicitly or automatically when the view changes. An empty snapshot is
/// meaningful: the recipient must drop any formerly advertised facts for this grant.
pub(crate) fn sync(home: &Path) -> Result<()> {
    publish(home, true)
}

pub(super) fn tend(home: &Path) -> Result<()> {
    crate::relations::dispatch::tend(home).and(publish(home, false))
}

fn view(facts: &[Fact], project: &str) -> Vec<Fact> {
    facts
        .iter()
        .filter(|f| f.subject == project && f.visibility == "shared")
        .cloned()
        .map(|mut f| {
            f.task.clear();
            f.evidence.clear();
            f.owner.clear();
            f
        })
        .collect()
}

fn publish(home: &Path, force: bool) -> Result<()> {
    let file = path(home);
    if !file.is_file() {
        return Ok(());
    }
    let state = State::load(home)?;
    let roster = live_roster(home, &state)?;
    let _guard = util::locked(&file, util::LOCK_TIMEOUT)?;
    let mut grants: Vec<Grant> = load(&file)?;
    if !grants.iter().any(|g| g.shares() || g.withdraw) {
        return Ok(());
    }
    let facts = crate::relations::shared(home)?;
    let mut changed = false;
    let mut error = None;
    for g in &mut grants {
        if !g.shares() && !g.withdraw {
            continue;
        }
        if !peer(&state, &roster, &g.name).is_some_and(|who| g.matches(who, &g.project)) {
            continue;
        }
        let rows = if g.shares() {
            view(&facts, &g.project)
        } else {
            vec![]
        };
        let digest = seal::sha(&serde_json::to_vec(&rows).map_err(failed)?);
        if !force && g.digest == digest && now() - g.last < REFRESH && !g.withdraw {
            continue;
        }
        let revision = g.revision.saturating_add(1);
        let snapshot = Content::Snapshot {
            revision,
            facts: rows,
        };
        if let Err(e) = queue(home, g, (now() + DAY).min(roster.expires), snapshot) {
            error = Some(e);
            continue;
        }
        g.revision = revision;
        g.last = now();
        g.digest = digest;
        g.withdraw = false;
        changed = true;
    }
    if changed {
        save(&file, &grants)?;
    }
    if let Some(e) = error {
        return Err(e);
    }
    Ok(())
}

// A queued snapshot can outlive the user's grant, the record, or the peer identity.
// Check all three again just before a direct send, including retries from the outbox.
pub(super) fn outbound(home: &Path, to: &Member, signed: &Signed) -> Result<bool> {
    let state = State::load(home)?;
    let roster = live_roster(home, &state)?;
    let envelope: Envelope = signed.open(&state.keys.sign_public, "envelope")?;
    if envelope.team != state.team
        || envelope.from != state.name
        || envelope.to != to.name
        || peer(&state, &roster, &to.name) != Some(to)
    {
        return Ok(false);
    }
    let packet: Packet = serde_json::from_value(envelope.body).map_err(failed)?;
    if packet.receiver != to.sign || packet.org != to.org || packet.expires <= now() {
        return Ok(false);
    }
    // Publish stages the envelope before saving the revision. Wait until both
    // are present, otherwise a concurrent flush could discard the new envelope.
    let _guard = util::locked(&path(home), util::LOCK_TIMEOUT)?;
    let grants: Vec<Grant> = load(&path(home))?;
    let Some(g) = grants
        .iter()
        .find(|g| g.matches(to, &packet.project) && g.generation == packet.generation)
    else {
        return Ok(false);
    };
    Ok(match packet.content {
        Content::Work(body) => {
            g.works()
                && crate::relations::dispatch::outbound(home, &to.name, &packet.project, &body)?
        }
        Content::Snapshot { revision, facts } => {
            revision == g.revision
                && (facts.is_empty()
                    || (g.shares()
                        && facts == view(&crate::relations::shared(home)?, &packet.project)))
        }
    })
}

pub(super) fn receive(home: &Path, from: &Member, envelope: &Envelope) -> Result<()> {
    let state = State::load(home)?;
    let roster = live_roster(home, &state)?;
    let packet: Packet = serde_json::from_value(envelope.body.clone()).map_err(failed)?;
    if packet.receiver != state.keys.sign_public
        || packet.org != from.org
        || packet.expires <= now()
        || peer(&state, &roster, &from.name) != Some(from)
    {
        return Err(refused());
    }
    let project = &packet.project;
    match packet.content {
        Content::Work(body) => {
            let (_, grant) = work_grant(home, project, &from.name)?;
            if envelope.at < grant.since {
                return Err(refused());
            }
            crate::relations::dispatch::receive(home, &from.name, project, &body)
        }
        Content::Snapshot {
            revision,
            mut facts,
        } => {
            if packet.expires > envelope.at + DAY
                || revision == 0
                || facts.iter().any(|f| {
                    f.subject != *project
                        || f.visibility != "shared"
                        || !f.evidence.is_empty()
                        || !f.task.is_empty()
                        || f.status != "active"
                        || !f.subject.starts_with("git:")
                        || !f.object.starts_with("git:")
                        || [
                            &f.id,
                            &f.object,
                            &f.component,
                            &f.target_component,
                            &f.kind,
                            &f.resource,
                            &f.detail,
                            &f.confidence,
                            &f.origin,
                            &f.observed,
                            &f.version,
                            &f.environment,
                        ]
                        .iter()
                        .any(|s| s.len() > 512 || s.chars().any(char::is_control))
                })
            {
                return Err(refused());
            }
            screened(&envelope.body)?;
            for f in &mut facts {
                f.owner = from.name.clone();
                f.visibility = "received".into();
            }
            edit(&path(home), |grants: &mut Vec<Grant>| {
                let g = grants
                    .iter_mut()
                    .find(|g| g.matches(from, project) && g.reads())
                    .ok_or_else(refused)?;
                if envelope.at < g.since {
                    return Err(refused());
                }
                if revision > g.received {
                    g.expires = packet.expires.min(roster.expires);
                    g.received = revision;
                    g.facts = facts;
                }
                Ok(())
            })
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
