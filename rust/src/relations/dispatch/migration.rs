//! Receiver handoff is explicit. The old node seals permanent retirement to
//! exactly one successor before releasing a verifiable redirect. The same file
//! lets requesters change their routing without learning any other orders.
use super::*;
use crate::team::seal::{self, Signed};
const DOMAIN: &str = "relation-receiver-v1";

#[derive(Serialize, Deserialize)]
struct Transfer {
    team: String,
    project: String,
    epoch: u64,
    receiver: String,
    receiver_key: String,
    sealed: String,
}

#[derive(Serialize, Deserialize)]
struct Records {
    orders: Vec<Order>,
    jobs: Vec<Job>,
}

fn next(old: &Route, requested: u64) -> Result<()> {
    if old.epoch.checked_add(1) != Some(requested) {
        bail!("relations: use the next route epoch");
    }
    Ok(())
}

pub(super) fn export(home: &Path, project: &str, to: &str, epoch: u64) -> Result<Value> {
    let to = team::check_name(to)?;
    let peer = work_peer(home, project, &to)?;
    let me = team::State::load(home)?;
    let archive = team::edit(&file(home), |book: &mut Book| {
        let old = book
            .routes
            .get_mut(project)
            .ok_or_else(|| HarnessError::new("relations: no route to export"))?;
        next(old, epoch)?;
        if !old.frozen
            || old.root.is_none()
            || old.member != me.name
            || old.sign != me.keys.sign_public
            || old.team != me.team
        {
            bail!("relations: freeze the current local receiver before exporting");
        }
        if !old.retired_to.is_empty() && old.retired_to != peer.sign {
            bail!("relations: the receiver has already retired to a different identity");
        }
        let records = Records {
            orders: book
                .incoming
                .iter()
                .filter(|o| o.request.target.project == project)
                .cloned()
                .collect(),
            jobs: book
                .jobs
                .iter()
                .filter(|j| j.target.project == project)
                .cloned()
                .collect(),
        };

        let bytes = serde_json::to_vec(&records).map_err(team::failed)?;
        if bytes.len() > team::BUNDLE {
            bail!("relations: receiver archive is too large");
        }
        let transfer = Transfer {
            team: me.team.clone(),
            project: project.into(),
            epoch,
            receiver: peer.name.clone(),
            receiver_key: peer.sign.clone(),
            sealed: seal::seal(&peer.link, &bytes)?,
        };
        let signed = Signed::of(&me.keys, DOMAIN, &transfer)?;
        old.retired_to = peer.sign.clone();
        Ok(signed)
    })?;
    // Returning or writing a usable handoff before the old book was saved
    // would allow both machines to resume after a crash.
    let dest = team::dir(home).join(format!(
        "receiver-{}-{epoch}.json",
        util::digest(project, 32)
    ));
    team::save(&dest, &archive)?;
    Ok(json!({"project":project,"epoch":epoch,"file":dest,"to":peer.name,"frozen":true}))
}

fn unpack(project: &str, epoch: u64, records: Records, book: &mut Book) -> Result<()> {
    if book.jobs.iter().any(|j| j.target.project == project)
        || book
            .incoming
            .iter()
            .any(|o| o.request.target.project == project)
    {
        bail!("relations: reconcile existing receiver records first");
    }
    for job in &records.jobs {
        if job.target.project != project
            || job.task != format!("T-relation-{}", job.dispatch)
            || !crate::bundle::valid_task_id(&job.task)
            || job.dispatch.len() != 24
            || !job.dispatch.bytes().all(|b| b.is_ascii_hexdigit())
            || book
                .jobs
                .iter()
                // A target can recur after a terminal round. Preserve the
                // source's reservation order, but never duplicate a task id.
                .any(|j| j.task == job.task || j.dispatch == job.dispatch)
        {
            bail!("relations: conflicting work reservation in receiver archive");
        }
        book.jobs.push(job.clone());
    }

    for mut order in records.orders {
        let req = &mut order.request;
        let bound = match &order.task {
            Some(id) => {
                req.kind != "check"
                    && book
                        .jobs
                        .iter()
                        .any(|j| j.target == req.target && j.task == *id)
            }
            None => req.kind == "check",
        };
        if !bound
            || req.target.project != project
            || req.epoch.checked_add(1) != Some(epoch)
            || book.incoming.iter().any(|o| o.request.id == req.id)
            || order.sign.is_empty()
            || team::check_name(&order.from)? != order.from
        {
            bail!("relations: unverifiable order");
        }
        // The old receiver signed the historical mapping. On use,
        // authorized_requester checks the successor's own key or a live
        // grant, keeping orders from departed members inaccessible.
        req.epoch = epoch;
        book.incoming.push(order);
    }
    Ok(())
}

pub(super) fn import(
    home: &Path,
    project: &str,
    from: &str,
    epoch: u64,
    archive: &Path,
) -> Result<Value> {
    let from = team::check_name(from)?;
    let sender = work_peer(home, project, &from)?;
    let me = team::State::load(home)?;
    let info = std::fs::symlink_metadata(archive)?;
    if !info.is_file() || info.len() > 2 * team::BUNDLE as u64 {
        bail!("relations: expected a bounded receiver archive file");
    }
    let signed: Signed = team::load(archive)?;
    let transfer: Transfer = signed.open(&sender.sign, DOMAIN)?;
    if transfer.team != me.team || transfer.project != project || transfer.epoch != epoch {
        bail!("relations: receiver archive for another team, project or epoch");
    }
    team::edit(&file(home), |book: &mut Book| {
        let old = book.route(project)?;
        next(old, epoch)?;
        if old.team != me.team
            || old.member != from
            || old.sign != sender.sign
            || old.root.is_some()
        {
            bail!("relations: handoff must be signed by the authorized former receiver");
        }

        let root = if transfer.receiver == me.name {
            let p = paths::require_project(None, true)?;
            if me.keys.sign_public != transfer.receiver_key
                || super::super::discover::identity(&p) != project
            {
                bail!("relations: wrong receiver identity or target checkout");
            }
            let bytes = seal::open(&me.keys.link, &transfer.sealed, team::BUNDLE)?;
            let records: Records = serde_json::from_slice(&bytes).map_err(team::failed)?;
            unpack(project, epoch, records, book)?;
            Some(util::realpath(&p.root))
        } else {
            // Other requesters only consume the signed redirect.
            if work_peer(home, project, &transfer.receiver)?.sign != transfer.receiver_key {
                bail!("relations: replacement receiver identity no longer matches");
            }
            None
        };
        for w in book
            .outgoing
            .iter_mut()
            .filter(|w| w.request.target.project == project)
        {
            w.request.epoch = epoch;
        }
        let route = Route {
            member: transfer.receiver.clone(),
            sign: transfer.receiver_key,
            team: me.team,
            epoch,
            root,
            frozen: true,
            retired_to: String::new(),
        };
        book.routes.insert(project.to_string(), route);
        Ok(json!({"project":project,"member":transfer.receiver,"epoch":epoch,"frozen":true}))
    })
}

/// Migrating a dispatch ledger is not an implicit transfer of the tasks or
/// their evidence. The project must move work separately via the task workflow.
pub(super) fn verify_jobs(book: &Book, project: &str, root: &Path) -> Result<()> {
    for job in book.jobs.iter().filter(|j| j.target.project == project) {
        let task = tasks::load(&job.task)?;
        if task.id != job.task
            || Path::new(&task.root) != root
            || !task
                .origin
                .contains(&format!("relation-dispatch:{}", job.dispatch))
        {
            bail!("relations: reconcile the existing reserved tasks before resuming receipt");
        }
    }
    Ok(())
}
