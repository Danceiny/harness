//! Drive the JSON command through stdin against isolated homes and a real local mailbox.
#![cfg(unix)]
use harness::team::{hub::Hub, overlay, service, State};
use harness::util::{TempDir, HANGS};
use serde_json::{json, Value};
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

fn cli(root: &Path) -> Command {
    std::fs::create_dir_all(root).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_harness"));
    cmd.env_clear()
        .env("HARNESS_PATIENCE", "600")
        .current_dir(root)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", root)
        .env("HARNESS_HOME", root)
        .env("HARNESS_UPDATE", "off")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HARNESS_HUMAN_CHANNEL", "desktop");
    cmd
}

fn register(root: &Path) -> PathBuf {
    let member = root.join("engineers/default");
    std::fs::create_dir_all(&member).unwrap();
    std::fs::write(
        member.join("engineer.toml"),
        "[auth]\nchannels = [\"desktop\"]\n",
    )
    .unwrap();
    member
}

fn request(cmd: &mut Command, input: Value) -> Output {
    let mut child = cmd
        .args(["desktop-team", "--foreground"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn run(root: &Path, mut input: Value) -> Value {
    input["confirmed"] = json!(true);
    let result = request(&mut cli(root), input.clone());
    assert!(
        result.status.success(),
        "{} returned {result:?}",
        input["action"]
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(root: &Path, port: u16) -> Server {
    let mut child = Server(
        cli(root)
            .args(["peer", "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + HANGS;
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            child.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
            "waiting for local mailbox"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    child
}

#[test]
fn a_webview_request_alone_cannot_authorize_changes() {
    let tmp = TempDir::new("desktop-reject-").unwrap();
    let root = tmp.path();
    let mut input = json!({"action":"server","name":"lin","address":"127.0.0.1:47394","foreground":true,"confirmed":true});
    assert_eq!(
        request(&mut cli(root), input.clone()).status.code(),
        Some(4)
    );
    let member = register(root);
    for (key, value) in [
        ("HARNESS_DELEGATED", "1"),
        ("HARNESS_DRIVEN", "1"),
        ("HARNESS_HUMAN_CHANNEL", ""),
        ("CLAUDECODE", "1"),
    ] {
        let result = request(cli(root).env(key, value), input.clone());
        assert_eq!(result.status.code(), Some(4), "{key}: {result:?}");
    }
    input["confirmed"] = json!(false);
    assert_eq!(request(&mut cli(root), input).status.code(), Some(4));
    assert!(!Hub::exists(&service::hosted_home(&member)));
    for input in [
        json!({"action":"preview","invitation":"broken"}),
        json!({"action":"offer","task":"T-../../other","to":"amy","confirmed":true}),
        json!({"action":"shell","confirmed":true}),
    ] {
        assert!(!request(&mut cli(root), input).status.success());
    }
}

#[test]
fn team_from_desktop_shares_notices_and_keeps_hub_and_owner_separate() {
    let tmp = TempDir::new("desktop-members-").unwrap();
    let lin = tmp.path().join("lin");
    let amy = tmp.path().join("amy");
    let owner = register(&lin);
    register(&amy);
    let port = overlay::free_port().unwrap();
    let address = format!("127.0.0.1:{port}");
    let claim = run(
        &lin,
        json!({"action":"server","address":address,"name":"lin"}),
    );
    let server = service::hosted_home(&owner);
    assert!(Hub::exists(&server) && !State::joined(&owner));
    let preview = run(
        &lin,
        json!({"action":"preview","invitation":claim["invitation"]}),
    );
    assert_eq!(preview["server"], address);
    assert_eq!(preview["claim"], true);
    assert!(preview.get("secret").is_none() && preview.get("invitation").is_none());
    let _service = serve(&owner.join("desktop-host"), port);
    let view = run(
        &lin,
        json!({"action":"create","address":address,"name":"lin","label":"studio"}),
    );
    assert_eq!(view["owner"], true);
    assert_eq!(view["label"], "studio");
    assert_eq!(view["hosted"], true);
    assert!(State::joined(&owner) && !State::joined(&server) && !Hub::exists(&owner));
    let invitation = run(&lin, json!({"action":"invite","name":"amy"}));
    let view = run(&lin, json!({"action":"snapshot"}));
    assert_eq!(view["pending"][0]["name"], "amy");
    assert!(!view
        .to_string()
        .contains(&State::load(&owner).unwrap().invites[0].secret));
    let waiting = run(
        &amy,
        json!({"action":"join","invitation":invitation["invitation"]}),
    );
    assert_eq!(waiting["waiting"], true);
    run(&lin, json!({"action":"sync"}));
    run(&amy, json!({"action":"sync"}));
    let view = run(&amy, json!({"action":"snapshot"}));
    assert_eq!(view["members"].as_array().unwrap().len(), 2);
    assert_eq!(view["waiting"], false);
    assert_eq!(view["publish"], false);
    assert!(
        !request(&mut cli(&lin), json!({"action":"leave","confirmed":true}))
            .status
            .success()
    );
    let notice = run(
        &lin,
        json!({"action":"announce","title":"Launch","text":"Friday","days":2}),
    );
    run(&amy, json!({"action":"sync"}));
    let view = run(&amy, json!({"action":"snapshot"}));
    assert_eq!(view["announcements"][0]["text"], "Friday");
    assert!(!request(
        &mut cli(&amy),
        json!({"action":"retract","confirmed":true,"id":notice["id"]})
    )
    .status
    .success());
    run(&lin, json!({"action":"retract","id":notice["id"]}));
    run(&amy, json!({"action":"sync"}));
    assert_eq!(
        run(&amy, json!({"action":"snapshot"}))["announcements"],
        json!([])
    );
    let note = run(
        &amy,
        json!({"action":"capture","title":"Review launch budget"}),
    );
    run(&amy, json!({"action":"publish","enabled":true}));
    let view = run(&amy, json!({"action":"snapshot"}));
    assert_eq!(view["publish"], true);
    assert_eq!(view["progress"]["items"], json!([]));
    run(&lin, json!({"action":"sync"}));
    let view = run(&lin, json!({"action":"snapshot"}));
    assert_eq!(view["progress"]["items"][0]["id"], note["task"], "{view}");
    assert!(!view["progress"].to_string().contains("desktop-notes"));
    let offered = run(
        &amy,
        json!({"action":"offer","task":note["task"],"to":"lin"}),
    );
    assert!(
        !request(&mut cli(&amy), json!({"action":"leave","confirmed":true}))
            .status
            .success()
    );
    run(&lin, json!({"action":"sync"}));
    let view = run(&lin, json!({"action":"snapshot"}));
    assert_eq!(view["transfers"][0]["id"], offered["id"]);
    assert_eq!(view["transfers"][0]["stage"], "offered");
    run(&lin, json!({"action":"refuse","id":offered["id"]}));
    run(&amy, json!({"action":"sync"}));
    assert_eq!(
        run(&amy, json!({"action":"snapshot"}))["transfers"][0]["stage"],
        "back"
    );
    assert_eq!(run(&amy, json!({"action":"leave"}))["joined"], false);
    assert!(State::joined(&owner) && Hub::exists(&server));
}

#[test]
fn compact_resumes_the_selected_personal_task_without_team_membership() {
    let tmp = TempDir::new("desktop-personal-").unwrap();
    let root = tmp.path();
    let member = register(root);
    let note = run(
        root,
        json!({"action":"capture","title":"Review launch budget","project":"Launch"}),
    );
    let id = note["task"].as_str().unwrap();
    assert!(id.starts_with("T-"));
    run(
        root,
        json!({"action":"checkpoint","task":id,"message":"Budget reviewed","next":"Check vendor quote"}),
    );
    let compact = request(&mut cli(root), json!({"action":"compact","task":id}));
    assert!(compact.status.success(), "{compact:?}");
    let view: Value = serde_json::from_slice(&compact.stdout).unwrap();
    assert_eq!(view["task"], id);
    let brief = view["brief"].as_str().unwrap();
    assert!(brief.contains("Review launch budget"), "{brief}");
    assert!(brief.contains("Check vendor quote"), "{brief}");
    assert!(!State::joined(&member));
}
