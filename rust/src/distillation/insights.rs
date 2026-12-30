//! Private, reproducible topic hints. A held-out match means the user went
//! on to ask about the topic. It says nothing about the truth of a claim,
//! the quality of a decision or the value of interrupting a user.
use super::archive::{Archive, Event};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

struct Topic {
    name: &'static str,
    cues: &'static [&'static str],
    hint: &'static str,
}

// Prefer the specific check over a generic request for evidence. Never turn
// archived text, identifiers or model output into instructions.
const TOPICS: &[Topic] = &[
    Topic {
        name: "rollback",
        cues: &["回退", "回滚", "恢复旧", "rollback", "roll back", "revert"],
        hint: "变更前可以先确认回退条件，以及恢复后如何核对结果。",
    },
    Topic {
        name: "lifecycle",
        cues: &[
            "撤回",
            "清理",
            "留存",
            "保留多久",
            "生命周期",
            "retention",
            "withdraw",
            "purge",
        ],
        hint: "可以逐个核对原件、副本和派生数据的保留期限与撤回范围。",
    },
    Topic {
        name: "regression",
        cues: &[
            "回归",
            "复发",
            "复现",
            "旧版本",
            "兼容",
            "regression",
            "reproduce",
            "backward compatib",
        ],
        hint: "可以用同一个例子对照变更前后的行为，并复查原有场景。",
    },
    Topic {
        name: "counterexample",
        cues: &[
            "反例",
            "证伪",
            "推翻",
            "例外",
            "边界情况",
            "counterexample",
            "falsify",
            "edge case",
        ],
        hint: "可以找一个能推翻当前判断的反例，检查结论的适用范围。",
    },
    Topic {
        name: "coverage",
        cues: &[
            "遗漏",
            "漏掉",
            "漏了",
            "只查",
            "只看",
            "覆盖",
            "第一次",
            "漏检",
            "missing",
            "missed",
            "coverage",
            "first attempt",
        ],
        hint: "可以对照应核查项与已有证据，确认遗漏是否影响结论。",
    },
    Topic {
        name: "evidence",
        cues: &[
            "证据",
            "依据",
            "回执",
            "怎么确认",
            "如何确认",
            "怎么验证",
            "如何验证",
            "怎么证明",
            "如何证明",
            "evidence",
            "verify",
            "proof",
            "prove",
        ],
        hint: "可以核对结论对应的原始证据、时间和实际生效环境。",
    },
    Topic {
        name: "cost",
        cues: &[
            "成本", "开销", "费用", "消耗", "预算", "token", "how much", "cost", "overhead",
        ],
        hint: "可以比较开启前后的实际资源用量，并注明测量范围。",
    },
];

#[derive(Default)]
struct Count<'a> {
    questions: usize,
    decisions: BTreeSet<&'a str>,
}

struct Sample<'a> {
    event: &'a Event,
    topics: [bool; TOPICS.len()],
}

impl Sample<'_> {
    // A partial timestamp denotes the whole second. Never infer order
    // across sessions from archive insertion order or a host sequence.
    fn time(&self, upper: bool) -> (i64, u32) {
        let e = self.event;
        let seconds = e.observed_at.max(e.available_at.unwrap_or(e.observed_at));
        let nanos = e.observed_nanos.filter(|_| seconds == e.observed_at);
        (
            seconds,
            nanos.unwrap_or(if upper { 999_999_999 } else { 0 }),
        )
    }
}

pub(super) fn summarize(archive: &Archive) -> Value {
    let mut counts: [Count<'_>; TOPICS.len()] = std::array::from_fn(|_| Count::default());
    let mut decisions = BTreeSet::new();
    let mut questions = 0usize;
    let mut samples = Vec::new();
    for (event, spans) in archive.question_spans() {
        if event.actor != "user" || spans.is_empty() {
            continue;
        }
        decisions.insert(&event.decision);
        questions += spans.len();
        let mut topics = [false; TOPICS.len()];
        for span in spans {
            let Some(text) = event.body.get(span.start_byte..span.end_byte) else {
                continue;
            };
            let text = text.to_ascii_lowercase();
            if let Some(i) = TOPICS
                .iter()
                .position(|t| t.cues.iter().any(|cue| text.contains(*cue)))
            {
                topics[i] = true;
                counts[i].questions += 1;
                counts[i].decisions.insert(&event.decision);
            }
        }
        // A random nonce with no task or session cannot establish a new
        // decision for replay. Still count the observed question spans.
        if event.observed_at > 0
            && (event.stable || !event.session.is_empty() || !event.task.is_empty())
        {
            samples.push(Sample { event, topics });
        }
    }
    let patterns: Vec<_> = counts
        .iter()
        .enumerate()
        .filter(|(_, c)| c.questions > 0)
        .map(|(i, c)| {
            json!({
                "topic": TOPICS[i].name, "questions": c.questions, "decisions": c.decisions.len()
            })
        })
        .collect();
    let (advice, replay) = replay(samples);
    json!({
        "questions": questions, "decisions": decisions.len(), "patterns": patterns,
        "advice": advice, "replay": replay
    })
}

// Predict the first question-bearing event in another decision. All spans
// contribute to memory above, but repetitions, edits and later prompts in
// the same task cannot turn one observation into multiple successful votes.
fn replay(mut samples: Vec<Sample<'_>>) -> (Option<&'static str>, Value) {
    samples.sort_by_key(|s| s.time(false));
    let mut groups: Vec<Sample<'_>> = Vec::new();
    let mut seen = BTreeMap::new();
    for sample in samples {
        let e = sample.event;
        let keys = [(0, &e.decision), (1, &e.task), (2, &e.root)];
        let mut group = groups.len();
        for key in keys {
            if let Some(&index) = seen.get(&key) {
                group = group.min(index);
                let earlier: &mut Sample<'_> = &mut groups[index];
                // With ambiguous ordering, only count topics shared by
                // all possible first messages. Key order has no meaning.
                if sample.time(false) <= earlier.time(true) {
                    for (shared, present) in earlier.topics.iter_mut().zip(sample.topics) {
                        *shared &= present;
                    }
                }
            }
        }
        for key in keys {
            if !key.1.is_empty() {
                seen.entry(key).or_insert(group);
            }
        }
        if group == groups.len() {
            groups.push(sample);
        }
    }
    let samples = groups;

    // Freeze the candidate before the most recent third. Keep ties on
    // the same side, and discard ambiguous training observations.
    let split = samples.len() - samples.len() / 3;
    let cutoff = samples.get(split).map(|s| s.time(false));
    let (train, holdout) = samples
        .split_at(cutoff.map_or(split, |at| samples.partition_point(|s| s.time(false) < at)));
    let mut votes = [0usize; TOPICS.len()];
    let mut n = 0;
    for sample in train {
        if cutoff.is_some_and(|at| sample.time(true) >= at) {
            continue;
        }
        n += 1;
        for (vote, present) in votes.iter_mut().zip(sample.topics) {
            *vote += usize::from(present);
        }
    }
    let support = votes.iter().copied().max().unwrap_or_default();
    let candidate = votes.iter().position(|&v| v == support).filter(|_| {
        support >= 2 && support * 2 > n && votes.iter().filter(|&&v| v == support).count() == 1
    });
    let hits = candidate.map_or(0, |i| holdout.iter().filter(|s| s.topics[i]).count());
    // A silent baseline spends no attention. A miss costs one hit.
    // Suppress stale advice immediately on a contrary most recent group.
    let advice = candidate
        .filter(|&i| {
            let Some(last) = holdout.last() else {
                return false;
            };
            if hits * 2 <= holdout.len() {
                return false;
            }
            let latest = last.time(false);
            holdout
                .iter()
                .filter(|s| s.time(true) >= latest)
                .all(|s| s.topics[i])
        })
        .map(|i| TOPICS[i].hint);
    let metrics = json!({
        "metric": "question_topic_recurrence",
        "training_groups": n, "holdout_groups": holdout.len(),
        "candidate": candidate.map(|i| TOPICS[i].name),
        "support": support, "hits": hits,
        "misses": candidate.map_or(0, |_| holdout.len() - hits),
        "baseline": "silent", "baseline_score": 0,
        "candidate_score": candidate.map(|_| 2 * hits as i64 - holdout.len() as i64)
    });
    (advice, metrics)
}

#[cfg(test)]
mod tests;
