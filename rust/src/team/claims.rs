//! The service decides ownership even while the author is away. It holds the
//! public listing and a result fingerprint. Text travels in member envelopes.
use super::*;
use serde_json::json;

#[derive(Serialize, Deserialize)]
struct Claim {
    id: String,
    version: u64,
    task: String,
    title: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    commitment: String,
    deadline: i64,
    author: String,
    author_key: String,
    org: String,
    parked: bool,
    owner: String,
    owner_key: String,
    claimed_at: i64,
    receipt: String,
}

impl Claim {
    // A new member under a recycled name does not inherit a former member's work.
    fn visible(&self, roster: &Roster, me: &Member) -> bool {
        !apart(&self.org, &me.org)
            && roster
                .member(&self.author)
                .is_some_and(|a| a.sign == self.author_key && a.org == self.org)
            && (self.owner.is_empty()
                || roster
                    .member(&self.owner)
                    .is_some_and(|m| m.sign == self.owner_key && !apart(&m.org, &me.org)))
    }

    fn view(&self, at: i64) -> Value {
        let status = if !self.receipt.is_empty() {
            "reported"
        } else if !self.owner.is_empty() {
            "claimed"
        } else if self.parked {
            "parked"
        } else if self.deadline <= at {
            "expired"
        } else {
            "open"
        };
        json!({
            "id": self.id, "version": self.version, "task": self.task, "title": self.title,
            "project": self.project, "commitment": self.commitment,
            "deadline": self.deadline, "author": self.author, "owner": self.owner,
            "claimed_at": self.claimed_at, "status": status, "receipt": self.receipt,
        })
    }
}

fn sentence(input: &Value, field: &str, max: usize) -> Result<String> {
    let raw = text_of(input, field);
    let text = raw.trim();
    if text.is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
        bail!("team: give a single {field} line of up to {max} characters");
    }
    screened(&json!({(field):text}))?;
    Ok(text.to_owned())
}

fn deadline(input: &Value) -> Result<i64> {
    input["deadline"]
        .as_i64()
        .filter(|at| *at > 0)
        .ok_or_else(|| failed("give a claim deadline in Unix seconds"))
}

/// Called under the service's roster lock. Time passing changes only the reminder,
/// never the revision. A late acceptance and a park still compete for one revision.
pub(super) fn resolve(
    home: &Path,
    roster: &Roster,
    me: &Member,
    action: &str,
    input: &Value,
    at: i64,
) -> Result<Value> {
    if roster.expires <= at || roster.member(&me.name) != Some(me) {
        bail!("team: a current membership is required");
    }
    let path = hub::hub_dir(home).join("claims.json");
    let mut rows: Vec<Claim> = load(&path)?;
    if action == "claim_list" {
        let visible: Vec<_> = rows
            .iter()
            .filter(|c| c.visible(roster, me))
            .map(|c| c.view(at))
            .collect();
        return Ok(json!({"now":at,"claims":visible}));
    }
    if action == "claim_publish" {
        let task = text_of(input, "task");
        if !task.starts_with("T-")
            || task.len() < 3
            || task.len() > 160
            || !task
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        {
            bail!("team: invalid task id");
        }
        screened(&json!({"task":task}))?;
        let title = sentence(input, "title", 160)?;
        let project = if text_of(input, "project").is_empty() {
            String::new()
        } else {
            sentence(input, "project", 80)?
        };
        let commitment = text_of(input, "commitment");
        if !commitment.is_empty() && chrono::DateTime::parse_from_rfc3339(&commitment).is_err() {
            bail!("team: expected a delivery time with a timezone");
        }
        let deadline = deadline(input)?;
        if let Some(c) = rows
            .iter()
            .find(|c| c.author_key == me.sign && c.task == task)
        {
            if c.title == title
                && c.project == project
                && c.commitment == commitment
                && c.deadline == deadline
                && c.visible(roster, me)
            {
                return Ok(c.view(at));
            }
            bail!("team: this task was already published");
        }
        if deadline <= at {
            bail!("team: choose a future claim deadline");
        }
        let claim = Claim {
            id: util::random_hex(12)?,
            version: 1,
            task,
            title,
            project,
            commitment,
            deadline,
            author: me.name.clone(),
            author_key: me.sign.clone(),
            org: me.org.clone(),
            parked: false,
            owner: String::new(),
            owner_key: String::new(),
            claimed_at: 0,
            receipt: String::new(),
        };
        let view = claim.view(at);
        rows.push(claim);
        save(&path, &rows)?;
        return Ok(view);
    }
    let id = text_of(input, "id");
    let c = rows
        .iter_mut()
        .find(|c| c.id == id && c.visible(roster, me))
        .ok_or_else(|| failed("claim unavailable"))?;
    let version = input["version"]
        .as_u64()
        .filter(|v| *v > 0)
        .ok_or_else(|| failed("a claim version is required"))?;
    let author = me.sign == c.author_key;
    let owner = me.sign == c.owner_key;
    let receipt = text_of(input, "receipt");
    // Only the identical mutation by the same actor can retry a lost reply.
    if version != c.version {
        let retry = version == c.version - 1
            && match action {
                "claim_take" => owner && c.receipt.is_empty(),
                "claim_result" => owner && !receipt.is_empty() && c.receipt == receipt,
                "claim_park" => author && c.parked,
                "claim_reopen" => {
                    author && !c.parked && c.owner.is_empty() && c.deadline == deadline(input)?
                }
                _ => false,
            };
        if retry {
            return Ok(c.view(at));
        }
        bail!("team: claim changed, refresh before continuing");
    }
    match action {
        "claim_verify" => return Ok(c.view(at)),
        "claim_take" if !author && !c.parked && c.owner.is_empty() => {
            c.owner = me.name.clone();
            c.owner_key = me.sign.clone();
            c.claimed_at = at;
        }
        "claim_park" if author && c.owner.is_empty() && !c.parked => c.parked = true,
        "claim_reopen" if author && c.parked => {
            let until = deadline(input)?;
            if until <= at {
                bail!("team: choose a future claim deadline");
            }
            c.deadline = until;
            c.parked = false;
        }
        "claim_result" if owner && c.receipt.is_empty() && seal::bytes32(&receipt).is_some() => {
            c.receipt = receipt;
        }
        _ => bail!("team: this claim action is not available"),
    }
    c.version += 1;
    let view = c.view(at);
    save(&path, &rows)?;
    Ok(view)
}

// Only the content signed by the actual claimant matches the service's receipt.
// The storage name is computed here, never accepted verbatim from another member.
fn fingerprint(key: &str, id: &str, text: &str) -> String {
    seal::sha(format!("{key}\0{id}\0{text}").as_bytes())
}

fn result_path(home: &Path, receipt: &str) -> PathBuf {
    dir(home)
        .join("claim-results")
        .join(format!("{receipt}.json"))
}

pub(super) fn receive(home: &Path, sender: &Member, body: &Value) -> Result<()> {
    let result = sentence(body, "result", 500)?;
    let receipt = fingerprint(&sender.sign, &text_of(body, "id"), &result);
    save(&result_path(home, &receipt), &result)
}

fn include_result(home: &Path, row: &mut Value) -> Result<()> {
    let receipt = text_of(row, "receipt");
    if receipt.len() == 64 && receipt.bytes().all(|b| b.is_ascii_hexdigit()) {
        let result: String = load(&result_path(home, &receipt))?;
        row["result"] = json!(result);
    }
    Ok(())
}

/// Only a live decision can start a task. Never enqueue the intent to claim.
pub fn desktop(home: &Path, action: &str, input: &Value) -> Result<Value> {
    let state = State::load(home)?;
    let mut request = json!({"id":input["id"],"version":input["version"]});
    let mut report = None;
    match action {
        "claim_list" => request = json!({}),
        "claim_publish" => {
            request = json!({"task":input["task"],"title":sentence(input,"title",160)?,"deadline":deadline(input)?});
            request["project"] = input["project"].clone();
            request["commitment"] = input["commitment"].clone();
            screened(&json!({"task":request["task"]}))?;
        }
        "claim_verify" | "claim_park" | "claim_take" => {}
        "claim_reopen" => request["deadline"] = json!(deadline(input)?),
        "claim_result" => {
            let result = sentence(input, "result", 500)?;
            let id = text_of(input, "id");
            let digest = fingerprint(&state.keys.sign_public, &id, &result);
            request["receipt"] = json!(digest);
            report = Some((digest, json!({"id":id,"result":result})));
        }
        _ => bail!("team: unknown claim action"),
    }
    node::online(home, || {
        let mut reply = node::hub(&state, action, request)?;
        if let Some((digest, body)) = report {
            let path = result_path(home, &digest);
            let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
            if !path.exists() {
                let author = node::member(home, &text_of(&reply, "author"))?;
                for other in node::others(home)? {
                    if !apart(&author.org, &other.org) {
                        node::queue(home, &other.name, "claim.result", body.clone())?;
                    }
                }
                save(&path, &body["result"])?;
            }
            node::nudge(home);
        }
        if let Some(rows) = reply.get_mut("claims").and_then(Value::as_array_mut) {
            for row in rows {
                include_result(home, row)?;
            }
        } else {
            include_result(home, &mut reply)?;
        }
        Ok(reply)
    })
}
