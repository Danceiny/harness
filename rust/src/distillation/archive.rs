//! One archive per authorized organization and project. The owner commits this
//! entire value atomically and verifies permissions before each read or write.
use crate::util::digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

mod extract;
pub(super) use extract::{questions, Span};

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Event {
    pub host: String,
    pub source_scope: String,
    pub message_id: String,
    pub revision: String,
    pub actor: String,
    pub kind: String,
    pub body: String,
    pub decision: String,
    pub root: String,
    pub policy_rev: String,
    pub observed_at: i64,
    // Adapters without a stable source ID must supply their local nonce
    // and explicitly set stable=false before persisting the outbox entry.
    #[serde(default = "explicit_id")]
    pub stable: bool,
    pub task: String,
    pub parent: String,
    pub session: String,
    pub turn: String,
    pub answer: String,
    pub relation: String,
    pub fidelity: String,
    pub item_no: Option<u64>,
    pub occurred_at: Option<i64>,
    pub available_at: Option<i64>,
    pub source_seq: Option<u64>,
    /// Subsecond local observation only. Never manufacture a host sequence.
    pub observed_nanos: Option<u32>,
    /// Byte offset in the source, present only for authorized fragments.
    pub source_start: Option<usize>,
}

fn explicit_id() -> bool {
    true
}

// Use unambiguous tuple encodings even if a source ID contains a separator.
fn id(parts: impl Serialize) -> String {
    digest(
        &serde_json::to_string(&parts).expect("archive key tuple"),
        40,
    )
}

impl Event {
    fn source(&self) -> String {
        id((&self.host, &self.source_scope, &self.message_id))
    }

    pub(super) fn key(&self) -> String {
        let range = self.source_start.map(|start| (start, self.body.len()));
        id((self.source(), &self.revision, range, &self.policy_rev))
    }

    fn visible_at(&self) -> i64 {
        self.observed_at
            .max(self.available_at.unwrap_or(self.observed_at))
    }

    pub(super) fn questions(&self) -> Vec<Span> {
        if self.actor == "user"
            && !matches!(
                self.kind.as_str(),
                "gap" | "selection" | "reminder" | "system" | "quote" | "code" | "paraphrase"
            )
        {
            questions(&self.body)
        } else {
            Vec::new()
        }
    }

    // Edits get new revisions. Changing a grant cannot change the original
    // bytes shared by two fragments of the same revision.
    fn compatible(&self, other: &Self) -> bool {
        if self.root != other.root || self.stable != other.stable {
            return false;
        }
        if self.revision != other.revision {
            return true;
        }
        if self.actor != other.actor || self.kind != other.kind {
            return false;
        }
        if self.source_start.is_none() && other.source_start.is_none() {
            return self.body == other.body;
        }
        let a = self.source_start.unwrap_or(0);
        let b = other.source_start.unwrap_or(0);
        let end_a = a + self.body.len();
        let end_b = b + other.body.len();
        if (self.source_start.is_none() && end_b > end_a)
            || (other.source_start.is_none() && end_a > end_b)
        {
            return false;
        }
        let start = a.max(b);
        let end = end_a.min(end_b);
        start >= end
            || self.body.as_bytes()[start - a..end - a] == other.body.as_bytes()[start - b..end - b]
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Receipt {
    pub event_key: String,
    pub digest: String,
    pub archive_ref: String,
    pub committed_at: i64,
    pub policy_rev: String,
    pub state: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    event: Event,
    receipt: Receipt,
    questions: Vec<Span>,
    sequence: u64,
}

impl Entry {
    // A delayed uploader sees receipt order, not conversation order. If
    // the host supplies no ordering within a second, omit ambiguous peers.
    fn known_before(&self, question: &Self) -> bool {
        let (a, b) = (&self.event, &question.event);
        if !self.same_context(question) {
            // Verifier evidence is scoped explicitly to the decision.
            return a.kind == "evidence"
                && a.actor == "verifier"
                && a.decision == b.decision
                && a.visible_at() < b.visible_at();
        }
        if a.visible_at() != b.visible_at() {
            return a.visible_at() < b.visible_at();
        }
        if let (Some(x), Some(y)) = (a.source_seq, b.source_seq) {
            return x < y;
        }
        a.source_seq.is_none()
            && b.source_seq.is_none()
            && a.visible_at() == a.observed_at
            && b.visible_at() == b.observed_at
            && matches!((a.observed_nanos, b.observed_nanos), (Some(x), Some(y)) if x < y)
    }

    fn same_context(&self, other: &Self) -> bool {
        let (a, b) = (&self.event, &other.event);
        a.task == b.task
            && a.source_scope == b.source_scope
            && a.host == b.host
            && a.session == b.session
            && self.receipt.event_key != other.receipt.event_key
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub(super) struct Archive {
    entries: BTreeMap<String, Entry>,
    sequence: u64,
    withdrawn: BTreeSet<String>,
    // Keep opaque source keys and coverage gaps even after erasing bodies.
    retired: BTreeSet<String>,
    missing: BTreeMap<String, i64>,
}

impl Archive {
    pub(super) fn blocked(&self, root: &str) -> bool {
        self.withdrawn.contains(root)
    }

    pub(super) fn withdraw(&mut self, root: &str) {
        self.withdrawn.insert(root.to_owned());
        self.entries.retain(|_, entry| {
            let e = &entry.event;
            if e.root != root {
                return true;
            }
            self.retired.insert(e.source());
            self.missing
                .entry(id(&e.decision))
                .and_modify(|since| *since = (*since).min(e.visible_at()))
                .or_insert(e.visible_at());
            false
        });
    }

    pub(super) fn question_spans(&self) -> impl Iterator<Item = (&Event, &[Span])> {
        self.entries.values().filter_map(|entry| {
            let e = &entry.event;
            (!entry.questions.is_empty() && e.kind != "gap" && !self.blocked(&e.root))
                .then_some((e, entry.questions.as_slice()))
        })
    }

    // Each local file owns one distinct root. Joining these doesn't need
    // another extraction or a quadratic search for duplicate deliveries.
    pub(super) fn append_source(&mut self, other: Self) {
        for (key, mut entry) in other.entries {
            self.sequence += 1;
            entry.sequence = self.sequence;
            self.entries.insert(key, entry);
        }
    }

    pub(super) fn events(&self) -> impl Iterator<Item = &Event> {
        self.entries
            .values()
            .map(|entry| &entry.event)
            .filter(|e| e.kind != "gap" && !self.blocked(&e.root))
    }

    pub(super) fn receive(&mut self, mut event: Event, now: i64) -> Result<Receipt, String> {
        if [
            &event.host,
            &event.source_scope,
            &event.message_id,
            &event.revision,
            &event.root,
            &event.policy_rev,
            &event.kind,
            &event.decision,
        ]
        .iter()
        .any(|v| v.trim().is_empty())
        {
            return Err("incomplete event identity".into());
        }
        if event.observed_nanos.is_some_and(|n| n >= 1_000_000_000) {
            return Err("invalid observation time".into());
        }
        let source = event.source();
        if self.blocked(&event.root) || self.retired.contains(&source) {
            return Err("source withdrawn".into());
        }
        if event.kind == "gap" {
            if !event.body.is_empty() || event.source_start.is_some() {
                return Err("gap must have no body".into());
            }
            event.fidelity = "missing".into();
        } else {
            if matches!(event.actor.trim(), "" | "unknown") || event.body.is_empty() {
                return Err("missing source or content".into());
            }
            if event.fidelity.is_empty() {
                event.fidelity = if event.source_start.is_some() {
                    "fragment"
                } else {
                    "original"
                }
                .into();
            }
            if (event.fidelity == "fragment") != event.source_start.is_some()
                || !matches!(
                    event.fidelity.as_str(),
                    "original" | "fragment" | "transformed" | "truncated"
                )
                || event
                    .source_start
                    .is_some_and(|n| n.checked_add(event.body.len()).is_none())
            {
                return Err("invalid event fidelity or fragment range".into());
            }
        }
        let key = event.key();
        // A retry may have a different delivery time. Preserve the first
        // observation and all of its metadata, even on out-of-order delivery.
        for stored in self.entries.values() {
            let e = &stored.event;
            if e.message_id == event.message_id
                && e.host == event.host
                && e.source_scope == event.source_scope
                && !event.compatible(e)
            {
                return Err("source content conflict".into());
            }
        }
        let hash = digest(&event.body, 40);
        if let Some(stored) = self.entries.get(&key) {
            if stored.receipt.digest != hash
                || stored.event.body != event.body
                || stored.event.decision != event.decision
                || stored.event.task != event.task
            {
                return Err("archive key conflict".into());
            }
            return Ok(stored.receipt.clone());
        }
        let receipt = Receipt {
            event_key: key.clone(),
            digest: hash,
            archive_ref: id((&key, &event.root)),
            committed_at: now,
            policy_rev: event.policy_rev.clone(),
            state: if event.kind == "gap" {
                "gap"
            } else {
                "committed"
            }
            .into(),
        };
        let questions = event.questions();
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("event sequence exhausted")?;
        self.entries.insert(
            key,
            Entry {
                event,
                questions,
                sequence: self.sequence,
                receipt: receipt.clone(),
            },
        );
        Ok(receipt)
    }

    pub(super) fn receipt(&self, key: &str) -> Option<&Receipt> {
        let entry = self.entries.get(key)?;
        let e = &entry.event;
        (!self.blocked(&e.root)
            && e.key() == key
            && entry.receipt.event_key == key
            && entry.receipt.digest == digest(&e.body, 40))
        .then_some(&entry.receipt)
    }

    #[cfg(test)]
    fn snapshot(&self, decision: &str, cutoff: i64) -> Value {
        self.snapshot_filtered(decision, cutoff, None, |_| true)
    }

    pub(super) fn snapshot_filtered(
        &self,
        decision: &str,
        cutoff: i64,
        through: Option<&str>,
        allowed: impl Fn(&Event) -> bool,
    ) -> Value {
        let anchor = through
            .and_then(|key| self.entries.get(key))
            .filter(|entry| {
                let e = &entry.event;
                e.decision == decision
                    && e.visible_at() <= cutoff
                    && e.actor == "user"
                    && !self.blocked(&e.root)
                    && allowed(e)
            });
        if through.is_some() && anchor.is_none() {
            return Value::Null;
        }
        let cutoff = anchor.map_or(cutoff, |q| q.event.visible_at());
        let mut gaps = BTreeSet::new();
        if self
            .missing
            .get(&id(decision))
            .is_some_and(|at| *at <= cutoff)
        {
            gaps.insert("withdrawn");
        }
        let mut scope = Vec::new();
        let mut items = Vec::new();
        for entry in self.entries.values() {
            let e = &entry.event;
            if e.decision != decision || e.visible_at() > cutoff {
                continue;
            }
            if let Some(q) = anchor {
                if entry.receipt.event_key != q.receipt.event_key && !entry.known_before(q) {
                    continue;
                }
            }
            let visible = !self.blocked(&e.root) && e.kind != "gap" && allowed(e);
            scope.push((entry, visible));
            if visible {
                items.push(entry);
            } else {
                gaps.insert("missing");
            }
        }
        items.sort_by_key(|entry| {
            let e = &entry.event;
            (
                e.visible_at(),
                e.source_seq,
                e.observed_nanos,
                e.source_start,
                entry.sequence,
            )
        });
        let mut stable = BTreeSet::new();
        let mut events = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let e = &item.event;
            if matches!(e.actor.as_str(), "user" | "assistant" | "selection") && e.stable {
                stable.insert(e.source());
            } else if !e.stable {
                gaps.insert("unstable_id");
            }
            // Resolve before filtering. Hiding one revision must never make
            // an ambiguous reference appear to identify a different one.
            let reference = |target: &str| {
                if target.is_empty() {
                    return None;
                }
                let mut found = scope.iter().filter(|(p, _)| {
                    item.same_context(p)
                        && (item.questions.is_empty() || p.known_before(item))
                        && (p.event.message_id == target || p.receipt.event_key == target)
                });
                match (found.next(), found.next()) {
                    (Some((p, true)), None) => Some(&p.receipt.event_key),
                    _ => None,
                }
            };
            let parent = reference(&e.parent);
            let answer = reference(&e.answer);
            let mut row = json!(e);
            if (!e.parent.is_empty() && parent.is_none())
                || (!e.answer.is_empty() && answer.is_none())
            {
                gaps.insert("missing");
                for key in ["parent", "answer", "relation", "item_no"] {
                    row[key] = Value::Null;
                }
            }
            row["key"] = json!(item.receipt.event_key);
            row["questions"] = json!(item.questions);
            row["parent_ref"] = json!(parent);
            row["answer_ref"] = json!(answer);
            row["possible_duplicate"] = json!(
                !e.stable
                    && items
                        .iter()
                        .filter(|other| item.same_context(other))
                        .any(|p| !p.event.stable && p.receipt.digest == item.receipt.digest)
            );
            // Snapshot material for each question excludes later results,
            // even when a later query requests the entire decision chain.
            if !item.questions.is_empty() {
                row["visible_refs"] = json!(items[..i]
                    .iter()
                    .filter(|p| p.known_before(item))
                    .map(|p| &p.receipt.event_key)
                    .collect::<Vec<_>>());
            }
            events.push(row);
        }
        json!({"decision": decision, "as_of": cutoff, "events": events, "gaps": gaps,
            "exact_messages": stable.len()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, body: &str) -> Event {
        Event {
            host: "fixture".into(),
            source_scope: "account".into(),
            message_id: id.into(),
            revision: "1".into(),
            actor: "user".into(),
            kind: "prompt".into(),
            body: body.into(),
            decision: "order".into(),
            root: id.into(),
            policy_rev: "1".into(),
            observed_at: 2,
            stable: true,
            ..Event::default()
        }
    }

    #[test]
    fn preserves_long_input_and_extracts_only_direct_questions() {
        let body = format!("{} 🧾\r\n  第一次呢？  Why twice? \n> Why?\n「确定吗？」\n`q?`\n~~~\nwhy?\n~~~\n<system-reminder>why?</system-reminder>", "字".repeat(4001));
        let mut event = message("q", &body);
        let mut archive = Archive::default();
        archive.receive(event.clone(), 4).unwrap();
        let snapshot = archive.snapshot("order", 4);
        let row = &snapshot["events"][0];
        assert_eq!(row["body"], body);
        let spans = event.questions();
        let ranges = spans
            .iter()
            .map(|s| &body[s.start_byte..s.end_byte])
            .collect::<Vec<_>>();
        assert_eq!(ranges, ["第一次呢？", "Why twice?"]);
        assert_eq!(row["questions"], json!(spans));
        for actor in ["assistant", "selection", "system", "tool", "paraphrase"] {
            event.actor = actor.into();
            assert!(event.questions().is_empty());
        }
        assert_eq!(questions("这只能说明第二次成功。").len(), 1);
    }

    #[test]
    fn redelivery_conflict_and_unstable_ids() {
        let mut archive = Archive::default();
        let mut first = message("1", "确定吗？");
        let receipt = archive.receive(first.clone(), 3).unwrap();
        for now in 4..7 {
            let retry = archive.receive(first.clone(), now).unwrap();
            assert_eq!(json!(retry), json!(receipt));
        }
        archive.receive(message("2", &first.body), 8).unwrap();
        first.body = "conflicting body".into();
        assert!(archive.receive(first, 9).is_err());
        for nonce in ["nonce1", "nonce2"] {
            let mut item = message(nonce, "确定吗？");
            item.stable = false;
            archive.receive(item, 10).unwrap();
        }
        let snapshot = archive.snapshot("order", 10);
        assert_eq!(archive.events().count(), 4);
        assert_eq!(snapshot["exact_messages"], 2);
        assert_eq!(snapshot["gaps"], json!(["unstable_id"]));
        for i in [2, 3] {
            assert_eq!(snapshot["events"][i]["possible_duplicate"], true);
        }
        assert!(!snapshot.to_string().contains("conflicting body"));
    }

    #[test]
    fn grants_bind_byte_ranges_without_inflating_counts() {
        let mut archive = Archive::default();
        let mut e = message("1", "确定吗？");
        e.source_start = Some(3);
        let fragment = archive.receive(e.clone(), 3).unwrap();
        e.policy_rev = "2".into();
        e.source_start = None;
        e.body = "不确定吗？".into();
        let full = archive.receive(e.clone(), 4).unwrap();
        assert_ne!(fragment.event_key, full.event_key);
        e.policy_rev = "3".into();
        e.body = "不确定吧？".into();
        assert!(archive.receive(e.clone(), 5).is_err());
        e.revision = "2".into();
        archive.receive(e, 6).unwrap();
        assert_eq!(archive.snapshot("order", 6)["exact_messages"], 1);
    }

    #[test]
    fn late_parent_and_future_evidence_do_not_cross_tasks_or_time() {
        let mut archive = Archive::default();
        let mut q = message("q", "第二项呢？");
        q.parent = "a".into();
        archive.receive(q, 3).unwrap();
        let mut a = message("a", "second only");
        a.actor = "assistant".into();
        a.task = "another".into();
        a.observed_at = 1;
        let mut other = Archive::default();
        other.receive(message("unrelated", "second?"), 3).unwrap();
        archive.receive(a, 4).unwrap();
        assert!(archive.snapshot("order", 2)["events"][1]["parent_ref"].is_null());
        let mut parent = message("a", "second only");
        parent.observed_at = 1;
        parent.actor = "assistant".into();
        let mut q = message("q", "第二项呢？");
        q.parent = "a".into();
        other.receive(q, 3).unwrap();
        let key = other.receive(parent, 4).unwrap().event_key;
        let mut result = message("e", "next-day-result");
        result.actor = "tool".into();
        result.occurred_at = Some(1);
        result.available_at = Some(86400);
        other.receive(result, 86400).unwrap();
        let before = other.snapshot("order", 2);
        assert_eq!(before["events"][2]["parent_ref"], key);
        assert!(!before.to_string().contains("next-day-result"));
        let after = other.snapshot("order", 86400);
        assert_eq!(
            before["events"][2]["visible_refs"],
            after["events"][2]["visible_refs"]
        );
        assert!(after.to_string().contains("next-day-result"));
    }

    #[test]
    fn partial_access_hides_the_source_and_every_reference_to_it() {
        let mut archive = Archive::default();
        let mut a = message("private-id", "private evidence");
        a.root = "private-root".into();
        a.actor = "assistant".into();
        a.observed_at = 1;
        let receipt = archive.receive(a, 1).unwrap();
        let key = &receipt.event_key;
        assert_eq!(json!(archive.receipt(key)), json!(receipt));
        let mut q = message("q", "Why?");
        q.parent = "private-id".into();
        q.answer = key.clone();
        q.item_no = Some(17);
        q.relation = "private-relation".into();
        archive.receive(q, 2).unwrap();
        let limited = archive.snapshot_filtered("order", 2, None, |e| e.actor == "user");
        assert_eq!(limited["exact_messages"], 1);
        assert_eq!(limited["gaps"], json!(["missing"]));
        assert_eq!(limited["events"][0]["visible_refs"], json!([]));
        assert!(limited["events"][0]["item_no"].is_null());
        let output = limited.to_string();
        assert!(!output.contains("private") && !output.contains(key.as_str()));
        assert_eq!(
            archive.snapshot("order", 2)["events"][1]["answer_ref"],
            key.as_str()
        );
        archive.withdraw("private-root");
        assert!(archive.receipt(key).is_none());
        assert!(!archive.snapshot("order", 2).to_string().contains("private"));
    }

    #[test]
    fn bodyless_gaps_and_withdrawal_survive_reopen_and_replay() {
        let mut archive = Archive::default();
        let mut event = message("q", "private question?");
        let mut gap = message("gap", "forbidden content");
        gap.kind = "gap".into();
        assert!(archive.receive(gap.clone(), 3).is_err());
        gap.body.clear();
        archive.receive(gap, 3).unwrap();
        archive.receive(event.clone(), 4).unwrap();
        archive.withdraw(&event.root);
        let stored = serde_json::to_string(&archive).unwrap();
        assert!(!stored.contains("private question") && !stored.contains("forbidden content"));
        let mut reopened: Archive = serde_json::from_str(&stored).unwrap();
        assert!(reopened.receive(event.clone(), 5).is_err());
        event.root = "changed".into();
        assert!(reopened.receive(event, 6).is_err());
        assert_eq!(reopened.events().count(), 0);
        assert_eq!(
            reopened.snapshot("order", 6)["gaps"],
            json!(["missing", "withdrawn"])
        );
    }
}
