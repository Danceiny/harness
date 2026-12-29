//! Claim a listing across separate member homes with only the real server listening.
#![cfg(unix)]
use harness::team::{claims::desktop, hub, node, now, overlay, DAY};
use harness::team::{migration::desktop as migrate, State};
use harness::util::{TempDir, HANGS};
use serde_json::json;
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Barrier;
use std::time::{Duration, Instant};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn listen(root: &Path, port: u16) -> Server {
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(["peer", "serve"])
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOME", root)
            .env("HOME", root)
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let end = Instant::now() + HANGS;
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            server.0.try_wait().unwrap().is_none(),
            "team server stopped"
        );
        assert!(Instant::now() < end, "waiting for team server");
        std::thread::sleep(Duration::from_millis(50));
    }
    server
}

#[test]
fn only_one_member_gets_the_claim_even_while_the_author_is_offline() {
    let scratch = TempDir::new("team-claims-").unwrap();
    let root = scratch.path();
    let service = root.join("engineers/default");
    let port = overlay::free_port().unwrap();
    hub::create(&service, &format!("127.0.0.1:{port}"), true, "").unwrap();
    hub::set_service(&service, true).unwrap();
    let server = listen(root, port);
    let ada = root.join("ada");
    node::prepare(&ada, &hub::claim(&service, "ada", "a").unwrap()).unwrap();
    assert!(node::finish_join(&ada).unwrap());
    let join = |name: &str, org: &str| {
        let home = root.join(name);
        node::prepare(&home, &node::invite(&ada, name, org).unwrap()).unwrap();
        assert!(!node::finish_join(&home).unwrap());
        node::round(&ada).unwrap();
        assert!(node::finish_join(&home).unwrap());
        home
    };
    let bob = join("bob", "a");
    let cy = join("cy", "a");
    let outsider = join("eve", "b");
    node::round(&bob).unwrap();
    let listing = json!({
        "title":"Review desktop", "task":"T-demo-review","deadline":now()+DAY,
        "body":"Not for the hub","evidence":"Local proof only"
    });
    let posted = desktop(&ada, "claim_publish", &listing).unwrap();
    assert_eq!(posted, desktop(&ada, "claim_publish", &listing).unwrap());
    let request = json!({"id":posted["id"],"version":posted["version"]});
    assert!(desktop(&ada, "claim_take", &request).is_err());
    assert!(desktop(&bob, "claim_park", &request).is_err());
    assert_eq!(
        desktop(&outsider, "claim_list", &json!({})).unwrap()["claims"],
        json!([])
    );
    assert!(desktop(&outsider, "claim_take", &request).is_err());
    drop(server);
    assert!(desktop(&bob, "claim_take", &request).is_err());
    assert!(node::outgoing(&bob).is_empty());
    let server = listen(root, port);
    let start = Barrier::new(2);
    let take = |member: &Path| {
        start.wait();
        desktop(member, "claim_take", &request)
    };
    let (first, second) = std::thread::scope(|s| {
        let left = s.spawn(|| take(&bob));
        let right = take(&cy);
        (left.join().unwrap(), right)
    });
    let (winner, loser, record) = match (first, second) {
        (Ok(row), Err(_)) => (&bob, &cy, row),
        (Err(_), Ok(row)) => (&cy, &bob, row),
        pair => panic!("expected exactly one assignment, got {pair:?}"),
    };
    assert_eq!(record["status"], "claimed");
    assert_eq!(record, desktop(winner, "claim_take", &request).unwrap());
    drop(server);
    assert!(desktop(winner, "claim_verify", &record).is_err());
    let old = listen(root, port);
    assert_eq!(desktop(winner, "claim_verify", &record).unwrap(), record);
    assert!(desktop(loser, "claim_verify", &request).is_err());
    assert_eq!(
        desktop(loser, "claim_list", &json!({})).unwrap()["claims"],
        json!([record])
    );
    let report =
        json!({"id":record["id"],"version":record["version"],"result":"Verified the local review"});
    assert!(desktop(loser, "claim_result", &report).is_err());
    let delivered = desktop(winner, "claim_result", &report).unwrap();
    assert_eq!(delivered["status"], "reported");
    assert_eq!(delivered, desktop(winner, "claim_result", &report).unwrap());
    let held = std::fs::read_to_string(hub::hub_dir(&service).join("claims.json")).unwrap();
    for private in [
        "Not for the hub",
        "Local proof only",
        "Verified the local review",
    ] {
        assert!(!held.contains(private));
    }

    // Leave the result sealed on the old service while both peers are offline.
    let target = root.join("destination");
    let new_home = target.join("engineers/default");
    let new_port = overlay::free_port().unwrap();
    hub::create(&new_home, &format!("127.0.0.1:{new_port}"), true, "").unwrap();
    hub::set_service(&new_home, true).unwrap();
    let invitation = hub::claim(&new_home, "ada", "a").unwrap();
    let mut args = json!({"target":invitation.encode().unwrap()});
    assert!(migrate(&ada, "migration_check", &args).is_err());
    let _new = listen(&target, new_port);
    assert!(migrate(&bob, "migration_check", &args).is_err());
    let before = migrate(&ada, "migration_check", &args).unwrap();
    assert_eq!(before["claims"], 1);
    assert!(before["pending"].as_u64().unwrap() > 0);
    args["revision"] = before["revision"].clone();
    let still_open = desktop(
        &ada,
        "claim_publish",
        &json!({"task":"T-test","title":"Confirm release","deadline":now()+DAY}),
    )
    .unwrap();
    assert!(migrate(&ada, "migration_commit", &args).is_err());
    let checked = migrate(&ada, "migration_check", &args).unwrap();
    args["revision"] = checked["revision"].clone();
    let moved = migrate(&ada, "migration_commit", &args).unwrap();
    assert_eq!(moved["status"], "moved");
    assert_eq!(
        moved,
        migrate(&ada, "migration_status", &json!({})).unwrap()
    );
    assert!(desktop(&bob, "claim_take", &still_open).is_err());
    let original = State::load(&bob).unwrap();
    node::round(&bob).unwrap();
    let updated = State::load(&bob).unwrap();
    assert_eq!(original.team, updated.team);
    assert_eq!(original.keys.sign_public, updated.keys.sign_public);
    assert_ne!(original.hub_link, updated.hub_link);
    assert_eq!(
        desktop(&bob, "claim_take", &still_open).unwrap()["owner"],
        "bob"
    );
    drop(old);
    let recovery = moved["recovery"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "cy")
        .unwrap();
    assert!(migrate(&bob, "migration_recover", recovery).is_err());
    migrate(&cy, "migration_recover", recovery).unwrap();
    assert_eq!(State::load(&cy).unwrap().hub_link, updated.hub_link);
    assert!(desktop(&cy, "claim_take", &still_open).is_err());
    node::round(&ada).unwrap();
    assert_eq!(
        desktop(&ada, "claim_verify", &delivered).unwrap()["result"],
        report["result"]
    );
}
