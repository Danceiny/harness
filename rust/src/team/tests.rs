use serde_json::json;

use super::seal::{Keys, Signed};
use super::*;
// Whoever reads the clock twice holds the environment: another test may pin it in between.
use crate::testutil::Env;

pub(super) fn member(name: &str, keys: &Keys) -> Member {
    Member {
        name: name.into(),
        link: keys.link_public.clone(),
        sign: keys.sign_public.clone(),
        addr: "127.0.0.1:1".into(),
        org: String::new(),
    }
}

pub(super) fn scratch(name: &str) -> PathBuf {
    let at = std::env::temp_dir().join(format!("harness-teamunit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).unwrap();
    at
}

#[test]
fn a_sealed_message_opens_for_its_receiver_only() {
    let (bob, cy) = (Keys::new().unwrap(), Keys::new().unwrap());
    let plain = vec![7u8; 150_000];
    let sealed = seal::seal(&bob.link_public, &plain).unwrap();
    assert_eq!(seal::open(&bob.link, &sealed, 200_000).unwrap(), plain);
    assert!(seal::open(&cy.link, &sealed, 200_000).is_err());
    assert!(seal::open(&bob.link, &sealed, 1000).is_err());
}

#[test]
fn a_message_is_bound_to_its_sender_and_receiver() {
    let (ada, bob) = (Keys::new().unwrap(), Keys::new().unwrap());
    let roster = Roster {
        team: "t".into(),
        version: 1,
        expires: now() + DAY,
        owner: "ada".into(),
        members: vec![member("ada", &ada), member("bob", &bob)],
        exchange: String::new(),
    };
    let envelope = Envelope::new("t", "ada", "bob", "ask", json!({ "what": "x" })).unwrap();
    let signed = envelope.signed(&ada).unwrap();
    assert_eq!(Envelope::open(&signed, &roster, "bob").unwrap(), envelope);
    assert!(Envelope::open(&signed, &roster, "ada").is_err());
    assert!(Envelope::open(&envelope.signed(&bob).unwrap(), &roster, "bob").is_err());
    let changed = Signed {
        body: signed.body.replace("\"x\"", "\"y\""),
        sig: signed.sig.clone(),
    };
    assert!(Envelope::open(&changed, &roster, "bob").is_err());
    let other = Roster {
        team: "u".into(),
        ..roster.clone()
    };
    assert!(Envelope::open(&signed, &other, "bob").is_err());
    let large = Envelope::new("t", "ada", "bob", "ask", json!("x".repeat(MESSAGE))).unwrap();
    assert!(large.signed(&ada).is_err());
}

#[test]
fn an_older_roster_is_refused() {
    let _env = Env::none();
    let home = scratch("roster");
    let (owner, bob) = (Keys::new().unwrap(), Keys::new().unwrap());
    let state = State {
        team: "t".into(),
        name: "bob".into(),
        keys: bob.clone(),
        owner: owner.sign_public.clone(),
        ..State::default()
    };
    save(&State::path(&home), &state).unwrap();
    let mut roster = Roster {
        team: "t".into(),
        version: 2,
        expires: now() + DAY,
        owner: "ada".into(),
        members: vec![member("ada", &owner), member("bob", &bob)],
        exchange: String::new(),
    };
    let old = roster.signed(&owner).unwrap();
    assert!(take_roster(&home, &state, &old).unwrap());
    assert!(live_roster(&home, &state).is_ok());
    roster.version = 3;
    roster.members.pop();
    assert!(take_roster(&home, &state, &roster.signed(&owner).unwrap()).unwrap());
    assert!(!take_roster(&home, &state, &old).unwrap());
    assert!(live_roster(&home, &state).is_err());
    roster.version = 4;
    assert!(take_roster(&home, &state, &roster.signed(&bob).unwrap()).is_err());
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn an_invitation_reads_back_and_expires() {
    let _env = Env::none();
    let keys = Keys::new().unwrap();
    let mut invitation = Invitation {
        team: "0123456789abcdef".into(),
        name: "bob".into(),
        hub_link: keys.link_public.clone(),
        owner: keys.sign_public.clone(),
        expires: now() + DAY,
        ..Invitation::default()
    };
    assert_eq!(
        Invitation::decode(&invitation.encode().unwrap())
            .unwrap()
            .name,
        "bob"
    );
    invitation.expires = now() - 1;
    assert!(Invitation::decode(&invitation.encode().unwrap()).is_err());
}

#[test]
fn an_announcement_disappears_when_it_expires() {
    let _env = Env::none();
    let home = scratch("news");
    let news = features::Announcement {
        id: "a".into(),
        from: "ada".into(),
        title: "Freeze".into(),
        expires: now() + 60,
        ..Default::default()
    };
    let path = dir(&home).join("announcements.json");
    save(&path, &vec![news.clone()]).unwrap();
    assert_eq!(features::announcements(&home).len(), 1);
    save(
        &path,
        &vec![features::Announcement {
            expires: now() - 1,
            ..news
        }],
    )
    .unwrap();
    assert!(features::announcements(&home).is_empty());
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn the_overlay_opens_the_team_port_only() {
    let overlay = Overlay {
        kind: overlay::EASYTIER.into(),
        endpoint: "example.invalid:11010".into(),
        pin: "pin".into(),
        credential: "secret".into(),
        socks: 2000,
        rpc: 2001,
        listen: 2002,
        ..Overlay::default()
    };
    let config = overlay::member_config("t", "bob", "10.144.0.2:47392", &overlay, PORT);
    let parsed: toml::Value = toml::from_str(&config).unwrap();
    assert_eq!(parsed["tcp_whitelist"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["tcp_whitelist"][0].as_str(), Some("47392"));
    assert_eq!(parsed["flags"]["no_tun"].as_bool(), Some(true));
    let server = overlay::server_config(Path::new("/tmp/x"), "t", "s", "k", 11010);
    let parsed: toml::Value = toml::from_str(&server).unwrap();
    assert_eq!(parsed["flags"]["private_mode"].as_bool(), Some(true));
    assert!(overlay::endpoint("bad host").is_err());
}

#[test]
fn secrets_are_not_sent() {
    assert!(
        screened(&json!({ "text": "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA" })).is_err()
    );
    assert!(screened(&json!({ "text": "lunch tomorrow" })).is_ok());
}

#[test]
fn the_listener_service_runs_peer_serve() {
    let home = crate::testutil::Home::new("team-service");
    let text = service::render(
        &home.engineer(),
        false,
        Path::new("/opt/harness/bin/harness"),
    )
    .unwrap();
    assert!(
        text.contains("serve") && text.contains("HARNESS_HOME"),
        "{text}"
    );
    assert!(service::path(&home.engineer(), false).starts_with(crate::paths::user_home()));
}

#[test]
fn claim_deadline_is_a_reminder_and_a_park_invalidates_old_acceptances() {
    let scratch = crate::testutil::Home::new("claims-deadline-");
    let home = scratch.engineer();
    let ada = member("ada", &Keys::new().unwrap());
    let bob = member("bob", &Keys::new().unwrap());
    let roster = Roster {
        expires: 1000,
        members: vec![ada.clone(), bob.clone()],
        ..Roster::default()
    };
    let call = |who: &Member, action, body: &Value, at| {
        claims::resolve(&home, &roster, who, action, body, at)
    };
    let publish = json!({"task":"T-release","title":"Check the build","deadline":30});
    let open = call(&ada, "claim_publish", &publish, 20).unwrap();
    assert_eq!(open["status"], "open");
    let expired = call(&ada, "claim_verify", &open, 30).unwrap();
    assert_eq!(expired["status"], "expired");
    assert_eq!(expired["version"], open["version"]);
    let parked = call(&ada, "claim_park", &expired, 31).unwrap();
    assert_eq!(parked["status"], "parked");
    assert_eq!(call(&ada, "claim_park", &expired, 32).unwrap(), parked);
    assert!(call(&bob, "claim_take", &parked, 32).is_err());
    let reopen = json!({"id":parked["id"],"version":parked["version"],"deadline":40});
    assert!(call(&bob, "claim_reopen", &reopen, 32).is_err());
    let again = call(&ada, "claim_reopen", &reopen, 32).unwrap();
    assert_eq!(call(&ada, "claim_reopen", &reopen, 33).unwrap(), again);
    assert!(call(&bob, "claim_take", &open, 33).is_err());
    let claimed = call(&bob, "claim_take", &again, 41).unwrap();
    assert_eq!(claimed["owner"], "bob");
    assert_eq!(claimed["claimed_at"], 41);
    assert_eq!(
        call(&ada, "claim_list", &json!({}), 42).unwrap()["claims"][0]["status"],
        "claimed"
    );
    assert!(call(&ada, "claim_park", &again, 42).is_err());
    assert!(call(&ada, "claim_park", &claimed, 42).is_err());
    let replacement = member("bob", &Keys::new().unwrap());
    assert!(call(&replacement, "claim_verify", &claimed, 42).is_err());
    assert!(call(&bob, "claim_verify", &claimed, 1000).is_err());
}

pub(super) fn summary_of(name: &str) -> serde_json::Value {
    json!({
        "schema": crate::summary::SCHEMA,
        "kind": crate::summary::KIND_ENGINEER,
        "engineer": { "id": name },
        "generated_at": "2026-12-29T00:00:00Z",
    })
}

#[test]
fn a_summary_prepared_before_a_withdrawal_does_not_replace_it() {
    let _env = Env::none();
    let home = scratch("withdrawn");
    let (ada, bob) = (Keys::new().unwrap(), Keys::new().unwrap());
    let state = State {
        team: "t".into(),
        name: "bob".into(),
        keys: bob.clone(),
        owner: ada.sign_public.clone(),
        hub: "127.0.0.1:1".into(),
        overlay: Overlay {
            kind: overlay::DIRECT.into(),
            ..Overlay::default()
        },
        settings: Settings {
            publish: true,
            ..Settings::default()
        },
        ..State::default()
    };
    save(&State::path(&home), &state).unwrap();
    let roster = Roster {
        team: "t".into(),
        version: 1,
        expires: now() + DAY,
        owner: "ada".into(),
        members: vec![member("ada", &ada), member("bob", &bob)],
        exchange: String::new(),
    };
    take_roster(&home, &state, &roster.signed(&ada).unwrap()).unwrap();
    features::republish(&home, Some(summary_of("bob"))).unwrap();
    assert_eq!(node::outgoing(&home)[0].kind, "summary");
    features::publish(&home, false).unwrap();
    features::republish(&home, Some(summary_of("bob"))).unwrap();
    let waiting: Vec<String> = node::outgoing(&home).into_iter().map(|o| o.kind).collect();
    assert_eq!(waiting, ["unpublish"]);
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn a_late_summary_does_not_undo_a_withdrawal() {
    let home = scratch("late-summary");
    let bob = Keys::new().unwrap();
    let from = member("bob", &bob);
    let state = State::default();
    let sent = |kind: &str, order: u64, body| {
        let mut envelope = Envelope::new("t", "bob", "ada", kind, body).unwrap();
        envelope.order = order;
        features::take(&home, &state, &from, &envelope).unwrap();
    };
    let held = dir(&home).join("summaries/bob.json");
    sent("summary", 1, summary_of("bob"));
    assert!(held.is_file());
    sent("unpublish", 3, json!({}));
    sent("summary", 2, summary_of("bob"));
    assert!(!held.exists());
    sent("summary", 5, summary_of("bob"));
    sent("unpublish", 4, json!({}));
    assert!(held.is_file());
    let _ = std::fs::remove_dir_all(home);
}
