//! Predict a verifiable outcome, never a person's consent. The journal is
//! the only consumer at filing time. Nothing here can grant, defer or retry.
pub(crate) mod probe;
use super::{family, field, preflight::requester_without_answer_evidence, Review};
use crate::{auth, distillation::local, paths::Project, util};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const VERSION: u8 = 2;
const WINDOW: i64 = 30;
const WEEK: i64 = 7 * 86_400;
const LIMIT: usize = 256;

#[derive(Clone, Copy)]
struct Features {
    hook: bool,
    task: bool,
    operation: usize,
}

impl Features {
    // Only opening attributes. Do not use reasons, answers or free text.
    fn read(r: &Value) -> Option<Self> {
        let scope = family(field(r, "scope"));
        if r["scenario"] != "shared-change"
            || r["level"] != "scenario"
            || !matches!(field(r, "origin"), "declared" | "tripwire")
            || matches!(field(r, "project"), "" | "-")
            || scope.is_empty()
            || r.get("freeze").is_some()
            || r.get("assistance").is_some()
            || !auth::remote_of(r).is_empty()
        {
            return None;
        }
        let operation = if scope.starts_with("pull-request-merge:") {
            usize::from(
                !field(r, "command")
                    .split_whitespace()
                    .any(|s| s == "--match-head-commit"),
            )
        } else if scope.starts_with("protected-push:") {
            2
        } else {
            3
        };
        Some(Self {
            hook: r["origin"] == "tripwire",
            task: !field(r, "task").is_empty(),
            operation,
        })
    }

    fn code(self) -> usize {
        (usize::from(self.hook) << 3) | (self.operation << 1) | usize::from(self.task)
    }

    fn from_code(input: usize) -> Self {
        Self {
            hook: input >= 8,
            task: input & 1 == 1,
            operation: (input >> 1) & 3,
        }
    }

    fn vector(self) -> [f32; 7] {
        let mut x = [0.; 7];
        x[0] = 1.;
        x[1] = u8::from(self.hook) as f32;
        x[2] = u8::from(self.task) as f32;
        x[3 + self.operation] = 1.;
        x
    }
}

struct Example<'a> {
    id: &'a str,
    opened: i64,
    first_decision: Option<i64>,
    features: Features,
    probe: Option<probe::Probe>,
    withdrawn: bool,
}

fn time(r: &Value, key: &str) -> Option<i64> {
    Some(util::parse_iso(field(r, key)).ok()?.timestamp())
}

fn example(row: &Value, features: Features, now: i64) -> Option<Example<'_>> {
    let opened = time(row, "created")?;
    let id = field(row, "id");
    if id.is_empty() || opened + WINDOW >= now {
        return None;
    }
    let (first_decision, withdrawn) = match field(row, "state") {
        "pending"
            if row.get("decided").is_none_or(|d| d == "") && row.get("prior_denial").is_none() =>
        {
            (None, false)
        }
        "withdrawn" | "expired" | "used" | "approved" | "denied" => {
            let end = time(row, "decided")?;
            if end < opened || end > now {
                return None;
            }
            let first = if let Some(prior) = row.get("prior_denial") {
                let denied = time(prior, "decided")?;
                if prior["state"] != "denied" || !(opened..=end).contains(&denied) {
                    return None;
                }
                denied
            } else {
                end
            };
            // Returning an unused approval also sets via=asker. Use the same
            // evidence as preflight, without inferring who saw the question.
            let withdrawn = end < opened + WINDOW && requester_without_answer_evidence(row);
            (Some(first), withdrawn)
        }
        _ => return None,
    };
    Some(Example {
        id,
        opened,
        first_decision,
        features,
        // The snapshot worker only needs the seven model inputs. Command
        // inspection belongs to explicit replay and read-only checks.
        probe: None,
        withdrawn,
    })
}

pub(super) fn ordinary_shared(row: &Value) -> bool {
    Features::read(row).is_some()
}

pub(super) fn withdrawal_target(row: &Value, now: i64) -> Option<bool> {
    Some(example(row, Features::read(row)?, now)?.withdrawn)
}

#[derive(Default, Serialize, Deserialize)]
struct Model {
    weights: [f32; 7],
    counts: [u32; 2],
}

impl Model {
    fn score(&self, x: [f32; 7]) -> f32 {
        let z: f32 = self.weights.iter().zip(x).map(|(w, x)| w * x).sum();
        1. / (1. + (-z).exp())
    }

    fn update(&mut self, row: &Example) {
        let x = row.features.vector();
        let delta = 0.25 * (u8::from(row.withdrawn) as f32 - self.score(x));
        for (w, value) in self.weights.iter_mut().zip(x) {
            *w += delta * value;
        }
        self.counts[usize::from(row.withdrawn)] += 1;
    }

    // Within one second there is no ordering evidence. Average the gradients
    // at the pre-batch weights, accumulating in fixed feature order so even
    // rounding is independent of the request IDs. Keep the singleton path.
    fn update_batch(&mut self, rows: &[Example]) {
        if rows.is_empty() {
            return;
        }
        if let [row] = rows {
            return self.update(row);
        }
        let mut bins = [[0u32; 2]; 16];
        for r in rows {
            let label = usize::from(r.withdrawn);
            bins[r.features.code()][label] += 1;
            self.counts[label] += 1;
        }
        let mut gradient = [0.; 7];
        for (code, [no, yes]) in bins.into_iter().enumerate() {
            if no + yes == 0 {
                continue;
            }
            let x = Features::from_code(code).vector();
            let residual = f64::from(yes) - f64::from(no + yes) * f64::from(self.score(x));
            for (g, value) in gradient.iter_mut().zip(x) {
                *g += residual * f64::from(value);
            }
        }
        for (w, g) in self.weights.iter_mut().zip(gradient) {
            *w += (0.25 * g / rows.len() as f64) as f32;
        }
    }

    fn supported(&self) -> bool {
        let Some(n) = self.counts[0].checked_add(self.counts[1]) else {
            return false;
        };
        !self.counts.contains(&0)
            && (4..=LIMIT as u32).contains(&n)
            && self.weights.iter().all(|w| w.abs() <= 64.)
    }

    fn predict(&self, x: Features) -> Option<u16> {
        self.supported()
            .then(|| (self.score(x.vector()) * 10_000.).round() as u16)
    }
}

// Rebuild the bounded window, so an expired or removed example cannot
// persist in the weights after a refresh. Equal timestamps never split.
fn fit(rows: &[Example], at: i64, age: i64) -> (Model, i64) {
    let end = rows.partition_point(|r| r.opened + WINDOW < at);
    let mut start = rows[..end].partition_point(|r| r.opened + age <= at);
    if end - start > LIMIT {
        let boundary = rows[end - LIMIT - 1].opened;
        start = rows[..end].partition_point(|r| r.opened <= boundary);
    }
    let mut model = Model::default();
    let mut expires = at + 3600;
    for batch in rows[start..end].chunk_by(|a, b| a.opened == b.opened) {
        model.update_batch(batch);
        expires = expires.min(batch[0].opened + age);
    }
    (model, expires)
}

#[derive(Serialize, Deserialize)]
pub(in crate::distillation) struct Snapshot {
    version: u8,
    place: String,
    built: i64,
    expires: i64,
    model: Model,
}

pub(in crate::distillation) fn train(
    project: &Project,
    rows: &[Value],
    now: util::Moment,
    keep_days: u32,
) -> Option<Snapshot> {
    let key = auth::project_key(Some(project));
    let built = now.timestamp();
    let age = match keep_days {
        0 => WEEK,
        days => WEEK.min(i64::from(days) * 86_400),
    };
    let mut data: Vec<_> = rows
        .iter()
        .filter(|r| r["project"] == key)
        .filter_map(|r| example(r, Features::read(r)?, built))
        .filter(|r| r.opened + age > built)
        .collect();
    data.sort_unstable_by_key(|r| (r.opened, r.id));
    let (model, expires) = fit(&data, built, age);
    if !model.supported() {
        return None;
    }
    Some(Snapshot {
        version: VERSION,
        place: util::digest(&key, 32),
        built,
        expires,
        model,
    })
}

fn action(score: u16) -> &'static str {
    if score > 5000 {
        "check_first"
    } else {
        "ordinary"
    }
}

impl Snapshot {
    fn predict(&self, row: &Value, features: Features) -> Option<u16> {
        let at = time(row, "created")?;
        if self.version != VERSION
            || self.place != util::digest(field(row, "project"), 32)
            || self.built > at
            || self.expires <= at
            || self.expires > self.built.saturating_add(3600)
        {
            return None;
        }
        self.model.predict(features)
    }
}

// A retry can change origin, freeze or level. Bind the original features to
// this exact filing, without copying the command, target or checkout.
fn binding(row: &Value) -> String {
    util::digest(
        &json!([row["project"], row["id"], row["created"]]).to_string(),
        32,
    )
}

pub(crate) fn prediction(project: &Project, request: &Value) -> Option<Value> {
    let features = Features::read(request)?;
    if !crate::distillation::permits_local_recall(project) {
        return None;
    }
    let score =
        local::approval_snapshot(project).and_then(|model| model.predict(request, features));
    Some(
        json!({"version":VERSION, "key":binding(request), "input":features.code(),
        "review":super::review_at_filing(project,field(request,"task")),
        "score_bp":score,"action":score.map(action).unwrap_or("unknown")}),
    )
}

#[derive(Default, Serialize)]
struct Abstentions {
    no_history: usize,
    fewer_than_four: usize,
    single_class: usize,
    unknown: usize,
}

impl Abstentions {
    // Disjoint reasons: a short single-class history first needs more data.
    fn observe(&mut self, model: &Model) {
        let n = model.counts[0].saturating_add(model.counts[1]);
        match n {
            0 => self.no_history += 1,
            1..=3 => self.fewer_than_four += 1,
            _ if model.counts.contains(&0) => self.single_class += 1,
            _ => self.unknown += 1,
        }
    }
}

#[derive(Default)]
struct Metrics {
    total: usize,
    positives: usize,
    scored: usize,
    positives_unscored: usize,
    abstentions: Abstentions,
    positive_abstentions: Abstentions,
    picked: usize,
    hit: usize,
    error: f64,
    baseline: Option<f64>,
}

impl Metrics {
    fn count(&mut self, row: &Example, prediction: Option<u16>, reference: Option<f64>) {
        self.total += 1;
        self.positives += usize::from(row.withdrawn);
        let Some(score) = prediction else {
            self.positives_unscored += usize::from(row.withdrawn);
            return;
        };
        self.scored += 1;
        self.picked += usize::from(score > 5000);
        self.hit += usize::from(score > 5000 && row.withdrawn);
        let y = f64::from(u8::from(row.withdrawn));
        self.error += (f64::from(score) / 10_000. - y).powi(2);
        if let Some(p) = reference {
            *self.baseline.get_or_insert(0.) += (p - y).powi(2);
        }
    }

    fn replay(&mut self, row: &Example, model: &Model) {
        let [no, yes] = model.counts;
        let prior = (f64::from(yes) + 1.) / (f64::from(no) + f64::from(yes) + 2.);
        let score = model.predict(row.features);
        if score.is_none() {
            self.abstentions.observe(model);
            if row.withdrawn {
                self.positive_abstentions.observe(model);
            }
        }
        self.count(row, score, Some(prior));
    }

    // The live log only records an absent score. A later replay cannot tell
    // whether the original snapshot was absent, unsupported or expired.
    fn replay_report(&self) -> Value {
        let mut report = self.report();
        report["abstention_reasons"] = json!(self.abstentions);
        report["positive_abstention_reasons"] = json!(self.positive_abstentions);
        report
    }

    fn report(&self) -> Value {
        let mean = |v| (self.scored > 0).then(|| v / self.scored as f64);
        json!({"total":self.total,"positives":self.positives,"scored":self.scored,
            "abstained":self.total-self.scored,"picked":self.picked,"hit":self.hit,
            "false_positive":self.picked-self.hit,"missed":self.positives-self.hit,
            "positives_unscored":self.positives_unscored,
            "positives_scored_not_picked":self.positives-self.positives_unscored-self.hit,
            "brier":mean(self.error),"prior_brier":self.baseline.and_then(mean)})
    }
}

// An observed score must have been recorded at filing. Never backfill a
// missing prediction from a later snapshot or count a conflicting pair.
#[derive(PartialEq, Eq, Clone, Copy)]
struct Opening {
    input: u8,
    score: Option<u16>,
    review: Review,
}

impl Opening {
    fn read(s: &Value) -> Option<Self> {
        let input = s["input"].as_u64().filter(|i| *i < 16)? as u8;
        let score = match s.get("score_bp")? {
            Value::Null if s["action"] == "unknown" => None,
            v => {
                let bp = v.as_u64().filter(|v| *v <= 10_000)? as u16;
                if s["action"] != action(bp) {
                    return None;
                }
                Some(bp)
            }
        };
        let review = match s["review"].as_str() {
            Some("standard") => Review::Standard,
            Some("high") => Review::High,
            Some("unbound") => Review::Unbound,
            _ => Review::Unknown,
        };
        Some(Self {
            input,
            score,
            review,
        })
    }

    fn features(self) -> Features {
        Features::from_code(usize::from(self.input))
    }
}

pub(super) fn report(rows: &[Value], events: &[Value], now: util::Moment) -> Value {
    let now = now.timestamp();
    let mut logged = BTreeMap::new();
    for e in events {
        let s = &e["approval_shadow"];
        if e["kind"] != "auth.request" {
            continue;
        }
        let version = match s["version"].as_u64() {
            Some(1) => 1,
            Some(v) if v == u64::from(VERSION) => VERSION,
            _ => continue,
        };
        let (Some(at), Some(op)) = (time(e, "ts"), Opening::read(s)) else {
            continue;
        };
        if at > now {
            continue;
        }
        let key = (version, field(e, "request"), field(s, "key"));
        logged
            .entry(key)
            .and_modify(|old: &mut Option<(i64, Opening)>| {
                if *old != Some((at, op)) {
                    *old = None;
                }
            })
            .or_insert(Some((at, op)));
    }
    let (mut total, mut scored, mut settled) = (0, 0, Metrics::default());
    let (mut legacy_total, mut legacy_scored) = (0usize, 0usize);
    let (mut ambiguous_order, mut after_decision) = (0usize, 0usize);
    let mut by_review = BTreeMap::<Review, Metrics>::new();
    let mut projects = BTreeMap::new();
    let mut times = Vec::new();
    for r in rows {
        let key = (!logged.is_empty()).then(|| binding(r));
        let recorded = |version| {
            logged
                .get(&(version, field(r, "id"), key.as_deref()?))
                .copied()
                .flatten()
                .and_then(|(at, op)| {
                    let opened = time(r, "created")?;
                    (at >= opened && at < opened + WINDOW).then_some((at, op))
                })
        };
        // Version 1 included approvals returned by the requester. Preserve
        // coverage only. Its scores cannot be graded against the new target.
        if let Some((_, op)) = recorded(1) {
            legacy_total += 1;
            legacy_scored += usize::from(op.score.is_some());
        }
        let live = recorded(VERSION);
        if let Some((_, op)) = live {
            total += 1;
            scored += usize::from(op.score.is_some());
        }
        let Some(x) = live
            .map(|(_, op)| op.features())
            .or_else(|| Features::read(r))
        else {
            continue;
        };
        if let Some(mut row) = example(r, x, now) {
            row.probe = probe::Probe::filing(r, x);
            if let Some((at, op)) = live {
                // Filing and logging are separate writes. Only a log strictly
                // before the first decision proves a prospective prediction.
                // An approved request can later be withdrawn. Its original
                // decision time is overwritten, so a score before withdrawal
                // need not have preceded the answer.
                let overwritten = r["state"] == "withdrawn"
                    && r.get("prior_denial").is_none()
                    && (r.get("by").is_some() || r["once"] == true);
                match row.first_decision {
                    Some(end) if at > end => after_decision += 1,
                    Some(end) if at == end || overwritten => ambiguous_order += 1,
                    _ => {
                        settled.count(&row, op.score, None);
                        by_review
                            .entry(op.review)
                            .or_default()
                            .count(&row, op.score, None);
                    }
                }
            }
            times.push(row.opened);
            projects
                .entry(field(r, "project"))
                .or_insert_with(Vec::new)
                .push(row);
        }
    }
    times.sort_unstable();
    let cutoff = times.get(times.len() * 4 / 5).copied();
    let mut rolling = Metrics::default();
    let mut frozen = Metrics::default();
    let mut probes = probe::Trial::default();
    let mut fixed_probes = probe::Trial::default();
    if let Some(cut) = cutoff {
        for data in projects.values_mut() {
            data.sort_unstable_by_key(|r| (r.opened, r.id));
            let (fixed, _) = fit(data, cut, WEEK);
            for r in data.iter() {
                probes.observe(r, data, r.opened);
                rolling.replay(r, &fit(data, r.opened, WEEK).0);
                if r.opened >= cut {
                    fixed_probes.observe(r, data, cut);
                    frozen.replay(r, &fixed);
                }
            }
        }
    }
    json!({"version": VERSION, "question":"requester_without_answer_evidence", "window_seconds":WINDOW,
        "cutoff":cutoff, "rolling":rolling.replay_report(), "frozen":frozen.replay_report(),
        "command_check_estimate":{"rolling":probes.report(),"frozen":fixed_probes.report()},
        "legacy":{"version":1,"total":legacy_total,"scored":legacy_scored,
        "abstained":legacy_total-legacy_scored},
        "observed":{"total":total,"scored":scored,"abstained":total-scored,
        "unresolved":total-settled.total,"ambiguous_order":ambiguous_order,
        "after_decision":after_decision,"settled":settled.report(),
        "settled_by_review":by_review.into_iter().map(|(k,v)|(k,v.report())).collect::<BTreeMap<_,_>>()}})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: i64) -> util::Moment {
        util::parse_iso("2027-01-01T00:00:00Z").unwrap() + chrono::Duration::seconds(s)
    }

    fn row(i: i64, delay: i64) -> Value {
        json!({"id":format!("R-20270101-{i:06}"),"project":"demo@one",
            "level":"scenario","scenario":"shared-change","origin":"tripwire",
            "scope":"pull-request-merge:a/b#test","command":"gh pr merge 1 --match-head-commit abc",
            "created":util::iso(at(i)), "decided":util::iso(at(i+delay)),
            "state":"withdrawn","via":"asker"})
    }

    fn proof(i: i64, delay: i64) -> Value {
        let mut r = row(i, delay);
        r["command"] = json!(format!(
            "harness prove -t task -- gh pr merge 1 --merge --match-head-commit {}",
            "a".repeat(40)
        ));
        r
    }

    #[test]
    fn approval_command_clue_needs_the_nested_action_and_the_right_origin() {
        let base = proof(0, 10);
        let command = field(&base, "command");
        let picked =
            |r| report(&[r], &[], at(120))["command_check_estimate"]["rolling"]["picked"].clone();
        assert_eq!(picked(base.clone()), 1);
        for invalid in [
            command.replace("harness", "notharness"),
            command.replace("-- gh", "-- true && gh"),
            command.replace("prove", "verify"),
            command.replace(&"a".repeat(40), "abc"),
            command.replace("merge 1", "merge 0"),
            format!("echo '{command}'"),
        ] {
            let mut r = base.clone();
            r["command"] = json!(invalid);
            assert_eq!(picked(r), 0);
        }
        let mut r = base.clone();
        r["origin"] = json!("declared");
        assert_eq!(picked(r), 0);
        let mut input = row(0, 1);
        input["scope"] = json!("protected-push:main");
        input["command"] = json!("cat <<< data\ngit push origin main");
        assert_eq!(picked(input.clone()), 0);
        input["command"] = json!("cat <<EOF\ndata\nEOF\ngit push origin main");
        assert_eq!(picked(input), 1);
    }

    #[test]
    fn approval_command_clue_retires_on_mature_local_counterexamples_only() {
        let mut other = proof(32, 2);
        other["project"] = json!("other");
        let rows = [
            proof(0, 30),
            proof(30, 2),
            proof(31, 2),
            other,
            proof(WEEK, 2),
        ];
        let estimate = &report(&rows, &[], at(WEEK + 60))["command_check_estimate"]["rolling"];
        assert_eq!(estimate["picked"], 4);
        assert_eq!(estimate["hit"], 3);
        assert_eq!(estimate["false_positive"], 1);
        assert_eq!(estimate["suppressed_positives"], 1);
        let mut tail: Vec<_> = (0..8).map(|i| row(i * 60, 60)).collect();
        tail.extend([proof(480, 30), proof(540, 1)]);
        let estimates = &report(&tail, &[], at(600))["command_check_estimate"];
        assert_eq!(estimates["rolling"]["total"], 10);
        assert_eq!(estimates["rolling"]["picked"], 1);
        assert_eq!(estimates["rolling"]["missed"], 1);
        assert_eq!(estimates["frozen"]["total"], 2);
        assert_eq!(estimates["frozen"]["picked"], 2);
        assert_eq!(estimates["frozen"]["hit"], 1);
    }

    #[test]
    fn approval_shadow_same_second_ids_cannot_flip_the_decision() {
        let mut rows = [row(0, 10), row(0, 10), row(0, 30), row(0, 30)];
        for (i, r) in rows.iter_mut().enumerate() {
            r["id"] = json!(format!("R-20270101-{i:06}"));
        }
        let run = |rows: &[Value]| {
            let mut data: Vec<_> = rows
                .iter()
                .filter_map(|r| example(r, Features::read(r)?, at(60).timestamp()))
                .collect();
            data.sort_unstable_by_key(|r| (r.opened, r.id));
            let x = data[0].features;
            let mut sequential = Model::default();
            for r in &data {
                sequential.update(r);
            }
            assert_eq!(fit(&data, at(30).timestamp(), WEEK).0.counts, [0, 0]);
            let model = fit(&data, at(31).timestamp(), WEEK).0;
            assert_eq!(model.counts, [2, 2]);
            (sequential.predict(x).unwrap(), model.predict(x).unwrap())
        };
        let (positive_first, score) = run(&rows);
        for (i, r) in rows.iter_mut().enumerate() {
            r["id"] = json!(format!("R-20270101-{:06}", 3 - i));
        }
        let (negative_first, swapped) = run(&rows);
        assert!(positive_first < 5000 && negative_first > 5000);
        assert_eq!((score, swapped), (5000, 5000));
        assert_eq!(action(score), "ordinary");
        for i in 0..16 {
            assert_eq!(Features::from_code(i).code(), i);
        }
    }

    #[test]
    fn approval_shadow_distinguishes_abstentions_from_scores_below_or_at_threshold() {
        let r = row(0, 10);
        let positive = example(&r, Features::read(&r).unwrap(), at(60).timestamp()).unwrap();
        let mut metrics = Metrics::default();
        for counts in [[0, 0], [1, 0], [0, 4]] {
            metrics.replay(
                &positive,
                &Model {
                    counts,
                    ..Model::default()
                },
            );
        }
        let mut unsupported = Model {
            counts: [2, 2],
            ..Model::default()
        };
        unsupported.weights[0] = f32::NAN;
        metrics.replay(&positive, &unsupported);
        for score in [4999, 5000, 5001] {
            metrics.count(&positive, Some(score), None);
        }
        let replay = metrics.replay_report();
        assert_eq!(replay["positives"], 7);
        assert_eq!(replay["hit"], 1);
        assert_eq!(replay["missed"], 6);
        assert_eq!(replay["positives_unscored"], 4);
        assert_eq!(replay["positives_scored_not_picked"], 2);
        assert_eq!(
            replay["abstention_reasons"],
            json!({
                "no_history":1, "fewer_than_four":1, "single_class":1, "unknown":1
            })
        );
        assert_eq!(
            replay["positive_abstention_reasons"],
            replay["abstention_reasons"]
        );

        let mut opening = opening(&r, 0);
        opening["approval_shadow"]["score_bp"] = Value::Null;
        opening["approval_shadow"]["action"] = json!("unknown");
        let result = report(&[r], &[opening], at(60));
        let live = &result["observed"]["settled"];
        assert_eq!(live["positives_unscored"], 1);
        assert_eq!(live["positives_scored_not_picked"], 0);
        assert!(live.get("abstention_reasons").is_none());
        assert!(live.get("positive_abstention_reasons").is_none());
        for mode in ["rolling", "frozen"] {
            assert_eq!(result[mode]["positive_abstention_reasons"]["no_history"], 1);
        }
    }

    #[test]
    fn approval_shadow_observes_the_entire_window_and_only_the_same_project() {
        let mut r = vec![
            row(0, 10),
            row(60, 10),
            row(120, 30),
            row(180, 5),
            row(210, 5),
        ];
        let run = |rows: &[Value]| report(rows, &[], at(400));
        // At 210, the fourth label is not usable until the next second.
        assert_eq!(run(&r)["rolling"]["scored"], 0);
        assert_eq!(run(&r)["rolling"]["positives"], 4);
        r.push(row(211, 10));
        assert_eq!(run(&r)["rolling"]["scored"], 1);
        assert_eq!(run(&r)["frozen"]["scored"], 0);
        let before = run(&r);
        r.reverse();
        assert_eq!(before, run(&r));
        r[0]["project"] = json!("demo@two");
        assert_eq!(run(&r)["rolling"]["scored"], 0);
        assert_eq!(run(&r)["observed"]["total"], 0);
        assert_eq!(run(&r)["rolling"]["brier"], Value::Null);
        r[0] = row(211, 10);
        r[1] = row(211, 5);
        r[1]["id"] = json!("R-20270101-abcdef");
        assert_eq!(run(&r)["frozen"]["total"], 2);
        assert_eq!(run(&r)["frozen"]["scored"], 2);
        // Changing an outcome that arrives after the cutoff may change the
        // grade, but never which predictions the frozen model would make.
        let first = run(&r);
        r[1]["decided"] = json!(util::iso(at(266)));
        let revised = run(&r);
        assert_ne!(revised["frozen"]["positives"], first["frozen"]["positives"]);
        assert_eq!(revised["frozen"]["picked"], first["frozen"]["picked"]);
    }

    #[test]
    fn approval_shadow_abstains_on_expiry_one_class_and_invalid_parameters() {
        let rows = [row(0, 1), row(60, 30), row(120, 1), row(180, 1)];
        let data: Vec<_> = rows
            .iter()
            .map(|r| example(r, Features::read(r).unwrap(), at(300).timestamp()).unwrap())
            .collect();
        let (model, expires) = fit(&data, at(300).timestamp(), WEEK);
        let mut snapshot = Snapshot {
            version: VERSION,
            place: util::digest("demo@one", 32),
            built: at(300).timestamp(),
            expires,
            model,
        };
        let x = data[0].features;
        assert_eq!(std::mem::size_of::<Model>(), 36);
        assert!(snapshot.predict(&row(300, 1), x).is_some());
        assert!(snapshot.predict(&row(299, 1), x).is_none());
        assert!(snapshot.predict(&row(3900, 1), x).is_none());
        assert!(!fit(&data, at(WEEK).timestamp(), WEEK).0.supported());
        assert_eq!(
            fit(&data, at(WEEK - 1).timestamp(), WEEK).1,
            at(WEEK).timestamp()
        );
        for version in [1, VERSION + 1] {
            snapshot.version = version;
            assert!(snapshot.predict(&row(300, 1), x).is_none());
        }
        snapshot.version = VERSION;
        snapshot.model.counts = [0, 8];
        assert!(snapshot.predict(&row(300, 1), x).is_none());
        snapshot.model.counts = [u32::MAX, 1];
        assert!(snapshot.predict(&row(300, 1), x).is_none());
        snapshot.model.counts = [4, 4];
        snapshot.model.weights[0] = f32::NAN;
        assert!(snapshot.predict(&row(300, 1), x).is_none());
    }

    fn opening(r: &Value, second: i64) -> Value {
        json!({"kind":"auth.request","request":r["id"],"ts":util::iso(at(second)),
            "approval_shadow":{"version":VERSION,"key":binding(r),"input":8,"score_bp":6750,"action":"check_first"}})
    }

    #[test]
    fn approval_shadow_only_learns_requester_withdrawals_without_answer_evidence() {
        let mut rows: Vec<_> = (0..9).map(|i| row(i * 60, 10)).collect();
        // An approval can be returned. Both a recorded approver and a
        // surviving once flag refute the unanswered withdrawal label.
        rows[1]["by"] = json!("unverified");
        rows[1]["once"] = json!(false);
        rows[2]["once"] = json!(true);
        rows[3]["external_merge_observation"] = json!(true);
        for r in &mut rows[4..6] {
            r["state"] = json!("denied");
            r["via"] = json!("tty");
        }
        rows[4]["implicit_denial"] = json!(false); // The next tty row predates this flag.
        rows[6]["state"] = json!("expired");
        rows[6]["via"] = json!("terminal");
        rows[7].as_object_mut().unwrap().remove("decided");
        let now = at(600);
        let data: Vec<_> = rows
            .iter()
            .filter_map(|r| example(r, Features::read(r)?, now.timestamp()))
            .collect();
        assert_eq!(fit(&data, now.timestamp(), WEEK).0.counts, [6, 2]);
        let events: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| opening(r, i as i64 * 60))
            .collect();
        let result = report(&rows, &events, now);
        assert_eq!(result["rolling"]["total"], 8);
        assert_eq!(result["rolling"]["positives"], 2);
        assert_eq!(result["frozen"]["positives"], 1);
        let seen = &result["observed"];
        assert_eq!(seen["ambiguous_order"], 2);
        assert_eq!(seen["unresolved"], 3);
        assert_eq!(seen["settled"]["positives"], 2);
        assert_eq!(seen["settled"]["false_positive"], 4);
    }

    #[test]
    fn approval_shadow_keeps_legacy_coverage_separate_from_current_predictions() {
        let rows = [row(0, 10), row(60, 10), row(120, 10)];
        let mut old = opening(&rows[0], 0);
        old["approval_shadow"]["version"] = json!(1);
        let mut abstained = opening(&rows[1], 60);
        abstained["approval_shadow"]["version"] = json!(1);
        abstained["approval_shadow"]["score_bp"] = Value::Null;
        abstained["approval_shadow"]["action"] = json!("unknown");
        let mut future = opening(&rows[2], 120);
        future["approval_shadow"]["version"] = json!(3);
        let events = [old.clone(), old, abstained, future, opening(&rows[2], 120)];
        let result = report(&rows, &events, at(180));
        assert_eq!(
            result["legacy"],
            json!({"version":1, "total":2, "scored":1, "abstained":1})
        );
        assert_eq!(result["observed"]["total"], 1);
        assert_eq!(result["observed"]["settled"]["hit"], 1);
        assert_eq!(result["rolling"], report(&rows, &[], at(180))["rolling"]);
    }

    #[test]
    fn approval_shadow_grades_only_predictions_logged_before_the_first_decision() {
        let r = row(0, 10);
        let observed = |r: &Value, second| {
            report(std::slice::from_ref(r), &[opening(r, second)], at(60))["observed"].clone()
        };
        assert_eq!(observed(&r, 9)["settled"]["hit"], 1);
        assert_eq!(observed(&r, 9)["settled_by_review"]["unknown"]["total"], 1);
        for (key, value) in [("by", json!("unverified")), ("once", json!(true))] {
            let mut overwritten = r.clone();
            overwritten[key] = value;
            let seen = observed(&overwritten, 2);
            assert_eq!(seen["ambiguous_order"], 1);
            assert_eq!(seen["scored"], 1);
            assert_eq!(seen["settled"]["total"], 0);
        }
        for (second, key) in [(10, "ambiguous_order"), (20, "after_decision")] {
            let result = observed(&r, second);
            assert_eq!(result["scored"], 1);
            assert_eq!(result[key], 1);
            assert_eq!(result["unresolved"], 1);
            assert_eq!(result["settled"]["total"], 0);
            assert_eq!(result["settled"]["hit"], 0);
            assert!(result["settled"]["brier"].is_null());
        }
        for second in [-1, 30, 61] {
            assert_eq!(observed(&r, second)["total"], 0);
        }

        let mut pending = r.clone();
        pending["state"] = json!("pending");
        pending["decided"] = json!("");
        assert_eq!(observed(&pending, 0)["settled"]["total"], 1);
        pending["decided"] = json!(42);
        assert_eq!(observed(&pending, 0)["settled"]["total"], 0);

        let mut revised = row(0, 25);
        revised["state"] = json!("approved");
        revised["via"] = json!("tty");
        revised["prior_denial"] = json!({"state":"denied","decided":util::iso(at(10))});
        assert_eq!(observed(&revised, 9)["settled"]["total"], 1);
        assert_eq!(observed(&revised, 10)["ambiguous_order"], 1);
        assert_eq!(observed(&revised, 11)["after_decision"], 1);
        for invalid in [
            json!(util::iso(at(-1))),
            json!(util::iso(at(26))),
            json!("bad"),
        ] {
            revised["prior_denial"]["decided"] = invalid;
            assert_eq!(observed(&revised, 0)["settled"]["total"], 0);
        }
        for r in [row(0, -1), row(0, 61)] {
            assert_eq!(observed(&r, 0)["settled"]["total"], 0);
        }
    }

    #[test]
    fn approval_shadow_joins_the_original_filing_and_never_backfills_a_prediction() {
        let mut r = row(0, 10);
        let mut e = opening(&r, 0);
        let live = |row: &Value, events: &[Value], n| {
            report(std::slice::from_ref(row), events, at(n))["observed"].clone()
        };
        assert_eq!(live(&r, &[e.clone()], 30)["unresolved"], 1);
        r["origin"] = json!("native");
        r["level"] = json!("red");
        r["freeze"] = json!(true);
        assert!(Features::read(&r).is_none());
        let observed = live(&r, &[e.clone(), e.clone()], 31);
        assert_eq!(observed["total"], 1);
        assert_eq!(observed["settled"]["hit"], 1);
        let late = opening(&r, 20);
        for events in [[e.clone(), late.clone()], [late, e.clone()]] {
            assert_eq!(live(&r, &events, 31)["total"], 0);
        }
        let mut conflict = e.clone();
        conflict["approval_shadow"]["score_bp"] = json!(9900);
        assert_eq!(live(&r, &[e.clone(), conflict], 31)["total"], 0);
        e["approval_shadow"]["score_bp"] = Value::Null;
        e["approval_shadow"]["action"] = json!("unknown");
        assert_eq!(live(&r, &[e.clone()], 31)["abstained"], 1);
        r["project"] = json!("demo@two");
        assert_eq!(live(&r, &[e], 31)["total"], 0);
    }

    #[test]
    fn approval_shadow_keeps_excluded_origins_and_malformed_times_out() {
        for (name, v) in [
            ("level", "red"),
            ("project", "-"),
            ("scenario", "money"),
            ("scope", ""),
            ("remote", "server"),
            ("origin", "native"),
            ("freeze", "yes"),
            ("assistance", "team"),
        ] {
            let mut r = row(0, 1);
            r[name] = json!(v);
            assert!(Features::read(&r).is_none(), "{name}");
        }
        for r in [row(0, -1), row(0, 61), row(30, 0)] {
            assert_eq!(report(&[r], &[], at(60))["rolling"]["total"], 0);
        }
    }
}
