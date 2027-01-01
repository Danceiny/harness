//! Local fallback for cases where explicit links and the keyword policy abstain.
//! Learn a decision procedure on saved examples, never on the arrivals it routes.
use super::{classify, deliverable, keyword_match, project, Pool, Task};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Terms = BTreeSet<String>;
fn terms(text: &str) -> Terms {
    let mut out = Terms::new();
    let mut latin = String::new();
    let mut last = None;
    for c in text.chars().take(640).chain(std::iter::once(' ')) {
        if c.is_ascii_alphabetic() {
            latin.push(c.to_ascii_lowercase());
            last = None;
            continue;
        }
        if latin.len() >= 3
            && !matches!(
                latin.as_str(),
                "the"
                    | "for"
                    | "and"
                    | "from"
                    | "this"
                    | "that"
                    | "with"
                    | "harness"
                    | "task"
                    | "issue"
                    | "main"
                    | "not"
                    | "its"
                    | "are"
                    | "into"
                    | "when"
                    | "after"
                    | "before"
                    | "review"
                    | "verify"
                    | "test"
                    | "tests"
            )
        {
            out.insert(std::mem::take(&mut latin));
        }
        latin.clear();
        if ('\u{4e00}'..='\u{9fff}').contains(&c) {
            if let Some(prev) = last {
                out.insert(format!("{prev}{c}"));
            }
            last = Some(c);
        } else {
            last = None;
        }
    }
    out
}

// A task family or a shared work branch is one witness even if it has many tasks.
struct Sample {
    missed: bool,
    group: usize,
    family: usize,
    title: Terms,
    context: Terms,
}

#[derive(Clone, Copy)]
struct Policy {
    context: bool,
    support: usize,
    margin: usize,
}

impl Policy {
    fn describe(self) -> Value {
        json!({"use_goal":self.context,"min_families":self.support,"min_margin":self.margin})
    }
}

struct Index {
    // word -> family -> set of destinations
    words: BTreeMap<String, BTreeMap<usize, BTreeSet<usize>>>,
}

impl Index {
    fn votes(
        &self,
        title: &Terms,
        context: &Terms,
        omit: Option<usize>,
        policy: Policy,
    ) -> Option<(usize, usize, usize)> {
        let mut scores: BTreeMap<usize, (usize, BTreeSet<usize>)> = BTreeMap::new();
        for word in title.union(context) {
            if !policy.context && !title.contains(word) {
                continue;
            }
            let Some(entries) = self.words.get(word) else {
                continue;
            };
            let mut target = None;
            let mut families = vec![];
            for (&family, indices) in entries {
                if Some(family) == omit {
                    continue;
                }
                if indices.len() != 1 || target.is_some_and(|g| !indices.contains(&g)) {
                    target = None;
                    break;
                }
                target = indices.first().copied();
                families.push(family);
            }
            let Some(g) = target else { continue };
            // A live cue must still qualify after removing one of its own witnesses.
            if families.len() < policy.support + usize::from(omit.is_none()) {
                continue;
            }
            let (score, witnesses) = scores.entry(g).or_default();
            *score += families.len().min(3) * if title.contains(word) { 2 } else { 1 };
            witnesses.extend(families);
        }
        let mut ranked = scores
            .into_iter()
            .map(|(g, (points, families))| (points, g, families.len()))
            .collect::<Vec<_>>();
        ranked.sort_unstable_by(|a, b| b.cmp(a));
        let (points, g, witnesses) = *ranked.first()?;
        let gap = points - ranked.get(1).map_or(0, |r| r.0);
        (witnesses >= 2 && gap >= policy.margin).then_some((g, witnesses, gap))
    }
}

struct Selected {
    index: Index,
    policy: Policy,
    targets: BTreeSet<usize>,
}
#[derive(Default)]
pub(super) struct Router {
    selected: BTreeMap<String, Selected>,
    pub(super) audit: BTreeMap<String, Value>,
}

impl Router {
    pub(super) fn fit(
        pool: &Pool,
        profiles: &[&Value],
        assigned: &BTreeMap<String, usize>,
        excluded: &BTreeSet<String>,
    ) -> Self {
        let mut by_project: BTreeMap<&str, Vec<(&Task, usize)>> = BTreeMap::new();
        for (id, &n) in assigned {
            let t = &pool[id];
            if !excluded.contains(id) && profiles[n]["project"] == project(t) {
                by_project.entry(project(t)).or_default().push((t, n));
            }
        }
        let mut router = Self::default();
        for (name, examples) in by_project {
            let mut index = Index {
                words: BTreeMap::new(),
            };
            let mut samples = Vec::new();
            let mut branches = BTreeMap::new();
            // Connected components prevent sibling, repeated-title and shared-branch leakage.
            let mut roots: Vec<_> = (0..examples.len()).collect();
            fn root(roots: &[usize], mut i: usize) -> usize {
                while roots[i] != i {
                    i = roots[i];
                }
                i
            }
            for (i, (t, _)) in examples.iter().enumerate() {
                let mut keys = vec![format!("id:{}", t.id)];
                if let Some(p) = &t.parent {
                    keys.push(format!("id:{p}"));
                }
                if !matches!(
                    t.branch.trim(),
                    "" | "main" | "master" | "trunk" | "HEAD" | "develop"
                ) {
                    keys.push(format!("branch:{}", t.branch.trim()));
                }
                if !t.title.trim().is_empty() {
                    keys.push(format!("title:{}", deliverable(t)));
                }
                for key in keys {
                    if let Some(j) = branches.insert(key, i) {
                        let a = root(&roots, i);
                        let b = root(&roots, j);
                        roots[a] = b;
                    }
                }
            }
            for (i, (t, group)) in examples.iter().enumerate() {
                let title = terms(&deliverable(t));
                let context = terms(&t.goal);
                let family = root(&roots, i);
                for word in title.union(&context) {
                    index
                        .words
                        .entry(word.clone())
                        .or_default()
                        .entry(family)
                        .or_default()
                        .insert(*group);
                }
                // Replay all reference cases, including those already handled by earlier stages.
                samples.push(Sample {
                    title,
                    context,
                    group: *group,
                    family,
                    missed: classify(t, profiles).is_none(),
                });
            }
            let mut best = None;
            let mut gains = 0;
            let mut rejected = 0;
            for support in [4, 3, 2] {
                for context in [false, true] {
                    for margin in [8, 6, 4, 3] {
                        let policy = Policy {
                            context,
                            support,
                            margin,
                        };
                        // An error vetoes that destination, and successes elsewhere cannot
                        // qualify an untested destination. Never promote the runner-up.
                        let mut recovered = BTreeMap::<usize, BTreeSet<usize>>::new();
                        let mut failed = BTreeSet::new();
                        for s in &samples {
                            let Some((g, _, _)) =
                                index.votes(&s.title, &s.context, Some(s.family), policy)
                            else {
                                continue;
                            };
                            if g != s.group {
                                failed.insert(g);
                            } else if s.missed {
                                recovered.entry(g).or_default().insert(s.family);
                            }
                        }
                        recovered.retain(|g, families| !failed.contains(g) && families.len() >= 2);
                        if recovered.is_empty() {
                            rejected += 1;
                            continue;
                        }
                        let total = recovered.values().flatten().collect::<BTreeSet<_>>().len();
                        if total > gains {
                            best = Some((policy, recovered.into_keys().collect::<BTreeSet<_>>()));
                            gains = total;
                        }
                    }
                }
            }
            let settings = best.as_ref().map(|(policy, targets)| {
                let mut settings = policy.describe();
                settings["eligible_goals"] = json!(targets
                    .iter()
                    .map(|&n| &profiles[n]["goal"])
                    .collect::<Vec<_>>());
                settings
            });
            router.audit.insert(
                name.to_owned(),
                json!({
                    "examples":samples.len(), "rejected":rejected,
                    "recovered_families":gains, "policy":settings
                }),
            );
            if let Some((policy, targets)) = best {
                router.selected.insert(
                    name.to_owned(),
                    Selected {
                        index,
                        policy,
                        targets,
                    },
                );
            }
        }
        router
    }

    pub(super) fn predict(&self, t: &Task, profiles: &[&Value]) -> Option<(usize, Value)> {
        let selected = self.selected.get(project(t))?;
        let (n, families, gap) = selected.index.votes(
            &terms(&deliverable(t)),
            &terms(&t.goal),
            None,
            selected.policy,
        )?;
        if !selected.targets.contains(&n) {
            return None;
        }
        let title = deliverable(t);
        if profiles[n]["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|s| s.strip_prefix('!'))
            .any(|s| keyword_match(&title, s))
        {
            return None;
        }
        Some((
            n,
            json!({"families":families,"margin":gap,"goal":profiles[n]["goal"]}),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portfolio::refreshed;

    #[test]
    fn fallback_needs_independent_families_and_respects_vetoes() {
        let mut pool = Pool::new();
        let mut ids = vec![];
        for (n, title) in [
            "refund audit",
            "refund receipts",
            "refund latency",
            "REFUND: status",
        ]
        .iter()
        .enumerate()
        {
            let id = format!("T-shop-20261201-{n}");
            pool.insert(
                id.clone(),
                Task {
                    id: id.clone(),
                    state: "active".into(),
                    title: title.to_string(),
                    ..Default::default()
                },
            );
            ids.push(id);
        }
        let mut saved = json!({"goals":[{"project":"shop","goal":"payments","tasks":&ids[..3]}]});
        let routed = refreshed(&pool, &saved);
        assert_eq!(
            routed["routing_policy"]["decisions"][&ids[3]]["families"],
            3
        );
        assert_eq!(routed["unverified"], json!([ids[3]]));
        pool.get_mut(&ids[3]).unwrap().title = "New account  after  refund".into();
        assert!(refreshed(&pool, &saved)["routing_policy"]["decisions"][&ids[3]].is_null());
        pool.get_mut(&ids[3]).unwrap().title = "Refund status".into();
        saved["goals"][0]["rules"] = json!(["!status"]);
        assert_eq!(refreshed(&pool, &saved)["goals"][1]["goal"], "待分配目标");
        saved["goals"][0]["rules"] = json!([]);
        saved["unverified"] = json!([ids[0]]);
        assert_eq!(refreshed(&pool, &saved)["goals"][1]["goal"], "待分配目标");
        saved["unverified"] = json!([]);
        for id in &ids[..3] {
            pool.get_mut(id).unwrap().branch = "one-change".into();
        }
        assert!(refreshed(&pool, &saved)["routing_policy"]["decisions"][&ids[3]].is_null());
    }

    #[test]
    fn one_counterexample_can_disable_a_candidate() {
        let mut pool = Pool::new();
        let mut ids = vec![];
        for n in 0..5 {
            let id = format!("T-shop-20261201-{n}");
            pool.insert(
                id.clone(),
                Task {
                    id: id.clone(),
                    state: "active".into(),
                    title: format!("refund {n}"),
                    ..Default::default()
                },
            );
            ids.push(id);
        }
        let saved = json!({"goals":[{"project":"shop","goal":"credit","tasks":&ids[..3]},
            {"project":"shop","goal":"fraud","tasks":[ids[3]]}]});
        let board = refreshed(&pool, &saved);
        assert!(board["routing_policy"]["projects"]["shop"]["policy"].is_null());
        assert_eq!(board["goals"][2]["goal"], "待分配目标");
    }

    #[test]
    fn weak_cues_cannot_borrow_a_successful_replay() {
        let mut pool = Pool::new();
        let mut ids = vec![];
        for (n, title) in [
            "refund audit",
            "refund status",
            "refund latency",
            "folder audit",
            "folder cleanup",
            "checkout paths",
            "checkout initial",
            "folder checkout",
        ]
        .iter()
        .enumerate()
        {
            let id = format!("T-shop-20261201-{n}");
            pool.insert(
                id.clone(),
                Task {
                    id: id.clone(),
                    title: title.to_string(),
                    ..Default::default()
                },
            );
            ids.push(id);
        }
        let saved = json!({"goals":[{"project":"shop","goal":"payments","tasks":&ids[..7]}]});
        let board = refreshed(&pool, &saved);
        assert!(board["routing_policy"]["projects"]["shop"]["policy"].is_object());
        assert!(board["routing_policy"]["decisions"][&ids[7]].is_null());
    }

    #[test]
    fn the_command_and_its_flags_are_one_context_clue() {
        let rules = json!({"project":"shop","rules":["report export", "--as-csv", "--quiet", "file layout"]});
        let mut task = Task {
            id: "T-shop-20261201-x".into(),
            title: "REPORT   EXPORT --as-csv --quiet is very slow".into(),
            ..Default::default()
        };
        assert_eq!(classify(&task, &[&rules]), None);
        task.title = "report export --as-csv file layout".into();
        assert_eq!(classify(&task, &[&rules]), Some(0));
    }

    #[test]
    fn formatting_changes_do_not_create_extra_votes() {
        assert_eq!(
            terms("订单支付 / BILLING #112"),
            terms("订单支付: billing   113")
        );
        assert_eq!(terms("billing billing").len(), 1);
        assert!(terms("订单支付").contains("支付"));
    }
}
