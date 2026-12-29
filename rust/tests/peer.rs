//! `harness peer` through the real binary: an agent cannot pair, listen or remove, and may sync with a machine
//! the human paired. The pairing itself is done through the library, as the human's terminal would.
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use harness::peer;

struct World(PathBuf);

impl World {
    fn new(name: &str) -> World {
        let world = World(
            std::env::temp_dir().join(format!("harness-peercli-{name}-{}", std::process::id())),
        );
        std::fs::create_dir_all(&world.0).unwrap();
        world
    }

    fn told(&self, args: &[&str]) -> (String, Option<i32>) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap());
        command
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command.env("CLAUDECODE", "1").stdin(Stdio::null());
        let out = command.output().unwrap();
        (
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
            out.status.code(),
        )
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn an_agent_cannot_pair_listen_or_remove() {
    let world = World::new("agent");
    for args in [
        &["peer", "pair"][..],
        &["peer", "join", "AAAA-AAAA-AAAA-AAAA"],
        &["peer", "serve"],
        &["peer", "remove", "x"],
    ] {
        let (said, code) = world.told(args);
        assert_ne!(code, Some(0), "{args:?}\n{said}");
        assert!(said.contains("human"), "{args:?}\n{said}");
    }
    assert!(world
        .told(&["peer", "list"])
        .0
        .contains("No paired machine."));
}

#[test]
fn a_paired_machine_is_synced_with_from_the_command_line() {
    let (here, there) = (World::new("here"), World::new("there"));
    here.told(&["setup", "--name", "ada"]);
    let engineer = |world: &World| world.0.join("home/engineers/default");
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let at: SocketAddr = listener.local_addr().unwrap();
    let home = there.0.join("home");
    let waiting = std::thread::spawn(move || {
        peer::pair(
            &listener,
            &home,
            "AAAA-AAAA-AAAA-AAAA",
            "desk",
            harness::util::HANGS,
        )
        .unwrap()
    });
    peer::join(&engineer(&here), at, "AAAA-AAAA-AAAA-AAAA", "laptop").unwrap();
    waiting.join().unwrap();

    std::fs::create_dir_all(there.0.join("home/memory")).unwrap();
    std::fs::write(
        there.0.join("home/memory/tabs.md"),
        "---\nname: tabs\ntype: user\nproject: *\n---\n\nIndent with tabs\n",
    )
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let at = listener.local_addr().unwrap().to_string();
    let home = there.0.join("home");
    let answering = std::thread::spawn(move || {
        peer::answer(listener.accept().unwrap().0, &home, None, "desk").unwrap()
    });
    let (said, code) = here.told(&["peer", "sync", "--at", &at]);
    answering.join().unwrap();
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("desk: taken 1, removed 0"), "{said}");
    assert!(here.told(&["memory", "list", "--all"]).0.contains("tabs"));
}
