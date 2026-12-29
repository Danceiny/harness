//! Two homes and the loopback interface between them: what one holds reaches the other, and nobody else.
use super::*;
use crate::testutil::Env;
use crate::util::Moment;

struct Machine(PathBuf);

impl Machine {
    fn new(name: &str) -> Machine {
        let at = std::env::temp_dir().join(format!("harness-peer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        Machine(at)
    }

    fn remember(&self, name: &str, text: &str) {
        let meta = MemoryMeta {
            name: name.into(),
            kind: "user".into(),
            project: "*".into(),
            updated: util::iso(util::now()),
            text: text.into(),
            ..MemoryMeta::default()
        };
        memory::put_in(&self.0, &meta).unwrap();
    }

    /// A record this machine wrote at `at`, rather than at this instant.
    fn remembered_at(&self, name: &str, text: &str, at: Moment) {
        let meta = MemoryMeta {
            name: name.into(),
            kind: "user".into(),
            project: "*".into(),
            updated: util::iso(at),
            text: text.into(),
            ..MemoryMeta::default()
        };
        memory::put_in(&self.0, &meta).unwrap();
    }

    fn knows(&self) -> Vec<(String, String)> {
        memory::memories_in(&self.0)
            .into_iter()
            .map(|meta| (meta.name, meta.text))
            .collect()
    }

    fn lessons(&self) -> Vec<(String, i64)> {
        memory::lessons_in(&self.0)
            .into_iter()
            .map(|lesson| (lesson.text, lesson.count))
            .collect()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn listen() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let at = listener.local_addr().unwrap();
    (listener, at)
}

fn paired(a: &Machine, b: &Machine) {
    let (listener, at) = listen();
    let home = a.0.clone();
    let code = new_code().unwrap();
    let shown = code.clone();
    let waiting = std::thread::spawn(move || {
        pair(&listener, &home, &shown, "laptop", Duration::from_secs(20))
    });
    // As a human types it.
    let typed = code.to_lowercase().replace('-', " ");
    assert_eq!(join(&b.0, at, &typed, "desk").unwrap().name, "laptop");
    assert_eq!(waiting.join().unwrap().unwrap().name, "desk");
}

/// One sync, `from` asking `to`.
fn sync(from: &Machine, to: &Machine) -> Result<Changed> {
    let (listener, at) = listen();
    let home = to.0.clone();
    let answering = std::thread::spawn(move || {
        answer(listener.accept().unwrap().0, &home, None, "x").map(|_| ())
    });
    let asked = sync_with(&from.0, at);
    let answered = answering.join().unwrap();
    let changed = asked?.1;
    answered?;
    Ok(changed)
}

#[test]
fn two_paired_machines_converge_and_a_removal_arrives() {
    // `sync` goes by the clock of this process, and a test beside this one may have set it: `HARNESS_NOW` is
    // process-wide. So this test holds the lock that such a test holds. The others say what every clock reads,
    // or do not depend on it.
    let _clock = Env::none();
    let at = util::now();
    let ago = |seconds| at - chrono::Duration::seconds(seconds);
    let (a, b) = (Machine::new("a1"), Machine::new("b1"));
    a.remembered_at("tabs", "Indent with tabs", ago(10));
    b.remembered_at("short", "Answer briefly", ago(10));
    memory::peer_lesson(
        &b.0,
        "Count orders, not rows",
        "*",
        "d1",
        "2026-01-01T00:00:00+00:00",
    )
    .unwrap();
    memory::peer_lesson_count(&b.0, "*", "d1", 2).unwrap();
    paired(&a, &b);
    sync(&a, &b).unwrap();
    let both = vec![
        ("short".to_string(), "Answer briefly".to_string()),
        ("tabs".to_string(), "Indent with tabs".to_string()),
    ];
    assert_eq!(a.knows(), both);
    assert_eq!(b.knows(), both);
    assert_eq!(a.lessons(), [("Count orders, not rows".to_string(), 2)]);
    assert_eq!(
        sync(&a, &b).unwrap(),
        Changed::default(),
        "nothing changed, nothing is taken"
    );

    // One is away: it removes a record and rewrites another, and catches up later, asked from the other side.
    std::fs::remove_file(a.0.join("memory/short.md")).unwrap();
    a.remembered_at("tabs", "Indent with four spaces", ago(3));
    sync(&b, &a).unwrap();
    assert_eq!(
        b.knows(),
        [("tabs".to_string(), "Indent with four spaces".to_string())]
    );
    assert_eq!(a.knows(), b.knows(), "a removal does not come back");
    let replaced: Vec<_> = std::fs::read_dir(b.0.join("peers/replaced"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(
        std::fs::read_to_string(replaced[0].path()).unwrap(),
        "Indent with tabs\n",
        "the other version is kept"
    );
}

#[test]
fn of_two_changes_the_later_one_stays() {
    let (a, b) = (Machine::new("a2"), Machine::new("b2"));
    let at = util::now();
    let ago = |seconds| at - chrono::Duration::seconds(seconds);
    a.remembered_at("tabs", "first", ago(10));
    sync_at(&a, &b, ago(9));
    b.remembered_at("tabs", "from the desk", ago(5));
    a.remembered_at("tabs", "from the laptop, later", ago(3));
    // The earlier change is synced last, and still loses.
    records_at(&a.0, ago(2).timestamp_millis()).unwrap();
    sync_at(&b, &a, at);
    assert_eq!(a.knows()[0].1, "from the laptop, later");
    assert_eq!(b.knows(), a.knows());
}

#[test]
fn a_stranger_and_a_wrong_code_get_nothing() {
    let (a, b) = (Machine::new("a3"), Machine::new("b3"));
    a.remember("secretive", "Only for my own machines");

    let (listener, at) = listen();
    let home = a.0.clone();
    let waiting = std::thread::spawn(move || {
        pair(
            &listener,
            &home,
            "AAAA-AAAA-AAAA-AAAA",
            "laptop",
            Duration::from_secs(3),
        )
    });
    assert!(join(&b.0, at, "BBBB-BBBB-BBBB-BBBB", "desk").is_err());
    assert!(waiting.join().unwrap().is_err());
    assert!(peers(&a.0).unwrap().is_empty() && peers(&b.0).unwrap().is_empty());

    assert!(sync(&b, &a).is_err(), "never paired");
    assert!(b.knows().is_empty());

    paired(&a, &b);
    remove(&a.0, &peers(&a.0).unwrap()[0].id).unwrap();
    assert!(sync(&b, &a).is_err(), "removed");
    assert!(b.knows().is_empty());
}

#[test]
fn what_the_other_side_sends_is_checked() {
    let a = Machine::new("a4");
    let now = util::now().timestamp_millis();
    let note = |name: &str, kind: &str, text: &str| Item {
        key: format!("m:{name}"),
        stamp: Stamp {
            rev: "r".into(),
            at: i64::MAX,
            gone: false,
        },
        note: Some(Note {
            name: name.into(),
            kind: kind.into(),
            project: "*".into(),
            text: text.into(),
            ..Note::default()
        }),
        lesson: None,
    };
    let long = "x".repeat(LONGEST_MEMORY + 1);
    let bad = [
        note("../escape", "user", "t"),
        note("fine", "root", "t"),
        note("fine", "user", &long),
        note("fine", "user", " "),
    ];
    assert_eq!(apply_at(&a.0, &bad, now).unwrap(), Changed::default());
    assert!(a.knows().is_empty() && !a.0.join("escape.md").exists());

    let fine = [note("fine", "user", "ok")];
    assert_eq!(apply_at(&a.0, &fine, now).unwrap().taken, 1);
    let index: BTreeMap<String, Stamp> = load(&a.0.join("peers/index.json")).unwrap();
    assert!(
        index["m:fine"].at <= now,
        "a clock far ahead does not win for ever"
    );
}

#[test]
fn a_machine_that_serves_answers_who_is_there_without_its_name() {
    let socket = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    let at = socket.local_addr().unwrap();
    std::thread::spawn(move || announce(&socket, "abc123", 4321));
    let found = discover(at, Duration::from_millis(600)).unwrap();
    assert_eq!(
        found,
        [(
            "abc123".to_string(),
            SocketAddr::from(([127, 0, 0, 1], 4321))
        )]
    );
}

#[test]
fn two_serving_machines_converge_with_nobody_typing_anything() {
    let (a, b) = (Machine::new("a5"), Machine::new("b5"));
    paired(&a, &b);
    let ((first, at_a), (second, at_b)) = (listen(), listen());
    for (machine, at) in [(&a, at_b), (&b, at_a)] {
        update_peers(&machine.0, |all| all[0].at = at.to_string()).unwrap();
    }
    a.remember("tabs", "Indent with tabs");
    b.remember("short", "Answer briefly");
    // Nobody answers the question here: the addresses above are what they go by.
    let nobody = SocketAddr::from(([127, 0, 0, 1], 9));
    for (listener, home) in [(first, a.0.clone()), (second, b.0.clone())] {
        std::thread::spawn(move || {
            serve_on(
                listener,
                &home,
                "x",
                Duration::from_millis(300),
                nobody,
                |_| {},
            )
        });
    }
    let end = Instant::now() + Duration::from_secs(15);
    while (a.knows().len() < 2 || b.knows().len() < 2) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(a.knows(), b.knows());
    assert_eq!(a.knows().len(), 2);
}

// A machine whose clock reads earlier than the records it already holds: it was put right after running
// fast, it came back from a snapshot, or — as the unit tests themselves do — something pinned it. The
// clock cannot order two records it is behind, so the time each record says it was written has to.

/// This machine's clock, an hour behind the records on both machines, in milliseconds.
fn an_hour_behind(at: Moment) -> i64 {
    (at - chrono::Duration::hours(1)).timestamp_millis()
}

/// One exchange, `from` asking `to`, with the clock on both machines read as `at`. These tests say what every
/// clock reads, because `HARNESS_NOW` is process-wide: a test beside them that pins it would otherwise decide
/// what they measure — which is the very thing being fixed here.
fn sync_at(from: &Machine, to: &Machine, at: Moment) {
    let now = at.timestamp_millis();
    let theirs = records_at(&from.0, now).unwrap();
    apply_at(&to.0, &theirs, now).unwrap();
    let back = records_at(&to.0, now).unwrap();
    apply_at(&from.0, &back, now).unwrap();
}

#[test]
fn a_clock_behind_the_records_here_still_takes_the_peers_later_change() {
    let (a, b) = (Machine::new("a6"), Machine::new("b6"));
    let at = util::now();
    a.remembered_at("tabs", "first", at - chrono::Duration::seconds(10));
    paired(&a, &b);
    sync_at(&a, &b, at - chrono::Duration::seconds(9));

    // Both wrote while their own clocks were right, b first and a after it.
    b.remembered_at("tabs", "from the desk", at - chrono::Duration::seconds(5));
    a.remembered_at(
        "tabs",
        "from the laptop, later",
        at - chrono::Duration::seconds(3),
    );
    let from_a = records_at(&a.0, at.timestamp_millis()).unwrap();

    // b's clock now reads an hour before either of them.
    assert_eq!(
        apply_at(&b.0, &from_a, an_hour_behind(at)).unwrap(),
        Changed {
            taken: 1,
            removed: 0
        }
    );
    assert_eq!(
        b.knows(),
        [("tabs".to_string(), "from the laptop, later".to_string())],
        "the later change is taken, however far behind the clock here reads"
    );
}

#[test]
fn a_change_made_while_the_clock_reads_early_is_later_than_what_it_replaces() {
    let (a, b) = (Machine::new("a7"), Machine::new("b7"));
    let at = util::now();
    a.remembered_at("tabs", "first", at - chrono::Duration::seconds(10));
    paired(&a, &b);
    sync_at(&a, &b, at - chrono::Duration::seconds(9));

    a.remembered_at(
        "tabs",
        "from the laptop, later",
        at - chrono::Duration::seconds(3),
    );
    let from_a = records_at(&a.0, an_hour_behind(at)).unwrap();
    assert_eq!(
        apply_at(&b.0, &from_a, at.timestamp_millis()).unwrap(),
        Changed {
            taken: 1,
            removed: 0
        }
    );
    assert_eq!(
        b.knows(),
        [("tabs".to_string(), "from the laptop, later".to_string())],
        "a change dated by a clock that reads early still beats the record it replaces"
    );
}

#[test]
fn a_removal_made_while_the_clock_reads_early_still_reaches_the_other_side() {
    let (a, b) = (Machine::new("a8"), Machine::new("b8"));
    let at = util::now();
    a.remembered_at("tabs", "first", at - chrono::Duration::seconds(10));
    paired(&a, &b);
    sync_at(&a, &b, at - chrono::Duration::seconds(9));

    std::fs::remove_file(a.0.join("memory/tabs.md")).unwrap();
    let from_a = records_at(&a.0, an_hour_behind(at)).unwrap();
    assert_eq!(
        apply_at(&b.0, &from_a, at.timestamp_millis()).unwrap(),
        Changed {
            taken: 0,
            removed: 1
        }
    );
    assert!(
        b.knows().is_empty(),
        "a removal dated by a clock that reads early still reaches the other side"
    );
}

#[test]
fn a_clock_far_ahead_does_not_win_for_ever() {
    let (a, b) = (Machine::new("a9"), Machine::new("b9"));
    let now = util::now();
    // a's record claims the year 3000 — a machine with a wild clock wrote it.
    a.remembered_at(
        "tabs",
        "from the wild clock",
        chrono::DateTime::parse_from_rfc3339("3000-01-01T00:00:00Z")
            .unwrap()
            .into(),
    );
    paired(&a, &b);
    sync_at(&a, &b, now - chrono::Duration::seconds(5));
    assert_eq!(
        b.knows(),
        [("tabs".to_string(), "from the wild clock".to_string())],
        "it wins once: nothing here says the clock there is wrong"
    );

    // b writes its own, by a clock that is right. It is later, and it has to win.
    b.remembered_at("tabs", "b's own later edit", now);
    sync_at(&b, &a, now);
    assert_eq!(
        a.knows(),
        [("tabs".to_string(), "b's own later edit".to_string())],
        "and not again: the year 3000 does not sit in the index beating everything after it"
    );
    assert_eq!(b.knows(), a.knows());
}

/// Inside one second the product promises less than "the later change wins", and `docs/concepts.md` says so.
/// Two machines still agree; which record they agree on is settled by the content's digest, not by who wrote last.
#[test]
fn two_changes_inside_one_second_agree_but_not_on_who_was_later() {
    let mut kept = Vec::new();
    for (first, second) in [
        ("from the desk", "from the laptop, later"),
        ("from the laptop, later", "from the desk"),
    ] {
        let (a, b) = (Machine::new("a10"), Machine::new("b10"));
        let at = util::now();
        a.remembered_at("tabs", "first", at - chrono::Duration::seconds(10));
        paired(&a, &b);
        sync_at(&a, &b, at - chrono::Duration::seconds(9));

        // Both inside one second: b writes, a writes after it. `util::iso` keeps the second, not the moment.
        b.remembered_at("tabs", first, at);
        a.remembered_at("tabs", second, at);
        sync_at(&b, &a, at);
        assert_eq!(a.knows(), b.knows(), "they agree, whichever one wins");
        kept.push(a.knows()[0].1.clone());
    }
    assert_eq!(
        kept[0], kept[1],
        "and they agree on the same text both ways round, so it is the digest that chose it, not who was later"
    );
}
