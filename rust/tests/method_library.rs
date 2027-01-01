//! Run the real CLI across separate local identities and separate installations.
//! No git, network, real home or external recipients are involved.
use harness::util::TempDir;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Site(TempDir);

fn book(description: &str) -> Value {
    json!({"schema":1,"name":"ordering","version":"1.0.0","description":description,
        "concepts":["event time"],"invariants":["compare like clocks"],
        "strategies":["normalize timestamps"],"failure_modes":["mixed offsets"],
        "evidence":["original times"],"examples":["offsets present: compare","one missing: withhold order"]})
}

impl Site {
    fn new() -> Self {
        let s = Self(TempDir::new("method-site-").unwrap());
        for user in ["owner", "author", "reviewer", "other"] {
            let home = s.path(&format!("home/engineers/{user}"));
            fs::create_dir_all(&home).unwrap();
            fs::write(
                home.join("engineer.toml"),
                format!(
                    "[engineer]\nid = \"{user}\"\nname = \"{user}\"\n[auth]\nchannels=[\"test\"]\n"
                ),
            )
            .unwrap();
        }
        fs::create_dir(s.path("out")).unwrap();
        s.write("private.json", book("INTERNAL-MARKER"));
        s.write("export.json", book("Order events reliably"));
        s
    }
    fn path(&self, p: &str) -> PathBuf {
        self.0.path().join(p)
    }
    fn write(&self, p: &str, v: Value) {
        fs::write(self.path(p), v.to_string()).unwrap();
    }
    fn invoke(&self, who: &str, args: &[&str], agent: bool) -> Output {
        Command::new(env!("CARGO_BIN_EXE_harness"))
            .current_dir(self.0.path())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HOME", self.0.path())
            .env("HARNESS_HOME", self.path("home"))
            .env("PATH", self.path("no-tools"))
            .env("HARNESS_UPDATE", "off")
            .env("HARNESS_ENGINEER", who)
            .env("HARNESS_HUMAN_CHANNEL", "test")
            .env("HARNESS_DELEGATED", if agent { "1" } else { "0" })
            .arg("methods")
            .args(args)
            .output()
            .unwrap()
    }
    fn ok(&self, who: &str, args: &[&str]) -> Value {
        let o = self.invoke(who, args, false);
        assert!(o.status.success(), "{args:?}: {o:?}");
        serde_json::from_slice(&o.stdout).unwrap()
    }
    fn owner(&self, args: &[&str]) -> Value {
        self.ok("owner", args)
    }
    fn no(&self, who: &str, args: &[&str]) {
        let o = self.invoke(who, args, false);
        assert!(!o.status.success(), "{args:?}: {o:?}");
    }
    fn init(&self) -> Value {
        self.owner(&["init", "studio"])
    }
    fn submit(&self) -> Value {
        let d = self.owner(&["suggest", "private.json"]);
        self.owner(&["submit", s(&d, "id"), "--org", "studio"])
    }
    fn approve(&self) -> Value {
        let v = self.submit();
        self.owner(&[
            "approve",
            s(&v, "id"),
            "--org",
            "studio",
            "--digest",
            s(&v, "digest"),
            "--role",
            "owner",
        ])
    }
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap()
}

#[test]
fn roles_use_the_local_job_title_without_conflating_adjacent_teams() {
    let x = Site::new();
    x.init();
    for (name, role) in [("author", "门店 客服"), ("other", "总部 客服")] {
        x.owner(&["member", name, "--org", "studio", "--role", role]);
    }
    let v = x.submit();
    x.owner(&[
        "approve",
        s(&v, "id"),
        "--org",
        "studio",
        "--digest",
        s(&v, "digest"),
        "--role",
        "门店 客服",
    ]);
    let list = ["list", "--org", "studio"];
    assert_eq!(
        x.ok("author", &list)["playbooks"]["ordering"]["name"],
        "ordering"
    );
    assert_eq!(x.ok("other", &list)["playbooks"], json!({}));
}

#[test]
fn submission_review_and_revocation_are_scoped_to_people_content_and_role() {
    let x = Site::new();
    x.init();
    for (user, role) in [
        ("author", "writer"),
        ("reviewer", "desk"),
        ("other", "another"),
    ] {
        x.owner(&["member", user, "--org", "studio", "--role", role]);
    }
    let list = ["list", "--org", "studio"];
    let original = x.ok("reviewer", &list);
    let draft = x.ok("author", &["suggest", "private.json"]);
    assert_eq!(x.owner(&list)["items"], json!([]));
    x.no("owner", &["show", s(&draft, "id")]);
    let send = ["submit", s(&draft, "id"), "--org", "studio"];
    assert!(!x.invoke("author", &send, true).status.success());
    let sent = x.ok("author", &send);
    assert_eq!(original, x.ok("reviewer", &list));
    let id = s(&sent, "id");
    let digest = s(&sent, "digest");
    let approve = [
        "approve", id, "--org", "studio", "--role", "desk", "--digest", digest,
    ];
    x.no("author", &approve);
    assert!(!x.invoke("owner", &approve, true).status.success());
    x.no(
        "owner",
        &[
            "approve",
            id,
            "--org",
            "studio",
            "--role",
            "desk",
            "--digest",
            s(&draft, "digest"),
        ],
    );
    x.ok(
        "author",
        &["discard", s(&draft, "id"), "--digest", s(&draft, "digest")],
    );
    x.owner(&approve);
    let approved = x.ok("reviewer", &list);
    assert_eq!(
        approved["playbooks"]["ordering"]["description"],
        "INTERNAL-MARKER"
    );
    assert_ne!(approved["version"], original["version"]);
    assert_eq!(x.ok("other", &list)["items"], json!([]));
    x.no("other", &["show", id, "--org", "studio"]);
    x.write("changed.json", book("new version not yet reviewed"));
    let other = x.ok("author", &["suggest", "changed.json"]);
    let pending = x.ok("author", &["submit", s(&other, "id"), "--org", "studio"]);
    x.owner(&[
        "reject",
        s(&pending, "id"),
        "--digest",
        s(&pending, "digest"),
        "--org",
        "studio",
    ]);
    assert_eq!(x.ok("reviewer", &list), approved);
    x.owner(&["disable", id, "--org", "studio", "--digest", digest]);
    assert_eq!(x.ok("reviewer", &list)["playbooks"], json!({}));
    x.owner(&["member", "reviewer", "--org", "studio", "--remove"]);
    x.no("reviewer", &list);
}

#[test]
fn public_mirror_is_discoverable_offline_and_cannot_reactivate_a_withdrawn_edition() {
    let x = Site::new();
    let y = Site::new();
    let keys = x.init();
    let v = x.approve();
    let mut publish = vec![
        "publish",
        s(&v, "id"),
        "--org",
        "studio",
        "--dir",
        "out",
        "--book",
        "export.json",
        "--scope",
        "public",
    ];
    let p = x.owner(&publish);
    assert_eq!(fs::read_dir(x.path("out")).unwrap().count(), 0);
    assert!(!p.to_string().contains("INTERNAL-MARKER"));
    publish.extend(["--digest", s(&p, "digest")]);
    x.write("export.json", book("another edition"));
    x.no("owner", &publish);
    x.write("export.json", book("Order events reliably"));
    assert!(!x.invoke("owner", &publish, true).status.success());
    x.owner(&publish);
    // Reopen the exact durable state left if the process stops between
    // exporting the envelope and marking the release as distributed.
    let local = x.path("home/method-orgs/studio.json");
    let mut saved: Value = serde_json::from_slice(&fs::read(&local).unwrap()).unwrap();
    saved["releases"][s(&p, "id")]["pending"] = json!(true);
    fs::write(&local, saved.to_string()).unwrap();
    assert_eq!(x.owner(&publish)["published"], true);
    x.no("owner", &publish);
    let dir = x.path("out");
    let sync = [
        "sync",
        dir.to_str().unwrap(),
        "--issuer",
        s(&keys, "issuer"),
    ];
    let file = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let old = fs::read_to_string(&file).unwrap();
    assert!(!old.contains("INTERNAL-MARKER") && !old.contains("studio"));
    fs::write(&file, old.replace("Order events", "Publish events")).unwrap();
    y.no("owner", &sync);
    fs::write(&file, &old).unwrap();
    y.owner(&sync);
    let found = y.owner(&["find", "events"]);
    let candidate = &found["results"][0];
    assert_eq!(candidate["name"], "ordering");
    assert_eq!(y.owner(&["list"])["playbooks"], json!({}));
    let id = s(candidate, "id");
    let digest = s(candidate, "digest");
    let adopt = [
        "adopt",
        id,
        "--digest",
        digest,
        "--positive",
        "sequence confirmed",
        "--negative",
        "missing timezone, held",
    ];
    y.no(
        "owner",
        &[
            "adopt",
            id,
            "--digest",
            digest,
            "--positive",
            "same",
            "--negative",
            "same",
        ],
    );
    y.owner(&adopt);
    fs::rename(&dir, x.path("offline")).unwrap();
    assert_eq!(
        y.owner(&["list"])["playbooks"]["ordering"]["description"],
        "Order events reliably"
    );
    fs::rename(x.path("offline"), &dir).unwrap();
    x.owner(&[
        "withdraw",
        s(&p, "id"),
        "--org",
        "studio",
        "--dir",
        "out",
        "--digest",
        s(&p, "digest"),
    ]);
    // One malformed record must not keep a different method active.
    let invalid = dir.join(format!("{}.bad.method.json", s(&keys, "issuer")));
    fs::write(&invalid, "{}").unwrap();
    y.no("owner", &sync);
    assert_eq!(y.owner(&["list"])["playbooks"], json!({}));
    assert_eq!(y.owner(&["show", id])["stage"], "withdrawn");
    fs::remove_file(invalid).unwrap();
    assert_eq!(Site::new().owner(&sync)["changes"][0]["stage"], "withdrawn");
    fs::write(&file, old).unwrap();
    y.no("owner", &sync);
    y.no("owner", &adopt);
}

#[test]
fn targeted_mirror_uses_recipient_keys_and_rejection_has_no_side_effect() {
    let x = Site::new();
    let y = Site::new();
    let z = Site::new();
    let keys = x.init();
    let peer = y.init();
    let outsider = z.init();
    let v = x.approve();
    let mut publish = vec![
        "publish",
        s(&v, "id"),
        "--org",
        "studio",
        "--dir",
        "out",
        "--book",
        "export.json",
        "--scope",
        "direct",
        "--to",
        s(&peer, "recipient"),
    ];
    let p = x.owner(&publish);
    publish.extend(["--digest", s(&p, "digest")]);
    let mut other = publish.clone();
    other[11] = s(&outsider, "recipient");
    x.no("owner", &other);
    x.owner(&publish);
    let dir = x.path("out");
    let bytes =
        fs::read_to_string(fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path()).unwrap();
    for marker in [
        "INTERNAL-MARKER",
        "Order events",
        "ordering",
        s(&peer, "recipient"),
    ] {
        assert!(!bytes.contains(marker));
    }
    let sync = [
        "sync",
        dir.to_str().unwrap(),
        "--org",
        "studio",
        "--issuer",
        s(&keys, "issuer"),
    ];
    assert_eq!(z.owner(&sync)["changes"], json!([]));
    let initial = y.owner(&["list", "--org", "studio"]);
    let candidate = &y.owner(&sync)["changes"][0];
    let id = s(candidate, "id");
    assert_eq!(
        y.owner(&["show", id, "--org", "studio"])["book"],
        book("Order events reliably")
    );
    y.owner(&[
        "reject",
        id,
        "--digest",
        s(candidate, "digest"),
        "--org",
        "studio",
    ]);
    y.owner(&sync);
    assert_eq!(
        y.owner(&["list", "--org", "studio"])["version"],
        initial["version"]
    );
    z.no("owner", &["show", id, "--org", "studio"]);
}

#[test]
fn changed_local_edition_commands_and_linked_files_are_refused() {
    let x = Site::new();
    x.init();
    let mut cmd = book("bad");
    cmd["run"] = json!("no privileged fields");
    x.write("cmd.json", cmd);
    x.no("owner", &["suggest", "cmd.json"]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(x.path("private.json"), x.path("alias.json")).unwrap();
        x.no("owner", &["suggest", "alias.json"]);
    }
    let pending = x.submit();
    let path = x.path("home/method-orgs/studio.json");
    let data = fs::read_to_string(&path).unwrap();
    fs::write(&path, data.replace("INTERNAL-MARKER", "modified")).unwrap();
    x.no(
        "owner",
        &[
            "approve",
            s(&pending, "id"),
            "--org",
            "studio",
            "--digest",
            s(&pending, "digest"),
            "--role",
            "owner",
        ],
    );
}
