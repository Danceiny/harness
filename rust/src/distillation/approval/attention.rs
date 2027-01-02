//! Count channel receipts. No event, a channel failure and a person reading
//! a message are three different things. Never infer the last from the log.
use super::{field, shadow};
use crate::{auth, util};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Default)]
struct Notices {
    delivered: usize,
    failed: usize,
    unknown_status: usize,
    requests_delivered: usize,
}

impl Notices {
    fn report(&self) -> Value {
        json!({"events":self.delivered+self.failed+self.unknown_status,
            "delivered":self.delivered, "failed":self.failed, "unknown_status":self.unknown_status,
            "requests_delivered":self.requests_delivered,
            "repeat_deliveries":self.delivered-self.requests_delivered})
    }
}

#[derive(Default)]
struct Group {
    requests: usize,
    requests_without_events: usize,
    notices: [Notices; 3],
}

impl Group {
    fn add(&mut self, one: &[Notices; 3]) {
        self.requests += 1;
        let mut seen = false;
        for (total, n) in self.notices.iter_mut().zip(one) {
            seen |= n.delivered + n.failed + n.unknown_status > 0;
            total.delivered += n.delivered;
            total.failed += n.failed;
            total.unknown_status += n.unknown_status;
            total.requests_delivered += usize::from(n.delivered > 0);
        }
        self.requests_without_events += usize::from(!seen);
    }

    fn report(&self) -> Value {
        let [approval, withdrawal, unknown] = &self.notices;
        json!({"requests":self.requests, "requests_without_events":self.requests_without_events,
            "approval":approval.report(),"withdrawal":withdrawal.report(),"unknown_title":unknown.report()})
    }
}

pub(super) fn report(rows: &[Value], events: &[Value], now: util::Moment) -> Value {
    // The caller has already selected the project(s). A cancellation can
    // carry the original notifying ID and no project. Never guess across IDs.
    let mut requests = BTreeMap::<&str, Option<(&Value, util::Moment, [Notices; 3])>>::new();
    for row in rows {
        let id = field(row, "id");
        let Ok(start) = util::parse_iso(field(row, "created")) else {
            continue;
        };
        if id.trim().is_empty() || field(row, "project").trim().is_empty() || start > now {
            continue;
        }
        requests
            .entry(id)
            .and_modify(|entry| {
                if entry.as_ref().is_some_and(|(prior, _, _)| *prior != row) {
                    *entry = None;
                }
            })
            .or_insert_with(|| Some((row, start, Default::default())));
    }
    for event in events {
        if event["kind"] != "notify" || event["event"] != "approval" {
            continue;
        }
        let Some(Some((row, start, notices))) = requests.get_mut(field(event, "request")) else {
            continue;
        };
        let Ok(at) = util::parse_iso(field(event, "ts")) else {
            continue;
        };
        if at < *start
            || at > now
            || event.get("project").is_some_and(|p| {
                p.as_str() != Some(auth::project_name(field(row, "project")).as_str())
            })
        {
            continue;
        }
        let notice = match field(event, "title").split_once(':') {
            Some(("Approval needed" | "Red line" | "Change on another machine", _)) => {
                &mut notices[0]
            }
            Some(("No longer needed", _)) => &mut notices[1],
            _ => &mut notices[2],
        };
        match event["delivered"].as_bool() {
            Some(true) => notice.delivered += 1,
            // Includes channels not configured, not just command errors.
            Some(false) => notice.failed += 1,
            None => notice.unknown_status += 1,
        }
    }
    let [mut all, mut contracts, mut ordinary, mut rapid] = [(); 4].map(|_| Group::default());
    let mut shared = 0;
    for &(row, _, ref notices) in requests.values().flatten() {
        all.add(notices);
        if row["origin"] == "contract" {
            contracts.add(notices);
            // A shared card is logged against the carrier's ID. Count the
            // other checkout once, without duplicating the delivery event.
            // A later replacement can supersede an earlier carrier.
            if let Some(Some((carrier, _, sent))) = requests.get(field(row, "told_with")) {
                if notices[0].delivered == 0
                    && sent[0].delivered > 0
                    && !field(row, "checkout").is_empty()
                    && !field(carrier, "checkout").is_empty()
                    && row["checkout"] != carrier["checkout"]
                    && row.get("freeze").is_none()
                    && carrier.get("freeze").is_none()
                    && auth::same_question(row, carrier)
                {
                    shared += 1;
                }
            }
        }
        if shadow::ordinary_shared(row) {
            ordinary.add(notices);
            if shadow::withdrawal_target(row, now.timestamp()) == Some(true) {
                rapid.add(notices);
            }
        }
    }
    let mut contract = contracts.report();
    contract["shared_with_receipt"] = json!(shared);
    json!({"all":all.report(), "contract":contract, "ordinary_shared":ordinary.report(),
        "rapid_withdrawals":rapid.report()})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: i64) -> util::Moment {
        util::parse_iso("2027-01-02T00:00:00Z").unwrap() + chrono::Duration::seconds(s)
    }

    fn row(id: &str) -> Value {
        json!({"id":id,"created":util::iso(at(0)),"project":"demo@one","level":"scenario",
            "scenario":"shared-change","scope":"protected-push:demo/shop:main","origin":"tripwire",
            "state":"withdrawn","via":"asker","decided":util::iso(at(10))})
    }

    fn event(id: &str, s: i64, title: &str, delivered: Value) -> Value {
        json!({"kind":"notify","event":"approval","project":"demo","request":id,
            "ts":util::iso(at(s)),"title":title,"delivered":delivered})
    }

    #[test]
    fn notification_events_distinguish_messages_from_requests_and_withdrawals() {
        let mut contract = row("R-b");
        contract["origin"] = json!("contract");
        let mut late = row("R-c");
        late["decided"] = json!(util::iso(at(30)));
        let rows = [row("R-a"), contract, late];
        let mut cancel = event("R-a", 10, "No longer needed: R-a", json!(true));
        cancel.as_object_mut().unwrap().remove("project");
        let mut events = [
            event("R-a", 0, "Approval needed: private", json!(true)),
            event("R-a", 1, "Approval needed: private", json!(true)),
            event("R-a", 2, "Approval needed: private", json!(false)),
            event("R-a", 3, "Approval needed: private", json!("true")),
            cancel,
            event("R-b", 4, "Red line: private", json!(true)),
            event("R-b", 5, "Change on another machine: private", json!(false)),
            event("R-b", 31, "Other: Approval needed: private", json!(true)),
        ];
        let result = report(&rows, &events, at(31));
        let all = &result["all"];
        assert_eq!(all["requests"], 3);
        assert_eq!(all["requests_without_events"], 1);
        assert_eq!(
            all["approval"],
            json!({"events":6,"delivered":3,"failed":2,
            "unknown_status":1,"requests_delivered":2,"repeat_deliveries":1})
        );
        assert_eq!(all["withdrawal"]["requests_delivered"], 1);
        assert_eq!(result["contract"]["unknown_title"]["delivered"], 1);
        assert_eq!(result["ordinary_shared"]["requests"], 2);
        assert_eq!(result["rapid_withdrawals"]["requests"], 1);
        assert_eq!(
            result["rapid_withdrawals"]["approval"]["repeat_deliveries"],
            1
        );
        assert_eq!(
            report(&rows, &events, at(30))["rapid_withdrawals"]["requests"],
            0
        );
        assert!(!result.to_string().contains("private"));
        events.reverse();
        assert_eq!(report(&rows, &events, at(31)), result);
    }

    #[test]
    fn count_another_checkouts_delivery_only_with_the_same_question_and_a_receipt() {
        let mut a = row("R-a");
        a["origin"] = json!("contract");
        a["scenario"] = json!("owner-decision");
        a["scope"] = json!("contract#terms");
        a["what"] = json!("a change");
        a["checkout"] = json!("first");
        let mut b = a.clone();
        b["id"] = json!("R-b");
        b["checkout"] = json!("second");
        b["told_with"] = a["id"].clone();
        let first = event("R-a", 1, "Approval needed: review", json!(true));
        let second = event("R-b", 1, "Approval needed: review", json!(true));
        let count = |b: Value, events: &[Value]| {
            report(&[a.clone(), b], events, at(40))["contract"]["shared_with_receipt"].clone()
        };
        assert_eq!(count(b.clone(), &[]), 0);
        assert_eq!(count(b.clone(), &[first.clone(), second]), 0);
        let sent = [first];
        assert_eq!(count(b.clone(), &sent), 1);
        for (key, value) in [
            ("checkout", "first"),
            ("scope", "contract#new"),
            ("what", "different"),
            ("level", "red"),
            ("told_with", "R-missing"),
        ] {
            let mut changed = b.clone();
            changed[key] = json!(value);
            assert_eq!(count(changed, &sent), 0);
        }
    }

    #[test]
    fn notification_events_need_a_unique_retained_request_and_valid_time() {
        let mut other = row("R-b");
        other["project"] = json!("demo@second");
        let rows = [row("R-a"), row("R-a"), row("R-b"), other];
        let valid = |s| event("R-a", s, "Approval needed: sample", json!(true));
        let mut events = vec![
            valid(-1),
            valid(61),
            event("R-b", 1, "Red line: x", json!(true)),
        ];
        for (key, value) in [
            ("request", "R-missing"),
            ("project", "other"),
            ("ts", "bad"),
            ("kind", "auth.request"),
            ("event", "parked"),
        ] {
            let mut invalid = valid(1);
            invalid[key] = json!(value);
            events.push(invalid);
        }
        let result = report(&rows, &events, at(60));
        assert_eq!(result, report(&rows, &[], at(60)));
        assert_eq!(result["all"]["requests"], 1);
        assert_eq!(result["all"]["requests_without_events"], 1);
    }
}
