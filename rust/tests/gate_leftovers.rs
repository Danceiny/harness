//! What the tests leave behind goes with the gate that ran them: when it ends, when it is stopped, and when it was
//! killed outright, with the next gate. Some tests remove their own directory only once they have passed, and one that
//! is stopped removes none. With a copy of the build in it that is gigabytes: a day of gates filled the disk.
//!
//! Such a copy is also tens of thousands of files, and a Mac whose security software looks at every one removes as
//! few as eight in a second. So the big files go first, and nobody waits for the rest: not who ran the gate, not who
//! stopped it, and not the next gate, which may need its slot.
//!
//! The real `scripts/rust-test.sh`, in a checkout of this test, with a stand-in for cargo and for the test programs.
//! `rust_test_orphans.rs` asks it alone which directories it would take.
#![cfg(unix)]
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// A test that leaves a directory with a read-only one in it, writes its own number and that directory to `$LEFT`,
/// and ends as `$ENDS` has it.
const LEAVES: &str = r#"#!/bin/sh
at=$(mktemp -d "${TMPDIR:-/tmp}/left-by-a-test.XXXXXX")
mkdir "$at/closed" && echo small >"$at/closed/note"
dd if=/dev/zero of="$at/closed/build" bs=1048576 count=2 2>/dev/null
chmod 555 "$at/closed"
echo "$$ $at" >"$LEFT"
eval "$ENDS"
"#;

/// Cargo has built one test program beside the library's and the command's own, and before that it does what
/// `$BUILDS` has.
const CARGO: &str = r#"#!/bin/sh
eval "$BUILDS"
case "$*" in "test -p harness "*)
    echo "  Executable unittests src/lib.rs ($(dirname "$0")/unit)"
    echo "  Executable unittests src/main.rs ($(dirname "$0")/main)"
    echo "  Executable tests/leaves.rs ($(dirname "$0")/leaves)" ;;
esac
"#;

const UNIT: &str = r#"#!/bin/sh
case "$1" in
    --list) echo 'one: test' ;;
    *) echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' ;;
esac
"#;

/// What the gate asks of a Mac alone is not what is tested here.
const UNAME: &str = "#!/bin/sh\necho Linux\n";

/// Where the gate finds everything else.
const PLACES: [&str; 2] = ["/usr/bin", "/bin"];

struct Checkout {
    root: PathBuf,
}

impl Checkout {
    fn new(name: &str) -> Checkout {
        let root = std::env::temp_dir().join(format!("harness-left-{name}-{}", std::process::id()));
        for dir in ["bin", "tmp", "repo/scripts", "repo/rust/tests"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        // A part tells its test the way there without links.
        let root = root.canonicalize().unwrap();
        let gate = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/rust-test.sh");
        fs::copy(gate, root.join("repo/scripts/rust-test.sh")).unwrap();
        for other in ["fmt-check.sh", "planning-tools-test.sh"] {
            fs::write(root.join("repo/scripts").join(other), "exit 0\n").unwrap();
        }
        fs::write(root.join("repo/rust/tests/leaves.rs"), "").unwrap();
        let checkout = Checkout { root };
        checkout.program("cargo", CARGO);
        checkout.program("unit", UNIT);
        checkout.program("main", "#!/bin/sh\n");
        checkout.program("leaves", LEAVES);
        checkout.program("uname", UNAME);
        checkout
    }

    /// One that the gate finds before the system's own. A child writes it: had this process it open for writing, a
    /// test that forks beside it would make it "Text file busy".
    fn program(&self, name: &str, text: &str) {
        let write = r#"cat >"$0.new" && chmod 755 "$0.new" && mv -f "$0.new" "$0""#;
        let mut child = Command::new("sh")
            .args(["-c", write])
            .arg(self.root.join("bin").join(name))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut to = child.stdin.take().unwrap();
        to.write_all(text.as_bytes()).unwrap();
        drop(to);
        assert!(child.wait().unwrap().success());
    }

    /// The gate, the way `harness verify` starts one: a process group of its own.
    fn gate(&self, ends: &str) -> Command {
        let path = format!("{}:{}", self.root.join("bin").display(), PLACES.join(":"));
        let _ = fs::remove_file(self.root.join("left"));
        let mut command = Command::new("sh");
        command
            .arg(self.root.join("repo/scripts/rust-test.sh"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", path)
            .env("TMPDIR", self.root.join("tmp"))
            .env("LEFT", self.root.join("left"))
            .env("ENDS", ends)
            .env("BUILDS", "")
            .env("HARNESS_TEST_JOBS", "4")
            .env("HARNESS_TEST_SHARDS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        // A signal that is ignored stays ignored in what is started from there, and a shell cannot trap it:
        // under `nohup make verify` this gate would not hear HUP either.
        // SAFETY: `signal` is async-signal-safe, and nothing else runs between fork and exec.
        unsafe {
            command.pre_exec(|| {
                for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
                    libc::signal(signal, libc::SIG_DFL);
                }
                Ok(())
            });
        }
        command
    }

    /// The gate without the unit tests, of which nothing is asked here.
    fn short(&self, ends: &str) -> Command {
        let mut command = self.gate(ends);
        command.arg("--integration");
        command
    }

    /// A gate whose test has left its directory and goes on running.
    fn halfway(&self) -> Child {
        let mut gate = self.short("exec sleep 600").spawn().unwrap();
        soon("the test never got to its directory", || {
            let ended = gate.try_wait().unwrap();
            assert!(ended.is_none(), "before its test left anything: {ended:?}");
            self.said("left").is_some()
        });
        assert!(sleeps(&self.said("left").unwrap().0));
        gate
    }

    /// The number of a stand-in's process and what else it wrote, once it has.
    fn said(&self, file: &str) -> Option<(String, String)> {
        let said = fs::read_to_string(self.root.join(file)).ok()?;
        let (pid, rest) = said.strip_suffix('\n')?.split_once(' ')?;
        Some((pid.to_owned(), rest.to_owned()))
    }

    /// Puts a `sleep` before the system's own that writes down how long it is to take.
    fn note_sleeps(&self) {
        let naps = self.root.join("naps");
        let _ = fs::remove_file(&naps);
        let naps = naps.display();
        let text = format!("#!/bin/sh\necho \"$*\" >>'{naps}'\nexec /bin/sleep \"$@\"\n");
        self.program("sleep", &text);
    }

    /// How many of those were for a second, as the gate's are when it waits.
    fn naps(&self) -> usize {
        let naps = fs::read_to_string(self.root.join("naps")).unwrap_or_default();
        naps.lines().filter(|nap| *nap == "1").count()
    }

    /// The directory of a gate that said this of itself, if anything, and has added nothing for so many hours.
    fn add(&self, name: &str, owner: Option<&str>, hours: u64) {
        let path = self.root.join("tmp").join(name);
        fs::create_dir(&path).unwrap();
        if let Some(owner) = owner {
            fs::write(path.join("owner"), owner).unwrap();
        }
        let then = SystemTime::now() - Duration::from_secs(hours * 60 * 60);
        fs::File::open(path).unwrap().set_modified(then).unwrap();
    }

    /// The name of the directory of a gate, which has written its number there.
    fn of(&self, gate: &Child) -> String {
        let pid = format!("pid={}", gate.id());
        let mut name = None;
        soon("the gate has no directory of its own", || {
            name = self.left().into_iter().find(|name| {
                let owner = self.root.join("tmp").join(name).join("owner");
                fs::read_to_string(owner).is_ok_and(|said| said.lines().any(|line| line == pid))
            });
            name.is_some()
        });
        name.unwrap()
    }

    /// Kills a gate outright, with all that it started, and says which directory it left. Nobody waits for it, so
    /// that its number stays taken.
    fn kill(&self, gate: &Child) -> String {
        let name = self.of(gate);
        // SAFETY: the group of a child of this test that has not been waited for.
        unsafe { libc::killpg(gate.id() as libc::pid_t, libc::SIGKILL) };
        soon("something of the killed gate goes on", || {
            let ps = Command::new("ps")
                .args(["-A", "-ww", "-o", "stat=", "-o", "pgid=", "-o", "args="])
                .output();
            let ps = String::from_utf8_lossy(&ps.unwrap().stdout).into_owned();
            let group = gate.id().to_string();
            !ps.lines().any(|line| {
                let mut words = line.split_whitespace();
                let ended = words.next().unwrap_or_default().starts_with('Z');
                !ended && (words.next() == Some(&group) || line.contains(&name))
            })
        });
        name
    }

    /// Puts an `rm` before the system's own. The first so many times that it is to remove such a directory it does
    /// this instead; `$says` has a line for each time.
    fn rm(&self, such: &str, times: u8, instead: &str) {
        let says = self.root.join("rm");
        let _ = fs::remove_file(&says);
        let says = says.display();
        self.program(
            "rm",
            &format!(
                "#!/bin/sh\nsays='{says}'\ncase \"$*\" in '-rf '{such}) echo \"$$ $(pwd) $*\" >>\"$says\"; [ $(wc -l <\"$says\") -gt {times} ] || {instead} ;; esac\nexec /bin/rm \"$@\"\n"
            ),
        );
    }

    /// Waits until that `rm` is all that is left of a gate, outside its group. Until then the gate counts as running
    /// for harness, and has the slot that the next one waits for.
    fn only_rm_is_left_of(&self, gate: libc::pid_t) {
        soon("nobody asked for the removal", || self.said("rm").is_some());
        // SAFETY: signal 0 only asks.
        let gone = || unsafe { libc::killpg(gate, 0) } != 0;
        soon("the gate has its slot until it is done", gone);
    }

    /// Whether that `rm` was still at it. It is not after this.
    fn rm_sleeps(&self) -> bool {
        soon("nobody asked for the removal", || self.said("rm").is_some());
        let (pid, _) = self.said("rm").unwrap();
        // SAFETY: the stand-in, which is there and this test's own.
        sleeps(&pid) && unsafe { libc::kill(pid.parse().unwrap(), libc::SIGKILL) == 0 }
    }

    /// Waits until this is what is left in the temporary directory of whoever runs the gate.
    fn only(&self, names: &[String]) {
        let until = Instant::now() + PATIENCE;
        loop {
            let left = self.left();
            if left == names {
                return;
            }
            assert!(
                Instant::now() < until,
                "too much is left, or too little: {left:?}, not {names:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The names in the temporary directory of whoever runs the gate.
    fn left(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.root.join("tmp"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        // The directories that the stand-in closed, when a test here failed.
        let _ = Command::new("chmod")
            .arg("-R")
            .arg("u+rwx")
            .arg(&self.root)
            .output();
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// As long as a busy machine may take.
const PATIENCE: Duration = Duration::from_secs(600);

fn soon(otherwise: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < until, "{otherwise}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether the stand-in is there, once it is the `sleep` that it ends in: a shell that is becoming another program
/// loses a signal.
fn sleeps(pid: &str) -> bool {
    let mut name = String::new();
    soon("the stand-in did not get to its sleep", || {
        let ps = Command::new("ps").args(["-o", "comm=", "-p", pid]).output();
        name = String::from_utf8(ps.unwrap().stdout).unwrap();
        name.is_empty() || name.contains("sleep")
    });
    !name.is_empty()
}

fn stop(mut gate: Child, signal: libc::c_int) -> Output {
    // SAFETY: the group of a child of this test that has not been waited for.
    unsafe { libc::killpg(gate.id() as libc::pid_t, signal) };
    soon("whoever stops the gate waits until all is gone", || {
        gate.try_wait().unwrap().is_some()
    });
    gate.wait_with_output().unwrap()
}

/// A `case` pattern for the directory of a gate, and not of its parts.
const ONE: &str = "*/harness-rust-test.??????";

/// A name like those, of which no process but this test's own says anything: two gates may run this at once.
fn like(what: &str) -> String {
    format!("harness-rust-test.{what}{}", std::process::id())
}

/// In place of `rm`: something that nobody stopped has made the directory again.
const AGAIN: &str = "exit 0";

#[test]
fn what_a_test_leaves_goes_when_its_part_ends_the_big_files_first() {
    let checkout = Checkout::new("part");
    let dir = checkout.root.join("tmp");
    let program = checkout.root.join("bin/leaves");
    fs::write(
        dir.join("programs"),
        format!("tests/leaves.rs {}\n", program.display()),
    )
    .unwrap();
    checkout.rm("*/leaves.tmp*", 1, "exec sleep 600");
    let mut part = checkout.gate("exit 1");
    let out = part.arg("--part").arg(&dir).arg("leaves").output().unwrap();
    assert!(out.stdout.starts_with(b"FAILED  leaves "), "{out:?}");
    let was = PathBuf::from(checkout.said("left").unwrap().1);
    let own = dir.join("leaves.tmp");
    assert!(was.starts_with(&own), "not in the part's own: {was:?}");
    soon("gigabytes wait for the last part to end", || {
        checkout.said("rm").is_some()
    });
    let there = ["closed/build", "closed/note"].map(|file| was.join(file).exists());
    assert_eq!(there, [false, true], "the big files go first");
    assert!(checkout.rm_sleeps(), "the part waited until it was done");
    soon("the rest stays", || !own.exists());
}

#[test]
fn nothing_is_left_when_the_gate_ends() {
    let checkout = Checkout::new("ends");
    // In a container nothing goes on after the gate. So it waits for a removal that takes a moment.
    checkout.rm(ONE, 1, AGAIN);
    checkout.note_sleeps();
    let out = checkout.gate("exit 1").output().unwrap();
    let left = checkout.left();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(checkout.said("left").is_some(), "no test ran: {out:?}");
    assert!(
        left.is_empty() || checkout.naps() >= 10,
        "left, and it did not wait for it: {left:?}"
    );
    checkout.only(&[]);
}

#[test]
fn nothing_is_left_when_the_gate_is_stopped() {
    let checkout = Checkout::new("stopped");
    // What did not hear the signal still writes there, during the removal and after it.
    for (signal, instead) in [(libc::SIGHUP, "exit 1"), (libc::SIGINT, AGAIN)] {
        let gate = checkout.halfway();
        // Of this one: the removal for the last one may still look whether anything has come back.
        checkout.rm(&format!("*/{}", checkout.of(&gate)), 2, instead);
        let out = stop(gate, signal);
        assert!(!out.status.success(), "signal {signal}: {out:?}");
        checkout.only(&[]);
    }
}

#[test]
fn nobody_waits_until_it_is_gone() {
    let checkout = Checkout::new("long");
    checkout.rm(ONE, 1, "exec sleep 600");
    let mut gate = checkout.short("exit 1").spawn().unwrap();
    soon("the gate waits until all is gone", || {
        gate.try_wait().unwrap().is_some()
    });
    checkout.only_rm_is_left_of(gate.id() as libc::pid_t);
    let out = gate.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let (_, said) = checkout.said("rm").unwrap();
    assert!(said.starts_with("/ "), "it is in the checkout: {said}");
    let there = checkout.left();
    assert_eq!(there.len(), 1, "its output stayed open until then");
    let last: Vec<_> = fs::read_dir(checkout.root.join("tmp").join(&there[0]))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        last,
        ["owner"],
        "if it is cut short, nobody can tell whose this was"
    );
    assert!(checkout.rm_sleeps(), "its output stayed open until then");
    checkout.only(&[]);
}

#[test]
fn a_signal_does_not_end_the_removal_and_whoever_sends_it_does_not_wait() {
    let checkout = Checkout::new("signalled");
    let [asked, signalled] = ["asked", "signalled"].map(|name| checkout.root.join(name));
    // The signal comes before the removal is out of the group, but for that of a part.
    for leaves in ["setsid", "bash"] {
        let real = PLACES.map(|place| Path::new(place).join(leaves));
        if let Some(real) = real.iter().find(|real| real.exists()) {
            let (asked, signalled, real) = (asked.display(), signalled.display(), real.display());
            let text = format!(
                "#!/bin/sh\ncase \"$*\" in *.tmp\\ *) ;; *) echo >'{asked}'; until [ -e '{signalled}' ] || [ ! -e '{asked}' ]; do /bin/sleep 1; done ;; esac\nexec '{real}' \"$@\"\n"
            );
            checkout.program(leaves, &text);
        }
    }
    for stopped in [true, false] {
        checkout.note_sleeps();
        for file in [&asked, &signalled] {
            let _ = fs::remove_file(file);
        }
        let mut gate = if stopped {
            checkout.halfway()
        } else {
            checkout.short("exit 1").spawn().unwrap()
        };
        checkout.rm(&format!("*/{}", checkout.of(&gate)), 1, "exec sleep 600");
        let group = gate.id() as libc::pid_t;
        // SAFETY: the group of a child of this test that has not been waited for.
        let signal = |signal| unsafe { libc::killpg(group, signal) };
        if stopped {
            // The gate hears it first. Where a signal is slow, it could find its tests gone before, and take that for
            // their end.
            // SAFETY: a child of this test that has not been waited for.
            unsafe { libc::kill(group, libc::SIGINT) };
            signal(libc::SIGINT);
        }
        soon("nobody asked for the removal", || asked.exists());
        // Whoever has no patience sends a second one.
        signal(libc::SIGTERM);
        soon("whoever stops the gate waits until all is gone", || {
            gate.try_wait().unwrap().is_some()
        });
        assert!(!stopped || checkout.naps() == 0, "it waits for a while");
        fs::write(&signalled, "").unwrap();
        checkout.only_rm_is_left_of(group);
        let out = gate.wait_with_output().unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(checkout.rm_sleeps(), "its output stayed open until then");
        checkout.only(&[]);
    }
}

#[test]
fn what_a_killed_gate_left_goes_with_the_next_one_and_nothing_else_does() {
    let checkout = Checkout::new("killed");
    let tmp = checkout.root.join("tmp");
    // This one is building, and until its tests run no process names its directory. Whoever started it has another
    // time zone than whoever starts the next, where `ps` tells its start.
    let mut builds = checkout.short("");
    builds.env("BUILDS", "exec sleep 600");
    let running = builds.env("TZ", "THERE-11:11").spawn().unwrap();
    let alive = checkout.of(&running);
    let mut killed = checkout.halfway();
    let dead = checkout.kill(&killed);

    // Beside these two: of gates in a container, which counts its own processes, so that none here has their number;
    // of one that is writing down who it is, and of one that never did; of one that is over, but for something that
    // it started; and what only looks like one. No gate runs for days, whoever counts it. For a day and a half one
    // may have been asleep, with its machine.
    let named = ["Named", "NamedLongAgo"].map(like);
    let goes_on = "n=0; while [ $n -lt 900 ]; do n=$((n + 1)); sleep 1; done";
    let mut stays = Command::new("sh")
        .args(["-c", goes_on, &named[0], &named[1]])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let over = Some("pid=99999999\n");
    let contained = Some("pid=99999999\nnumbering=1\n");
    checkout.add(&like("Inside"), contained, 0);
    checkout.add(&like("Asleep"), contained, 36);
    checkout.add(&like("Begins"), Some(""), 0);
    checkout.add(&like("NoName"), None, 72);
    checkout.add(&named[0], over, 0);
    checkout.add("somebody-elses", over, 72);
    symlink("somebody-elses", tmp.join(like("ToElse"))).unwrap();
    fs::write(tmp.join(like("AFile")), "file").unwrap();
    let mut kept = checkout.left();
    assert_eq!(
        kept.len(),
        10,
        "a running gate lost its directory: {kept:?}"
    );
    kept.retain(|name| *name != dead);
    checkout.add(&like("Rebuilt"), contained, 72);
    checkout.add(&named[1], over, 72);
    // And a number alone does not say that a gate runs. This one is now this test's.
    let reused = format!(
        "pid={}\nstarted=Thu Jan  1 00:00:00 1970\n",
        std::process::id()
    );
    checkout.add(&like("ReUsed"), Some(&reused), 0);

    // Its removal takes long, and then something makes it again.
    let instead = r#"{ [ $(wc -l <"$says") = 1 ] && exec sleep 600; exit 0; }"#;
    checkout.rm(&format!("*/{dead}"), 2, instead);
    let mut next = checkout.short("exit 0").spawn().unwrap();
    soon("the next gate waits until it is gone", || {
        next.try_wait().unwrap().is_some()
    });
    assert!(checkout.rm_sleeps(), "the next gate waits until it is gone");
    let out = next.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains(&dead), "it says what it removes: {said}");
    checkout.only(&kept);
    stays.kill().unwrap();
    for ended in [&mut stays, &mut killed] {
        ended.wait().unwrap();
    }

    // The way `harness verify` stops a gate that is over its time.
    stop(running, libc::SIGTERM);
    kept.retain(|name| *name != alive);
    assert_eq!(kept.len(), 8);
    checkout.only(&kept);
}

#[test]
fn a_gate_removes_only_what_it_knows_to_be_over_and_its_own() {
    let checkout = Checkout::new("unknown");
    let mut killed = checkout.halfway();
    let mut left = vec![checkout.kill(&killed)];
    for (asked, answer) in [
        // Where `ps` may not run, as in the sandbox of an agent on a Mac, every other gate looks gone.
        ("ps", "exit 71"),
        // The processes of another machine that shares the directory are not here either.
        ("uname", "echo elsewhere"),
        // Nor are those of a container, which can have the name of its host.
        ("readlink", "echo 'pid:[1]'"),
        // In a shared one, another user can have made it, to have something of this one removed.
        ("id", "echo 1"),
    ] {
        if asked == "id" {
            // Not one of which nobody can tell, either.
            let old = like("Rebuilt");
            checkout.add(&old, Some("pid=99999999\nnumbering=1\n"), 72);
            left.push(old);
            left.sort();
        }
        checkout.program(asked, &format!("#!/bin/sh\n{answer}\n"));
        let out = checkout.short("exit 0").output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            !said.contains("removing"),
            "whatever `{asked}` says: {said}"
        );
        checkout.only(&left);
        fs::remove_file(checkout.root.join("bin").join(asked)).unwrap();
        checkout.program("uname", UNAME);
    }
    let out = checkout.short("exit 0").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    checkout.only(&[]);
    killed.wait().unwrap();
}
