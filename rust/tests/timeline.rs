//! A real incident, replayed through the binary: `harness timeline` gives the order its records have,
//! and a review may only name the cause that two runs confirmed.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

struct Place {
    root: PathBuf,
    repo: PathBuf,
}

impl Place {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("harness-timeline-{}", std::process::id()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        Self { root, repo }
    }

    fn harness(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .current_dir(&self.repo)
            .env("HARNESS_HOME", self.root.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("HARNESS_SESSION")
            .env_remove("HARNESS_TASK")
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn git(&self, args: &[&str], written: &str, committed: &str) {
        let done = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&self.repo)
            .env("GIT_AUTHOR_DATE", written)
            .env("GIT_COMMITTER_DATE", committed)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status();
        assert!(done.unwrap().success());
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_past_incident_comes_back_in_order_and_only_a_confirmed_cause_passes() {
    let place = Place::new();
    let records = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("examples/incident");
    place.git(&["init", "-q", "-b", "main"], "", "");
    for line in std::fs::read_to_string(records.join("commits.tsv"))
        .unwrap()
        .lines()
    {
        let part: Vec<&str> = line.split('\t').collect();
        place.git(
            &["commit", "-q", "--allow-empty", "-m", part[2]],
            part[0],
            part[1],
        );
    }
    let import = |name: &str, file: &str| format!("{name}={}", records.join(file).display());
    let (ci, logs) = (import("ci", "ci.csv"), import("logs", "job.log"));
    let window = [
        "timeline",
        "--since",
        "2026-12-24T14:00:00Z",
        "--until",
        "2026-12-24T14:45:00Z",
    ];
    let (code, drawn) = place.harness(
        &[
            &window[..],
            &[
                "--import",
                &ci,
                "--import",
                &logs,
                "--match",
                "logs=FAILED|parts:",
                "--skew",
                "logs=2s",
            ],
        ]
        .concat(),
    );
    assert_eq!(code, 0, "{drawn}");
    // Every event of the window in the three files, in order; checked line by line against them.
    let expected = [
        ("14:01:37", "ci", "CI a941003 verify (Linux): success"),
        ("14:01:53", "ci", "CI a941003 installer (Linux): success"),
        (
            "14:05:17",
            "code",
            "Merge remote-tracking branch 'origin/main' into a branch",
        ),
        (
            "14:10:50",
            "code",
            "Follow a requirement from question to sign-off",
        ),
        (
            "14:11:08",
            "ci",
            "CI a941003 verify and installer (macOS): cancelled",
        ),
        ("14:11:13", "code", "Release 0.2.8"),
        ("14:12:01", "code", "Merge pull request #255"),
        ("14:12:31", "code", "Merge pull request #253"),
        (
            "14:12:35",
            "ci",
            "CI 2fcd317 verify and installer (macOS): cancelled",
        ),
        ("14:12:50", "ci", "CI 2fcd317 installer (Linux): cancelled"),
        ("14:12:51", "ci", "CI 2fcd317 verify (Linux): cancelled"),
        ("14:18:31", "ci", "CI 3b2cc86 verify (Linux): success"),
        ("14:18:47", "code", "Merge pull request #277"),
        (
            "14:18:50",
            "ci",
            "CI 3b2cc86 verify and installer (macOS): cancelled",
        ),
        ("14:19:05", "ci", "CI 3b2cc86 installer (Linux): cancelled"),
        ("14:21:40", "logs", "FAILED resources (1s)"),
        (
            "~14:23:27",
            "logs",
            "elevated_and_critical_pressure_reduce_heavy_admission_only_and_never_kill --- FAILED",
        ),
        (
            "~14:23:27",
            "logs",
            "unit tests: 1327 of 1327; parts: 53, 1 failed",
        ),
        ("~14:23:29", "ci", "CI f10fc83 verify (Linux): failure"),
        ("14:26:33", "ci", "CI f10fc83 installer (Linux): success"),
        (
            "14:26:54",
            "code",
            "Write the pressure a waiting job reads in one step",
        ),
    ];
    let cells = |line: &str| {
        line.split(" | ")
            .map(|cell| cell.trim_matches(['|', ' ']).to_string())
            .collect::<Vec<_>>()
    };
    let rows: Vec<Vec<String>> = drawn
        .lines()
        .filter(|line| line.starts_with("| "))
        .skip(1)
        .map(cells)
        .collect();
    let (holes, events): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|row| row[2] == "**no data**");
    let shown: Vec<(&str, &str, &str)> = events
        .iter()
        .map(|row| (row[0].as_str(), row[1].as_str(), row[2].as_str()))
        .collect();
    assert_eq!(shown, expected, "{drawn}");
    assert!(
        events.iter().all(|row| row[3].starts_with("commit ")
            || row[3].contains("ci.csv:")
            || row[3].contains("job.log:")),
        "{drawn}"
    );
    // What nobody recorded is said, not left out.
    for hole in [
        ("14:00:00 – 14:45:00", "deploy"),
        ("14:00:00 – 14:45:00", "config"),
        ("14:00:00 – 14:45:00", "runs"),
        ("14:23:27 – 14:45:00", "logs"),
    ] {
        assert!(
            holes
                .iter()
                .any(|row| (row[0].as_str(), row[1].as_str()) == hole),
            "{hole:?}\n{drawn}"
        );
    }

    let said = |args: &[&str], wanted: i32| {
        let (code, out) = place.harness(args);
        assert_eq!(code, wanted, "{args:?}\n{out}");
        out
    };
    said(&["task", "new", "CI is red on main"], 0);
    said(
        &[
            "hypothesis",
            "add",
            "#277 broke it",
            "--predicts",
            "its diff touches the test",
        ],
        0,
    );
    said(
        &[
            "hypothesis",
            "add",
            "a half-written file reads as no pressure",
            "--predicts",
            "it fails only when written in place",
        ],
        0,
    );
    assert!(said(&["hypothesis", "confirm", "H1"], 1).contains("proves nothing"));
    said(
        &[
            "hypothesis",
            "refute",
            "H1",
            "--by",
            "git show f10fc83: version numbers and the changelog",
        ],
        0,
    );
    // Stand-ins for the two versions of the test: the real ones were run 700 times each (examples/incident).
    let run = |command: &str, exit: i32| {
        let out = said(&["prove", "--", "sh", "-c", command], exit);
        let from = out.find("E-").expect("an evidence id");
        out[from..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>()
    };
    let (with, without) = (run("echo in place; exit 1", 1), run("echo renamed", 0));
    let review = place.repo.join("review.md");
    let lint = |cause: &str, wanted: i32| {
        std::fs::write(&review, format!("**CI went red on main** because a test raced with itself.\n\n## Root cause\n\n{cause}\n")).unwrap();
        said(&["report", "lint", "review.md"], wanted)
    };
    assert!(lint("#277 came first.", 2).contains("cites no hypothesis"));
    assert!(lint("H1: the merge.", 2).contains("H1 is refuted"));
    assert!(lint("H2: a half-written file.", 2).contains("H2 is open"));
    lint("Unknown: H2 is still open.", 0);
    said(
        &[
            "hypothesis",
            "confirm",
            "H2",
            "--with",
            &with,
            "--without",
            &without,
        ],
        0,
    );
    lint("H2: a half-written file.", 0);
}
