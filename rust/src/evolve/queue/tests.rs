//! Tests for the research queue: every candidate carries its source, hypothesis, expected impact,
//! budget and falsification condition; unknown estimates are unknown, never zero; duplicates merge;
//! the top three come with their reasons; rejected hypotheses return only on new evidence; the
//! exploration allowance and manual scores are adjustable; a review compares prediction with actual.

use super::*;
use crate::evidence::{self, CommandSpec};
use crate::paths::Project;
use crate::testutil::{self, Home};
use crate::util;

struct World {
    _home: Home,
    repo: PathBuf,
    project: Project,
    task: tasks::Task,
}

fn world(prefix: &str) -> World {
    let home = Home::new(prefix);
    let repo = home.dir.path().join("repo");
    testutil::repository(&repo);
    std::fs::create_dir_all(repo.join(".harness")).unwrap();
    std::fs::write(
        repo.join(".harness/project.toml"),
        "[project]\nid = \"demo\"\n",
    )
    .unwrap();
    testutil::git(&repo, &["git", "add", "-A"]);
    testutil::git(
        &repo,
        &[
            "git",
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "base",
        ],
    );
    std::fs::create_dir_all(paths::home()).unwrap();
    std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
    crate::config::forget();
    let project = Project::new(&repo);
    let task = tasks::create(
        &repo,
        None,
        "Ship the filter",
        "",
        "",
        None,
        true,
        &[],
        &[],
        &[],
        None,
    )
    .unwrap();
    World {
        _home: home,
        repo,
        project,
        task,
    }
}

fn prove(world: &World, command: &str) -> evidence::Evidence {
    evidence::run_recorded(
        &world.project,
        &CommandSpec::Shell(command.to_string()),
        "",
        &world.task.id,
        None,
        &[],
        false,
        None,
    )
    .unwrap()
}

fn block(task: &str, marks: &[&str], at: &str, session: &str) -> Value {
    journal::log(
        "stop.block",
        None,
        vec![
            ("ts", Value::String(at.to_string())),
            ("task", Value::String(task.to_string())),
            ("session", Value::String(session.to_string())),
            (
                "open",
                Value::Array(marks.iter().map(|m| Value::String(m.to_string())).collect()),
            ),
        ],
    )
}

#[test]
fn every_candidate_carries_source_hypothesis_impact_budget_and_falsification() {
    let world = world("queue-fields-");
    // A hand fix: the same command failed, then passed, on one commit.
    let failed = prove(&world, "test -f ready");
    assert_ne!(failed.exit_code, 0);
    std::fs::write(world.repo.join("ready"), "").unwrap();
    let passed = prove(&world, "test -f ready");
    assert_eq!(passed.exit_code, 0);

    let queue = queue().unwrap();
    assert_eq!(queue.ranked.len(), 1, "{queue:#?}");
    let entry = &queue.ranked[0];
    assert_eq!(entry.plan.source_kind, "hand-fix");
    assert_eq!(
        entry.plan.source,
        vec![failed.id.clone(), passed.id.clone()]
    );
    assert!(
        entry.plan.hypothesis.contains("test -f ready"),
        "{}",
        entry.plan.hypothesis
    );
    assert!(
        entry
            .plan
            .falsification
            .contains("passes on the failing run's tree"),
        "{}",
        entry.plan.falsification
    );
    assert_eq!(entry.plan.repeat, Estimate::known(1.0));
    assert_eq!(entry.plan.impact, Estimate::known(1.0));
    // Verify time is measured from the two recorded runs; tokens and cost are not measured
    // anywhere, so they are unknown — never zero.
    let verify = entry
        .plan
        .budget_seconds
        .value()
        .expect("verify time is measured from the two recorded runs");
    assert!(
        verify > 0.0,
        "a recorded run takes positive time, even when it is fast: {verify}"
    );
    assert!(
        entry.plan.budget_tokens.is_unknown(),
        "tokens must be unknown, not zero"
    );
    assert!(
        entry.plan.budget_cost_micro.is_unknown(),
        "cost must be unknown, not zero"
    );
    // The score is known: repeat × impact ÷ verify seconds (the measured proxy).
    assert!(entry.score.is_some(), "{:#?}", entry.reasons);
    assert!(
        entry
            .reasons
            .iter()
            .any(|r| r.contains("repeat 1") && r.contains("impact 1")),
        "{:#?}",
        entry.reasons
    );
    assert!(
        entry
            .reasons
            .iter()
            .any(|r| r.contains("median of 2 recorded run(s)")),
        "{:#?}",
        entry.reasons
    );
}

#[test]
fn duplicates_merge_and_a_shared_wall_is_one_candidate_with_marks_as_evidence() {
    let world = world("queue-merge-");
    // Two refusals at the same moments reported D1 and D2 together: one incident, one candidate.
    block(&world.task.id, &["D1", "D2"], "2026-12-21T01:00:00Z", "s1");
    block(&world.task.id, &["D1", "D2"], "2026-12-21T01:01:00Z", "s1");
    // A second task hits the same generic mark `verify` twice.
    block(&world.task.id, &["verify"], "2026-12-21T02:00:00Z", "s1");
    block("T-other", &["verify"], "2026-12-21T02:05:00Z", "s2");
    let queue = queue().unwrap();
    let stalls: Vec<&Entry> = queue
        .ranked
        .iter()
        .filter(|e| e.plan.source_kind == "stall")
        .collect();
    assert_eq!(stalls.len(), 2, "{stalls:#?}");
    let shared = stalls
        .iter()
        .find(|e| e.plan.marks.contains(&"verify".to_string()))
        .unwrap();
    assert_eq!(shared.plan.marks, vec!["verify".to_string()]);
    assert_eq!(
        shared.plan.task, "",
        "a wall met in two tasks belongs to neither alone"
    );
    assert_eq!(
        shared.plan.repeat,
        Estimate::known(2.0),
        "two distinct sessions"
    );
    assert_eq!(shared.plan.impact, Estimate::known(2.0), "two refusals");
    assert!(shared.plan.source.contains(&"stall:verify".to_string()));
    assert!(
        shared
            .reasons
            .iter()
            .any(|r| r.contains("2 distinct session(s), 2 task(s)")),
        "{:#?}",
        shared.reasons
    );

    let own = stalls
        .iter()
        .find(|e| e.plan.marks.contains(&"D1".to_string()))
        .unwrap();
    assert_eq!(
        own.plan.marks,
        vec!["D1".to_string(), "D2".to_string()],
        "the incident's marks merge"
    );
    assert_eq!(own.plan.task, world.task.id);
    assert_eq!(
        own.observations, 2,
        "two refusals, not four: one incident per moment"
    );
}

#[test]
fn the_top_three_come_with_their_ranking_reasons() {
    let world = world("queue-top3-");
    // A recorded run gives the task a measured verify time, so the scores are known. It sleeps
    // 50 ms so the recorded duration is clearly positive on a fast CI runner.
    prove(&world, "sleep 0.05");
    // Three walls with different repetition.
    block(&world.task.id, &["D1"], "2026-12-21T01:00:00Z", "s1");
    block(&world.task.id, &["D1"], "2026-12-21T01:01:00Z", "s2");
    block(&world.task.id, &["D1"], "2026-12-21T01:02:00Z", "s3");
    block(&world.task.id, &["verify"], "2026-12-21T02:00:00Z", "s1");
    block(&world.task.id, &["verify"], "2026-12-21T02:01:00Z", "s1");
    block(&world.task.id, &["M-1"], "2026-12-21T03:00:00Z", "s1");
    block(&world.task.id, &["M-1"], "2026-12-21T03:01:00Z", "s1");
    let queue = queue().unwrap();
    let top3: Vec<&Entry> = queue.ranked.iter().take(3).collect();
    assert_eq!(top3.len(), 3);
    // D1 is met in 3 sessions (repeat 3, impact 3) and ranks first; `verify` (repeat 1, impact 2)
    // and `M-1` (repeat 1, impact 2) follow, with the tie broken by id.
    assert_eq!(top3[0].plan.marks, vec!["D1".to_string()], "{top3:#?}");
    assert!(top3[0].score.unwrap() > top3[1].score.unwrap());
    for (at, entry) in top3.iter().enumerate() {
        assert!(entry.score.is_some(), "entry {at} has a known score");
        assert!(
            entry
                .reasons
                .iter()
                .any(|r| r.contains("repeat") && r.contains("impact") && r.contains("verify cost")),
            "entry {at} says how its score was computed: {:#?}",
            entry.reasons
        );
        assert!(
            entry.reasons.iter().any(|r| r.contains("distinct session")),
            "entry {at} says how many sessions met it: {:#?}",
            entry.reasons
        );
    }
}

#[test]
fn an_upstream_change_since_the_task_base_is_a_candidate_with_unknown_impact() {
    let world = world("queue-upstream-");
    // A commit on main after the task's base that touches a pin file, and origin/main pointing at it.
    std::fs::write(world.repo.join(".harness/tools.toml"), "version = 1\n").unwrap();
    testutil::git(&world.repo, &["git", "add", "-A"]);
    testutil::git(
        &world.repo,
        &[
            "git",
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "upstream pin moved",
        ],
    );
    let head = util::git_head(&world.repo);
    testutil::git(
        &world.repo,
        &["git", "update-ref", "refs/remotes/origin/main", &head],
    );

    let queue = queue().unwrap();
    let upstream: Vec<&Entry> = queue
        .ranked
        .iter()
        .chain(queue.exploration.iter())
        .filter(|e| e.plan.source_kind == "upstream")
        .collect();
    assert_eq!(upstream.len(), 1, "{queue:#?}");
    let entry = upstream[0];
    assert_eq!(entry.plan.task, world.task.id);
    assert!(
        entry.plan.marks[0].starts_with(".harness/tools.toml@"),
        "{:?}",
        entry.plan.marks
    );
    assert!(
        entry.plan.source.iter().any(|s| s.starts_with("commit:")),
        "{:?}",
        entry.plan.source
    );
    // An upstream change's impact and cost have not been measured: unknown, not zero.
    assert!(entry.plan.impact.is_unknown());
    assert!(entry.plan.repeat.is_unknown());
    assert!(entry.plan.budget_tokens.is_unknown());
    assert!(entry.plan.budget_cost_micro.is_unknown());
    assert!(
        entry.score.is_none(),
        "an unknown factor makes the score unknown"
    );
    assert!(
        entry.reasons.iter().any(|r| r.contains("score unknown")),
        "{:#?}",
        entry.reasons
    );
    assert!(
        entry.plan.falsification.contains("pin moves back"),
        "{}",
        entry.plan.falsification
    );
    // Unknown scores sort after every known one.
    let known = queue.ranked.iter().position(|e| e.score.is_some());
    let unknown = queue.ranked.iter().position(|e| e.score.is_none());
    if let (Some(k), Some(u)) = (known, unknown) {
        assert!(k < u, "known scores come before unknown ones");
    }
}

#[test]
fn a_rejected_hypothesis_returns_only_when_new_evidence_appears() {
    let world = world("queue-reject-");
    block(&world.task.id, &["M-7"], "2026-12-21T01:00:00Z", "s1");
    block(&world.task.id, &["M-7"], "2026-12-21T01:01:00Z", "s1");
    let before = queue().unwrap();
    let entry = before
        .ranked
        .iter()
        .find(|e| e.plan.marks == vec!["M-7".to_string()])
        .unwrap()
        .clone();
    let rejected = reject(&entry.id, "not worth a check: the message is a one-off").unwrap();
    assert_eq!(rejected.id, entry.id);
    assert_eq!(rejected.evidence_seen, vec!["stall:M-7".to_string()]);

    let after = queue().unwrap();
    assert!(
        !after.ranked.iter().any(|e| e.id == entry.id),
        "a rejected hypothesis leaves the queue"
    );
    assert_eq!(after.suppressed.len(), 1);
    assert_eq!(after.suppressed[0].id, entry.id);
    assert!(after.reopened.is_empty());

    // The same evidence again (same mark, same times) does not bring it back.
    let again = queue().unwrap();
    assert!(!again.ranked.iter().any(|e| e.id == entry.id));
    assert!(again.reopened.is_empty());

    // New evidence: a newer refusal against the same mark. The same hypothesis returns, marked.
    block(&world.task.id, &["M-7"], "2026-12-21T05:00:00Z", "s2");
    let reopened = queue().unwrap();
    assert!(
        reopened.ranked.iter().all(|e| e.id != entry.id),
        "it returns under reopened, not as a new candidate"
    );
    let back = reopened
        .reopened
        .iter()
        .find(|e| e.id == entry.id)
        .expect("reopened on newer evidence");
    assert!(
        back.reopened
            .as_deref()
            .unwrap_or("")
            .contains("newer evidence"),
        "{:?}",
        back.reopened
    );
    assert!(back.reasons[0].contains("reopened"), "{:?}", back.reasons);
    assert_eq!(
        back.plan.repeat,
        Estimate::known(2.0),
        "the new session counts"
    );

    // Undo: the rejection is removed and the hypothesis is a candidate again.
    unreject(&entry.id).unwrap();
    assert!(rejections().is_empty());
    let plain = queue().unwrap();
    assert!(plain.ranked.iter().any(|e| e.id == entry.id));
    assert!(plain.suppressed.is_empty());
    assert!(plain.reopened.is_empty());
}

#[test]
fn exploration_allowance_and_manual_adjustments_change_the_queue() {
    let world = world("queue-explore-");
    prove(&world, "sleep 0.05");
    // Ten high-repetition walls (D1 met in 3 sessions, D2..D10 in 2 sessions each): enough to fill
    // every ranked slot without the exploration allowance.
    for (index, session) in ["s1", "s2", "s3"].iter().enumerate() {
        block(
            &world.task.id,
            &["D1"],
            &format!("2026-12-21T01:0{index}:00Z"),
            session,
        );
    }
    for (index, mark) in (2..=10).map(|n| format!("D{n}")).enumerate() {
        let base = 2 + index;
        block(
            &world.task.id,
            &[&mark],
            &format!("2026-12-21T{base:02}:00:00Z"),
            "s1",
        );
        block(
            &world.task.id,
            &[&mark],
            &format!("2026-12-21T{base:02}:01:00Z"),
            "s2",
        );
    }
    // Two low-repetition walls, each met twice in one session: the lowest scores in the queue.
    block(&world.task.id, &["M-99"], "2026-12-21T15:00:00Z", "s9");
    block(&world.task.id, &["M-99"], "2026-12-21T15:01:00Z", "s9");
    block(&world.task.id, &["M-98"], "2026-12-21T16:00:00Z", "s8");
    block(&world.task.id, &["M-98"], "2026-12-21T16:01:00Z", "s8");

    // Default: 10 slots, 20% held (2 picks) for low-repetition candidates — the two one-session
    // walls get in through the allowance although their scores are the lowest.
    let default = queue().unwrap();
    assert_eq!(default.slots, 10);
    assert_eq!(default.explore_percent, 20);
    assert_eq!(default.ranked.len(), 8, "10 slots − 2 held for exploration");
    assert_eq!(
        default.exploration.len(),
        2,
        "20% of 10 slots rounds up to 2"
    );
    let picked: Vec<&str> = default
        .exploration
        .iter()
        .map(|e| e.plan.marks[0].as_str())
        .collect();
    assert!(
        picked.contains(&"M-99") && picked.contains(&"M-98"),
        "{picked:?}"
    );
    assert!(default.exploration.iter().all(|e| e.kind == "exploration"));
    assert!(default
        .exploration
        .iter()
        .all(|e| e.reasons[0].contains("exploration pick")));
    let ranked_marks: Vec<&str> = default
        .ranked
        .iter()
        .map(|e| e.plan.marks[0].as_str())
        .collect();
    assert!(ranked_marks.contains(&"D1"), "{ranked_marks:?}");
    assert!(
        !ranked_marks.contains(&"M-99") && !ranked_marks.contains(&"M-98"),
        "{ranked_marks:?}"
    );
    let scores: Vec<f64> = default.ranked.iter().map(|e| e.score.unwrap()).collect();
    assert!(
        scores.windows(2).all(|w| w[0] >= w[1]),
        "ranked best first: {scores:?}"
    );

    // Adjust: 3 slots, no exploration — the top 3 by score, none held back.
    save_settings(Some(3), None, Some(true)).unwrap();
    let off = queue().unwrap();
    assert_eq!(off.slots, 3);
    assert!(off.exploration.is_empty());
    assert_eq!(off.ranked.len(), 3);
    assert_eq!(
        off.ranked[0].plan.marks[0], "D1",
        "the 3-session wall ranks first"
    );
    let top: Vec<f64> = off.ranked.iter().map(|e| e.score.unwrap()).collect();
    assert!(top[0] > top[1] && top[1] >= top[2], "{top:?}");

    // Exploration on at 50% of 4 slots: 2 held for the two low-repetition candidates.
    save_settings(Some(4), Some(50), Some(false)).unwrap();
    let half = queue().unwrap();
    assert_eq!(half.explore_percent, 50);
    assert_eq!(half.ranked.len(), 2);
    assert_eq!(half.exploration.len(), 2);
    let picked: Vec<&str> = half
        .exploration
        .iter()
        .map(|e| e.plan.marks[0].as_str())
        .collect();
    assert!(
        picked.contains(&"M-99") && picked.contains(&"M-98"),
        "{picked:?}"
    );

    // Manual: a human's score replaces the computed one for one candidate and moves it to the top.
    save_settings(Some(3), None, Some(true)).unwrap();
    let before = queue().unwrap();
    let lowest = before.ranked.last().unwrap().clone();
    // A manual score far above every computed one (verify time varies with the machine).
    let manual = set_manual(
        &lowest.id,
        Some(1.0e9),
        "the human says this blocks the release",
    )
    .unwrap();
    assert_eq!(manual.score, Some(1.0e9));
    let after = queue().unwrap();
    assert_eq!(
        after.ranked[0].id, lowest.id,
        "the manual score orders it first"
    );
    assert!(after.ranked[0].manual);
    assert_eq!(after.ranked[0].kind, "manual");
    assert_eq!(after.ranked[0].effective_score, Some(1.0e9));
    assert_eq!(
        after.ranked[0].score, lowest.score,
        "the computed score is kept beside the manual one"
    );
    assert!(
        after.ranked[0]
            .reasons
            .iter()
            .any(|r| r.contains("manual score 1000000000")),
        "{:#?}",
        after.ranked[0].reasons
    );
    assert_eq!(after.manual.len(), 1);
    // A manual score on a candidate nobody has is refused.
    assert!(set_manual("Q-00000000", Some(1.0), "").is_err());
    // Clearing the manual score restores the computed order.
    set_manual(&lowest.id, None, "").unwrap();
    let cleared = queue().unwrap();
    assert_eq!(
        cleared.ranked,
        before.ranked.iter().take(3).cloned().collect::<Vec<_>>()
    );
    assert!(cleared.manual.is_empty());
}

#[test]
fn a_review_compares_prediction_with_actual_round_and_evidence() {
    let world = world("queue-review-");
    // A wall met in two sessions. Before it, a slow recorded run (the predicted verify time);
    // after it, a fast one (the actual verify time).
    prove(&world, "sleep 0.2");
    block(&world.task.id, &["D1"], "2026-12-21T01:00:00Z", "s1");
    block(&world.task.id, &["D1"], "2026-12-21T01:01:00Z", "s2");
    let queue = queue().unwrap();
    let entry = queue
        .ranked
        .iter()
        .find(|e| e.plan.marks == vec!["D1".to_string()])
        .unwrap()
        .clone();
    assert_eq!(entry.plan.impact, Estimate::known(2.0));

    // An economics round (from #17): one call reserved and settled for the task's candidate, and
    // one effective delivery named after the task.
    crate::economics::ledger::create_round("q-round", Some(100_000), Some(2.0), None, None)
        .unwrap();
    let event = crate::economics::ledger::Event {
        event_id: "ev-1".to_string(),
        call_id: "call-1".to_string(),
        run: "run-1".to_string(),
        candidate: format!("cand-{}", world.task.id),
        mainline: "main".to_string(),
        model: "sonnet".to_string(),
        session: "rsi".to_string(),
        attempt: 1,
        usage: Some(crate::economics::ledger::Usage {
            input: 20_000,
            output: 2_000,
            ..Default::default()
        }),
        ..Default::default()
    };
    let reserved = crate::economics::ledger::reserve("q-round", &event, None).unwrap();
    assert!(reserved.ok, "{}", reserved.detail);
    let settled = crate::economics::ledger::settle("q-round", &event, None).unwrap();
    assert!(settled.ok, "{}", settled.detail);
    crate::economics::ledger::mark_effective("q-round", &format!("run-1:cand-{}", world.task.id))
        .unwrap();

    // One more evidence run since the prediction: verify time actually spent.
    prove(&world, "true");

    let outcome = review(&entry.id, "q-round", "checked after the round").unwrap();
    assert_eq!(outcome.id, entry.id);
    assert_eq!(outcome.round, "q-round");
    assert_eq!(outcome.predicted_impact, Estimate::known(2.0));
    assert_eq!(outcome.actual_tokens, Some(22_000));
    // sonnet: 20k*3 + 2k*15 = 60_000 + 30_000 = 90_000 micro-USD
    assert_eq!(outcome.actual_cost_micro, Some(90_000));
    assert_eq!(outcome.effective_deliveries, 1);
    assert_eq!(
        outcome.actual_impact,
        Some(1.0),
        "one effective delivery named the task"
    );
    assert_eq!(
        outcome.impact_delta,
        Estimate::known(-1.0),
        "actual 1 − predicted 2"
    );
    assert_eq!(
        outcome.verdict, "partial",
        "some benefit came back, less than predicted"
    );
    assert!(
        outcome.actual_verify_seconds.is_some(),
        "the run since the prediction is measured"
    );
    // Predicted cost is unknown (the phrasing model is not known yet), so the cost difference is
    // unknown — never a made-up zero.
    assert!(outcome.predicted_cost_micro.is_unknown());
    assert!(outcome.cost_delta_micro.is_unknown());
    assert_eq!(
        outcome.budget_verdict, "within",
        "the actual verify run fits the measured median"
    );

    // The review is kept on file and in the journal.
    let all = all_reviews();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, entry.id);
    let records = journal::tail(10, &["evolve.review"], "");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["verdict"], "partial");
    assert_eq!(records[0]["actual_tokens"], 22_000);

    // Without a round: actual cost and impact stay unknown, not zero.
    let bare = review(&entry.id, "", "").unwrap();
    assert!(bare.actual_tokens.is_none());
    assert!(bare.actual_impact.is_none());
    assert_eq!(bare.verdict, "unknown");
    assert!(bare.impact_delta.is_unknown());
    assert!(review("Q-00000000", "", "").is_err());
}

#[test]
fn a_reverted_check_is_not_proposed_again() {
    let world = world("queue-reverted-");
    block(&world.task.id, &["D1"], "2026-12-21T01:00:00Z", "s1");
    block(&world.task.id, &["D1"], "2026-12-21T01:01:00Z", "s2");
    let before = queue().unwrap();
    let entry = before
        .ranked
        .iter()
        .find(|e| e.plan.marks == vec!["D1".to_string()])
        .unwrap()
        .clone();
    let candidate = Candidate {
        kind: Kind::Stall,
        task: world.task.id.clone(),
        evidence: vec!["D1".to_string()],
        times: vec!["2026-12-21T01:00:00Z".to_string()],
        toolchain: None,
    };
    super::super::revert(
        &candidate,
        "test -f nope",
        &super::super::Measurement { runs: Vec::new() },
    )
    .unwrap();
    let after = queue().unwrap();
    assert!(
        !after.ranked.iter().any(|e| e.id == entry.id),
        "a reverted check's candidate is not proposed again"
    );
}

#[test]
fn a_legacy_zero_duration_record_is_still_a_measured_run() {
    let world = world("queue-zero-duration-");
    // A record written before the duration floor: the row exists with duration_s 0.0.
    let failed = prove(&world, "test -f never");
    let index = paths::evidence_dir(&world.project.id()).join("index.jsonl");
    let text = std::fs::read_to_string(&index).unwrap();
    let patched: String = text
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if row.get("id").and_then(Value::as_str) == Some(failed.id.as_str()) {
                row["duration_s"] = Value::from(0.0);
            }
            serde_json::to_string(&row).unwrap()
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    std::fs::write(&index, patched).unwrap();
    // A wall met twice on the task reads the run as a measured run: verify time is 0.01 s (the
    // smallest step the record keeps), never "no recorded evidence runs".
    block(&world.task.id, &["D9"], "2026-12-21T01:00:00Z", "s1");
    block(&world.task.id, &["D9"], "2026-12-21T01:01:00Z", "s1");
    let shown = queue().unwrap();
    let entry = shown
        .ranked
        .iter()
        .find(|e| e.plan.marks == vec!["D9".to_string()])
        .expect("the wall is a candidate");
    assert_eq!(
        entry.plan.budget_seconds,
        Estimate::known(0.01),
        "{:#?}",
        entry.reasons
    );
    assert!(
        entry.score.is_some(),
        "a zero-duration record still gives a known score: {:#?}",
        entry.reasons
    );
}

#[test]
fn a_toolchain_failure_seen_twice_is_a_queue_candidate_with_its_two_runs() {
    let world = world("queue-toolchain-");
    // One failing run is not a candidate yet.
    let first = prove(
        &world,
        "printf 'sh: protoc: command not found\\n'; exit 127",
    );
    assert!(queue()
        .unwrap()
        .ranked
        .iter()
        .all(|e| e.plan.source_kind != "toolchain"));
    // The second failing run of the same kind proposes one declaration candidate.
    let second = prove(
        &world,
        "printf 'sh: protoc: command not found\\n'; exit 127",
    );
    let queue = queue().unwrap();
    let entries: Vec<&Entry> = queue
        .ranked
        .iter()
        .chain(queue.exploration.iter())
        .filter(|e| e.plan.source_kind == "toolchain")
        .collect();
    assert_eq!(entries.len(), 1, "{queue:#?}");
    let entry = entries[0];
    assert_eq!(entry.plan.task, world.task.id);
    assert_eq!(entry.plan.marks, vec!["toolchain:protoc".to_string()]);
    assert_eq!(entry.plan.source, vec![first.id.clone(), second.id.clone()]);
    assert!(
        entry
            .plan
            .hypothesis
            .contains("`[[toolchain]]` declaration for `protoc`"),
        "{}",
        entry.plan.hypothesis
    );
    assert!(
        entry.plan.falsification.contains("declaration is reverted"),
        "{}",
        entry.plan.falsification
    );
    assert!(
        entry
            .reasons
            .iter()
            .any(|r| r.contains("both showed `protoc` is not found")),
        "{:#?}",
        entry.reasons
    );
    assert!(
        !entry.evolve_id.is_empty(),
        "it names the evolve list candidate"
    );
}

#[test]
fn summary_counts_what_is_shown() {
    let world = world("queue-summary-");
    block(&world.task.id, &["D1"], "2026-12-21T01:00:00Z", "s1");
    block(&world.task.id, &["D1"], "2026-12-21T01:01:00Z", "s2");
    let queue = queue().unwrap();
    let line = summary(&queue);
    assert!(line.contains("slots 10"), "{line}");
    assert!(line.contains("exploration 20%"), "{line}");
    assert!(line.contains("stall 1"), "{line}");
    assert!(line.contains("rejected 0 suppressed"), "{line}");
}

// --- the upstream walk: one log per range ------------------------------------------------------------

/// Commit what is staged at a fixed time, so `newest` does not depend on how fast the test runs.
fn commit_at(repo: &std::path::Path, when: &str, message: &str) {
    let (code, _out, err) = util::capture(
        &util::strings(&[
            "git",
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            message,
        ]),
        repo,
        util::GIT_TIMEOUT,
        &[
            ("GIT_COMMITTER_DATE".to_string(), when.to_string()),
            ("GIT_AUTHOR_DATE".to_string(), when.to_string()),
        ],
    );
    assert_eq!(code, 0, "commit {message:?} failed: {err}");
}

fn head_of(repo: &std::path::Path) -> String {
    let (_, sha, _) = util::git(repo, &["rev-parse", "HEAD"]);
    sha.trim().to_string()
}

fn write_and_add(repo: &std::path::Path, path: &str, body: &str) {
    let full = repo.join(path);
    std::fs::create_dir_all(full.parent().expect("a parent")).unwrap();
    std::fs::write(full, body).unwrap();
    testutil::git(repo, &["git", "add", "-A"]);
}

/// The range a task's repository holds: filler commits that touch nothing upstream, two that move an
/// upstream pin on either side of a fork, and the merge that resolves it.
struct Range {
    world: World,
    side: String,
    pin: String,
    merge: String,
    fillers: usize,
}

fn range(prefix: &str) -> Range {
    let world = world(prefix);
    let repo = world.repo.clone();
    let fillers = 4;
    // A fork, so the merge below has to resolve the pin and shows up in a combined diff.
    testutil::git(&repo, &["git", "checkout", "-q", "-b", "side"]);
    write_and_add(&repo, "rust/data/pin", "side\n");
    commit_at(&repo, "2026-12-20T01:00:00+00:00", "pin, on the side");
    let side = head_of(&repo);
    testutil::git(&repo, &["git", "checkout", "-q", "main"]);
    for n in 0..fillers {
        write_and_add(&repo, &format!("notes-{n}.txt"), "nothing upstream\n");
        commit_at(&repo, &format!("2026-12-20T02:{n:02}:00+00:00"), "notes");
    }
    write_and_add(&repo, "rust/data/pin", "main\n");
    commit_at(&repo, "2026-12-20T03:00:00+00:00", "pin, on main");
    let pin = head_of(&repo);
    // Conflicts, on purpose: git leaves the merge for the commit below to make.
    testutil::git(
        &repo,
        &[
            "git",
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "merge",
            "--no-commit",
            "side",
        ],
    );
    write_and_add(&repo, "rust/data/pin", "resolved\n");
    commit_at(&repo, "2026-12-20T04:00:00+00:00", "merge the side in");
    let merge = head_of(&repo);
    let (_, parents, _) = util::git(&repo, &["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert_eq!(
        parents.split_whitespace().count(),
        3,
        "the test needs a real merge commit, got {parents:?}"
    );
    Range {
        world,
        side,
        pin,
        merge,
        fillers,
    }
}

#[test]
fn the_upstream_walk_starts_one_git_log_for_a_range_not_one_show_a_commit() {
    let mut range = range("queue-upstream-cost-");
    let repo = range.world.repo.clone();
    let base = range.world.task.base.clone();
    let log = testutil::counting_git(&mut range.world._home);
    // Everything the scratch repository and the task cost is already spent.
    std::fs::write(&log, "").unwrap();

    let seen = upstream_changes();

    let calls = testutil::git_calls(&log, &repo);
    assert!(!calls.is_empty(), "the shim saw no git at all");
    let shows = testutil::git_calls_of(&calls, "show");
    assert!(
        shows.is_empty(),
        "the walk went back to a git show per commit: {shows:#?}"
    );
    let walks = testutil::git_calls_of(&calls, "log");
    assert_eq!(walks.len(), 1, "one log for the range, not {walks:#?}");
    assert!(
        calls.len() <= 8,
        "a range of {} commits cost {} git processes, so the walk still grows with the range: {calls:#?}",
        range.fillers + 3,
        calls.len()
    );
    // And it still read the range: the walk is cheap, not skipped.
    let change = seen
        .iter()
        .find(|change| change.task == range.world.task.id)
        .unwrap_or_else(|| panic!("the task's own range, in {seen:#?}"));
    assert_eq!(change.base, base);
}

#[test]
fn the_upstream_walk_reports_a_merge_that_resolved_a_pin() {
    let range = range("queue-upstream-merge-");
    let seen = upstream_changes();
    let change = seen
        .iter()
        .find(|change| change.task == range.world.task.id)
        .unwrap_or_else(|| panic!("the task's own range, in {seen:#?}"));
    assert_eq!(change.files, vec!["rust/data/pin".to_string()]);
    let mut commits = change.commits.clone();
    commits.sort();
    let mut want = vec![range.merge.clone(), range.pin.clone(), range.side.clone()];
    want.sort();
    // A plain `git log --name-only` prints nothing for a merge, so the merge would go missing here.
    assert_eq!(
        commits, want,
        "the pin's own commits and the merge that resolved it, and none of the {} fillers",
        range.fillers
    );
    assert_eq!(
        change.newest, "2026-12-20T04:00:00Z",
        "the merge is the newest of them"
    );
}

#[test]
fn tasks_that_share_a_repository_and_a_range_are_asked_about_once() {
    let mut range = range("queue-upstream-shared-");
    let repo = range.world.repo.clone();
    let base = range.world.task.base.clone();
    // Three more tasks cut from the same commit, in the same repository. Each keeps its own record,
    // but the repository and the range behind them are one question, asked once.
    let mut sharing = vec![range.world.task.id.clone()];
    for n in 0..3 {
        let mut extra = tasks::create(
            &repo,
            None,
            &format!("Share the range {n}"),
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        extra.base = base.clone();
        tasks::save(&mut extra).unwrap();
        sharing.push(extra.id.clone());
    }
    let log = testutil::counting_git(&mut range.world._home);
    std::fs::write(&log, "").unwrap();

    let seen = upstream_changes();

    let mine: Vec<&UpstreamChange> = seen
        .iter()
        .filter(|change| sharing.contains(&change.task))
        .collect();
    assert_eq!(
        mine.len(),
        4,
        "every task keeps its own record, however shared the range: {seen:#?}"
    );
    let calls = testutil::git_calls(&log, &repo);
    for subcommand in ["log", "diff", "cat-file"] {
        let made = testutil::git_calls_of(&calls, subcommand);
        assert_eq!(
            made.len(),
            1,
            "four tasks on one range cost {} git {subcommand} calls: {made:#?}",
            made.len()
        );
    }
    assert!(
        calls.len() <= 8,
        "four tasks on one repository cost {} git processes, so the walk still grows with the tasks: {calls:#?}",
        calls.len()
    );
}
