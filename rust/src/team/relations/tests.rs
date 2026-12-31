//! Isolated peers with the normal signed roster, durable outboxes and inbound path.
use super::*;
use crate::testutil::Home;
use serde_json::json;

pub(crate) fn members(homes: &[(&Path, &str)]) {
    let owner = Keys::new().unwrap();
    let mut roster = Roster {
        team: "relations-test".to_string(),
        version: 1,
        owner: "owner".to_string(),
        expires: now() + ROSTER_DAYS * DAY,
        members: vec![],
        exchange: String::new(),
    };
    for (n, (home, name)) in homes.iter().enumerate() {
        let state = State {
            name: (*name).into(),
            team: roster.team.clone(),
            keys: if n == 0 {
                owner.clone()
            } else {
                Keys::new().unwrap()
            },
            org: "example".into(),
            owner: owner.sign_public.clone(),
            ..Default::default()
        };
        roster.members.push(state.me());
        save(&State::path(home), &state).unwrap();
    }
    let signed = roster.signed(&owner).unwrap();
    for (home, _) in homes {
        save(&roster_path(home), &signed).unwrap();
    }
}

/// Simulate the transport only. No listeners, real homes or network.
pub(crate) fn deliver(from: &Path, to: &Path) -> usize {
    let peer = State::load(to).unwrap().me();
    let mut sent = 0;
    for pending in node::outgoing(from) {
        if pending.kind != KIND || pending.to != peer.name {
            continue;
        }
        if outbound(from, &peer, &pending.signed).unwrap() {
            node::take(to, &pending.signed).unwrap();
            sent += 1;
        }
        node::drop_outgoing(from, &pending.id);
    }
    sent
}

const PROJECT: &str = "git:example.test/acme/orders#api";

fn fact() -> Fact {
    Fact {
        id: "R-1".into(),
        subject: PROJECT.into(),
        component: "checkout".into(),
        kind: "api".into(),
        object: "git:example.test/acme/payments".into(),
        resource: "cancelFee".into(),
        version: "v1".into(),
        environment: "uat".into(),
        confidence: "observed".into(),
        evidence: "private://not-visible".into(),
        task: "T-private".into(),
        visibility: "shared".into(),
        status: "active".into(),
        ..Default::default()
    }
}

fn peers(h: &Home) -> (PathBuf, PathBuf, PathBuf) {
    let a = h.engineer();
    let b = h.dir.path().join("bob");
    let c = h.dir.path().join("cy");
    members(&[(&a, "ada"), (&b, "bob"), (&c, "cy")]);
    (a, b, c)
}

fn snapshots(home: &Path, facts: &[Fact]) {
    crate::relations::edit(home, |s| {
        s.facts = facts.to_vec();
        Ok(())
    })
    .unwrap();
    publish(home, false).unwrap();
}

#[test]
fn snapshots_are_opt_in_scoped_nonforwardable_and_replace_only_the_source() {
    let home = Home::new("relation-views");
    let (a, b, c) = peers(&home);
    sync(&a).unwrap();
    assert!(node::outgoing(&a).is_empty());
    configure(&a, PROJECT, "@bob", "share").unwrap();
    let mut other = fact();
    other.subject = "git:example.test/acme/other".into();
    let mut private = fact();
    private.visibility = "private".into();
    snapshots(&a, &[fact(), other, private]);
    let mail = node::outgoing(&a);
    assert_eq!(mail.len(), 1);
    let first = &mail[0].signed;
    assert!(!first.body.contains("not-visible"));
    assert!(!first.body.contains("T-private"));
    assert!(node::take(&c, first).is_err());
    assert!(node::take(&b, first).is_err());
    configure(&b, PROJECT, "ada", "view").unwrap();
    let mut revised = fact();
    revised.version = "v2".into();
    snapshots(&a, &[revised]);
    let mail = node::outgoing(&a);
    let second = &mail
        .iter()
        .find(|out| out.signed.body.contains("v2"))
        .unwrap()
        .signed;
    assert_eq!(deliver(&a, &b), 1);
    let visible_rows = visible(&b).unwrap();
    assert_eq!(visible_rows.len(), 1);
    let row = &visible_rows[0];
    assert_eq!(row.owner, "ada");
    assert_eq!(row.version, "v2");
    assert!(row.evidence.is_empty() && row.task.is_empty());
    assert!(view(&visible_rows, PROJECT).is_empty());
    configure(&c, PROJECT, "bob", "view").unwrap();
    configure(&b, PROJECT, "cy", "share").unwrap();
    snapshots(&b, &visible_rows);
    assert_eq!(deliver(&b, &c), 1);
    assert!(visible(&c).unwrap().is_empty());
    assert!(send(&b, "ada", PROJECT, json!({})).is_err());
    snapshots(&a, &[]);
    assert_eq!(deliver(&a, &b), 1);
    // Even a fresh message id cannot reintroduce an older revision.
    let mut replay: Envelope = second.peek().unwrap();
    replay.id = util::random_hex(12).unwrap();
    node::take(&b, &replay.signed(&State::load(&a).unwrap().keys).unwrap()).unwrap();
    assert!(visible(&b).unwrap().is_empty());
}

#[test]
fn a_grant_is_pinned_to_nonempty_organization_and_member_identity() {
    let home = Home::new("relation-grants");
    let (a, b, _) = peers(&home);
    configure(&a, PROJECT, "bob", "work").unwrap();
    assert!(work_peer(&a, PROJECT, "@bob").is_ok());
    assert!(work_peer(&a, "other", "bob").is_err());
    send(&a, "bob", PROJECT, json!({"check":true})).unwrap();
    let queued = &node::outgoing(&a)[0].signed;
    let original = State::load(&b).unwrap().me();
    // An authorized channel alone cannot send work without a valid route.
    assert!(!outbound(&a, &original, queued).unwrap());
    assert!(node::take(&b, queued).is_err());
    configure(&a, PROJECT, "bob", "off").unwrap();
    configure(&a, PROJECT, "bob", "work").unwrap();
    assert!(!outbound(&a, &original, queued).unwrap());
    let mut state = State::load(&a).unwrap();
    let mut roster = live_roster(&a, &state).unwrap();
    let signing = Keys::new().unwrap();
    state.owner = signing.sign_public.clone();
    save(&State::path(&a), &state).unwrap();
    for org in ["", "another"] {
        roster.members[1].org = org.into();
        save(&roster_path(&a), &roster.signed(&signing).unwrap()).unwrap();
        assert!(configure(&a, PROJECT, "bob", "all").is_err());
        assert!(work_peer(&a, PROJECT, "bob").is_err());
    }
    roster.members[1].org = state.org.clone();
    roster.members[1].sign = Keys::new().unwrap().sign_public;
    save(&roster_path(&a), &roster.signed(&signing).unwrap()).unwrap();
    assert!(work_peer(&a, PROJECT, "bob").is_err());
    roster.expires = now() - 1;
    save(&roster_path(&a), &roster.signed(&signing).unwrap()).unwrap();
    configure(&a, PROJECT, "bob", "off").unwrap();
}

#[test]
fn long_disconnect_refreshes_the_view_and_revoke_invalidates_already_queued_data() {
    let mut home = Home::new("relation-offline");
    home.set_more("HARNESS_NOW", "2026-01-01T01:00:00Z");
    let (a, b, _) = peers(&home);
    configure(&a, PROJECT, "bob", "share").unwrap();
    configure(&b, PROJECT, "ada", "view").unwrap();
    snapshots(&a, &[fact()]);
    assert_eq!(deliver(&a, &b), 1);
    assert_eq!(visible(&b).unwrap().len(), 1);
    let mut updated = fact();
    updated.version = "v2".into();
    snapshots(&a, &[updated]);
    let state = State::load(&a).unwrap();
    let mut roster = live_roster(&a, &state).unwrap();
    home.set_more("HARNESS_NOW", "2026-01-02T02:00:00Z");
    assert!(visible(&b).unwrap().is_empty());
    home.set_more("HARNESS_NOW", "2026-01-20T02:00:00Z");
    assert!(visible(&b).unwrap().is_empty());
    roster.expires = now() + ROSTER_DAYS * DAY;
    roster.version += 1;
    let renewed = roster.signed(&state.keys).unwrap();
    save(&roster_path(&a), &renewed).unwrap();
    save(&roster_path(&b), &renewed).unwrap();
    assert_eq!(deliver(&a, &b), 0);
    tend(&a).unwrap();
    tend(&a).unwrap();
    assert_eq!(deliver(&a, &b), 1);
    assert_eq!(visible(&b).unwrap()[0].version, "v2");
    sync(&a).unwrap();
    configure(&a, PROJECT, "bob", "off").unwrap();
    tend(&a).unwrap();
    assert_eq!(deliver(&a, &b), 1);
    assert!(visible(&b).unwrap().is_empty());
}

#[test]
fn membership_does_not_authorize_facts_outside_the_granted_scope() {
    let home = Home::new("relation-scope");
    let (a, b, _) = peers(&home);
    configure(&a, PROJECT, "bob", "share").unwrap();
    configure(&b, PROJECT, "ada", "view").unwrap();
    snapshots(&a, &[fact()]);
    let signed = &node::outgoing(&a)[0].signed;
    let sender = State::load(&a).unwrap();
    for (field, value) in [
        ("subject", "git:example.test/acme/other"),
        ("task", "T-private"),
        ("evidence", "private://forbidden"),
        ("resource", "first\nsecond"),
        ("visibility", "received"),
    ] {
        let mut packet: Envelope = signed.peek().unwrap();
        packet.id = util::random_hex(12).unwrap();
        packet.body["content"]["Snapshot"]["facts"][0][field] = json!(value);
        let malicious = packet.signed(&sender.keys).unwrap();
        assert!(node::take(&b, &malicious).is_err(), "{field}");
    }
    assert!(visible(&b).unwrap().is_empty());
    assert_eq!(deliver(&a, &b), 1);
    configure(&b, PROJECT, "ada", "off").unwrap();
    assert!(visible(&b).unwrap().is_empty());
}

#[test]
fn independent_reports_of_one_source_line_survive_both_delivery_orders() {
    let h = Home::new("relation-independent");
    let (a, b, c) = peers(&h);
    for (p, n) in [(&a, "ada"), (&c, "cy")] {
        configure(p, PROJECT, "bob", "share").unwrap();
        configure(&b, PROJECT, n, "view").unwrap();
    }
    let report = |name: &str, confidence: &str| Fact {
        id: format!("L-{name}"),
        confidence: confidence.into(),
        origin: "same-path".into(),
        detail: name.into(),
        ..fact()
    };
    snapshots(&a, &[report("a", "inferred")]);
    snapshots(&c, &[report("c", "confirmed")]);
    for source in [&c, &a] {
        assert_eq!(deliver(source, &b), 1);
    }
    let view = || crate::relations::visible(&b, &crate::relations::load(&b).unwrap()).unwrap();
    assert_eq!(view().len(), 2);
    assert!(view()
        .iter()
        .any(|r| r.owner == "cy" && r.confidence == "confirmed"));
    snapshots(&a, &[]);
    assert_eq!(deliver(&a, &b), 1);
    assert_eq!(view().len(), 1);
    assert_eq!(view()[0].owner, "cy");
    snapshots(&a, &[report("a", "inferred")]);
    snapshots(&c, &[report("c2", "confirmed")]);
    for source in [&a, &c] {
        assert_eq!(deliver(source, &b), 1);
    }
    assert_eq!(view().len(), 2);
    assert!(view().iter().any(|r| r.id == "L-c2"));
}
