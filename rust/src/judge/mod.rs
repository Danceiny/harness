//! The everyday calls, seen from the height the work is thought from: `harness judge`.
//!
//! A call is made at a fork on the way: is it worth doing, what may it cost, which option, how to test it, who
//! decides, go on or turn. At each fork every layer has its own question. This page picks the one or two that fit
//! the work in hand, with the few facts harness has on it ([`facts`]), and stops there: it gives no verdict, and it
//! derives no layer. An answer can be kept beside the task ([`calls`]).
//!
//! One file per layer holds the cases (`data/judgement/p5.toml` … `p10.toml`), so that each can be read, and
//! written, by somebody who thinks from there.
pub mod answers;
pub mod calls;
mod facts;

use std::sync::OnceLock;

use serde::Deserialize;

use crate::bail;
use crate::tasks::{self, layer_code, layer_rank, Task, LAYERS};
use crate::util::Result;

/// The forks, in the order they are met, with what each is about.
pub const FORKS: [(&str, &str); 6] = [
    ("worth", "Is it worth doing, and from which height?"),
    (
        "budget",
        "What may it cost, in time, money and people's attention?",
    ),
    ("who", "Who decides, and who has to know?"),
    ("option", "Which way, and what carries that choice?"),
    (
        "test",
        "Where is it likely to be wrong, and what would show it?",
    ),
    ("turn", "Go on, take another way, or stop?"),
];

/// The forks met before the work starts.
pub const START: [&str; 3] = ["worth", "budget", "who"];

/// One question a layer asks at a fork, in a situation it knows.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    /// `p7-option-move`: layer, fork, and the name it is asked for by.
    pub id: String,
    /// The situation in a few words, for a reader who sees better than the words of the title what the work is.
    #[serde(default)]
    pub scene: String,
    pub fork: String,
    /// Words of the work that call for this case, English and Chinese. Empty: it fits any work.
    #[serde(default)]
    pub when: Vec<String>,
    /// The question, one sentence.
    pub ask: String,
    /// Where the facts for it are: a harness command or a place to look.
    pub look: String,
    /// What a good answer looks like, with a figure or a rule of thumb where there is one.
    pub good: String,
    /// When the call is not this layer's to make, and whose it is.
    #[serde(default)]
    pub up: String,
}

#[derive(Deserialize)]
struct File {
    case: Vec<Case>,
}

const FILES: [&str; LAYERS.len()] = [
    include_str!("../../data/judgement/p5.toml"),
    include_str!("../../data/judgement/p6.toml"),
    include_str!("../../data/judgement/p7.toml"),
    include_str!("../../data/judgement/p8.toml"),
    include_str!("../../data/judgement/p9.toml"),
    include_str!("../../data/judgement/p10.toml"),
];

impl Case {
    /// The name it is asked for by: `move` in `p7-option-move`; empty for the case that fits any work.
    fn name(&self) -> &str {
        self.id.splitn(3, '-').nth(2).unwrap_or("")
    }
}

/// The cases of a layer; an empty layer is P5.
pub fn cases(layer: &str) -> &'static [Case] {
    static ALL: OnceLock<Vec<Vec<Case>>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        FILES
            .iter()
            .map(|text| {
                toml::from_str::<File>(text)
                    .expect("the shipped cases parse")
                    .case
            })
            .collect()
    });
    &all[layer_rank(layer).unwrap_or(0)]
}

/// Whether a text speaks of `word`: a whole word in English (its plural too), any place in Chinese.
fn speaks_of(text: &str, word: &str) -> bool {
    let word = word.to_lowercase();
    text.match_indices(&word).any(|(at, _)| {
        let ascii = word.is_ascii();
        let before = text[..at].chars().next_back();
        let rest = &text[at + word.len()..];
        let rest = rest
            .strip_prefix("es")
            .filter(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
            .or_else(|| rest.strip_prefix('s'))
            .unwrap_or(rest);
        !ascii
            || !before.is_some_and(|c| c.is_ascii_alphanumeric())
                && !rest.starts_with(|c: char| c.is_ascii_alphanumeric())
    })
}

/// The case of a layer at a fork that fits the text best: the one more of whose words it has, else the one for any work.
pub fn pick(layer: &str, fork: &str, text: &str) -> Option<&'static Case> {
    let text = text.to_lowercase();
    let met = |case: &Case| {
        case.when
            .iter()
            .filter(|word| speaks_of(&text, word))
            .count()
    };
    let here = || cases(layer).iter().filter(|case| case.fork == fork);
    let mut best: Option<(&Case, usize)> = None;
    for case in here() {
        let words = met(case);
        if words > best.map_or(0, |(_, most)| most) {
            best = Some((case, words));
        }
    }
    best.map(|(case, _)| case)
        .or_else(|| here().find(|case| case.when.is_empty()))
}

/// What the work is about, for choosing the case.
fn about(task: Option<&Task>) -> String {
    task.map(|task| format!("{} {}", task.title, task.goal))
        .unwrap_or_default()
}

/// What a fork is about, or which ones there are.
fn fork(name: &str) -> Result<&'static str> {
    match FORKS.iter().find(|(known, _)| *known == name) {
        Some((_, what)) => Ok(what),
        None => bail!(
            "no fork `{}`: {}",
            crate::util::one_line(name, 40),
            FORKS
                .map(|(known, what)| format!("{known} ({what})"))
                .join(" · ")
        ),
    }
}

/// Calls of one fork on the page; the ones before them are counted.
const CALLS: usize = 4;

/// The scenes of a layer at a fork, beside the one shown. The words of a title often miss; whoever reads the page knows.
fn others(layer: &str, fork: &str, shown: &Case) -> String {
    let others: Vec<String> = cases(layer)
        .iter()
        .filter(|case| case.fork == fork && !case.when.is_empty() && case.id != shown.id)
        .map(|case| format!("{} ({})", case.name(), case.scene))
        .collect();
    others.join(" · ")
}

/// The page: the forks asked for, or those met before the work starts, from one layer. A `scene` is the reader's own
/// pick of the case, at every fork that has it.
pub fn page(task: Option<&Task>, asked: &str, layer: &str, scene: &str) -> Result<String> {
    if !asked.is_empty() {
        fork(asked)?;
    }
    let given = tasks::normalize_layer(layer)?;
    let height = if given.is_empty() {
        task.map(|task| task.layer.clone())
            .filter(|layer| !layer.is_empty())
            .unwrap_or_else(|| "task".to_string())
    } else {
        given
    };
    let named = |fork: &str| {
        cases(&height)
            .iter()
            .find(|case| case.fork == fork && !case.when.is_empty() && case.name() == scene)
    };
    let mut forks: Vec<&str> = if asked.is_empty() {
        START.to_vec()
    } else {
        vec![asked]
    };
    if !scene.is_empty() {
        let having: Vec<&str> = FORKS
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| (asked.is_empty() || *name == asked) && named(name).is_some())
            .collect();
        if having.is_empty() {
            let known: Vec<String> = cases(&height)
                .iter()
                .filter(|case| !case.when.is_empty() && (asked.is_empty() || case.fork == asked))
                .map(|case| format!("{} ({})", case.name(), case.scene))
                .collect();
            bail!(
                "no scene `{}` for {}{}: {}",
                crate::util::one_line(scene, 40),
                layer_code(&height),
                if asked.is_empty() {
                    String::new()
                } else {
                    format!(" at `{asked}`")
                },
                known.join(" · ")
            );
        }
        forks = having;
    }
    let known = facts::Known::new(task, &height);
    let taken = task.map(|task| calls::of(&task.id)).unwrap_or_default();
    let mut lines = vec![match task {
        Some(task) => format!(
            "# {} — seen from {}",
            crate::util::one_line(&task.title, 120),
            layer_code(&height)
        ),
        None => format!("# Seen from {}", layer_code(&height)),
    }];
    lines.push("Answer each in a line, with the fact it rests on, and say what you would do. The human changes what they see otherwise.".to_string());
    // No fork is named in an answer; which way to go is what is mostly asked.
    if asked.is_empty() || asked == "option" {
        lines.extend(known.answered().map(|line| format!("- Before: {line}")));
    }
    for name in forks {
        let Some(case) = named(name).or_else(|| pick(&height, name, &about(task))) else {
            continue;
        };
        lines.push(format!("\n## {}\n{}", fork(name)?, case.ask));
        lines.extend(
            known
                .at(name)
                .into_iter()
                .map(|fact| format!("- Known: {fact}")),
        );
        let here: Vec<&calls::Call> = taken.iter().filter(|call| call.fork == name).collect();
        let before = here.len().saturating_sub(CALLS);
        lines.extend(
            here[before..]
                .iter()
                .map(|call| format!("- Taken: {}", call.line())),
        );
        if before > 0 {
            lines.push(format!("- and {before} call(s) before these"));
        }
        lines.extend(known.before(name).map(|line| format!("- Before: {line}")));
        lines.push(format!("- Look: {}\n- Good: {}", case.look, case.good));
        if !case.up.is_empty() {
            lines.push(format!("- Not yours to decide: {}", case.up));
        }
        let others = others(&height, name, case);
        if scene.is_empty() && !others.is_empty() {
            lines.push(format!("- Rather one of these? `--scene <name>`: {others}"));
        }
    }
    let later: Vec<&str> = FORKS
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| !START.contains(name))
        .collect();
    if asked.is_empty() {
        lines.push(format!(
            "\nOn the way: `harness judge {}`. From another height: `--layer {}`.",
            later.join("`, `harness judge "),
            if height == "cross_org" { "P5" } else { "P8" }
        ));
    }
    if task.is_some() {
        let one = if asked.is_empty() { "<fork>" } else { asked };
        lines.push(format!("{}An answer worth keeping: `harness judge take {one} \"<what is done>\" --why \"<the fact it rests on>\"`.", if asked.is_empty() { "" } else { "\n" }));
    }
    Ok(lines.join("\n"))
}

/// One line when work is begun, from P6 up. Below that only when work like it was changed by the human, or failed,
/// and nothing said so already (`told`).
pub fn start_line(task: &Task, told: bool) -> Option<String> {
    let high = layer_rank(&task.layer) >= layer_rank("module");
    if told && !high {
        return None;
    }
    // Another task may be the one in hand.
    let here = if task.state == "active" {
        String::new()
    } else {
        format!(" -t {}", task.id)
    };
    match facts::Known::new(Some(task), &task.layer).lesson() {
        Some(lesson) => Some(format!("Before you start, {lesson}: `harness judge{here}`")),
        None => high.then(|| format!("Before you start: `harness judge{here}` has what {} asks about its worth, its cost and who decides", layer_code(&task.layer))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// What every layer's file has to keep to, whoever writes it.
    #[test]
    fn every_layer_has_a_question_at_every_fork_and_says_it_briefly() {
        let mut ids = BTreeSet::new();
        for layer in LAYERS {
            let cases = cases(layer);
            let code = layer_code(layer).to_lowercase();
            assert!(
                cases.len() <= 24,
                "{layer}: {} cases, a page nobody can keep right",
                cases.len()
            );
            for (fork, _) in FORKS {
                assert_eq!(
                    cases
                        .iter()
                        .filter(|case| case.fork == fork && case.when.is_empty())
                        .count(),
                    1,
                    "{layer}: one case at `{fork}` for any work"
                );
            }
            for case in cases {
                assert!(
                    FORKS.iter().any(|(fork, _)| *fork == case.fork),
                    "{}: no fork {}",
                    case.id,
                    case.fork
                );
                assert!(
                    case.id.starts_with(&format!("{code}-")) && ids.insert(case.id.clone()),
                    "{}: ids are `{code}-…`, each once",
                    case.id
                );
                for (what, text, limit) in [
                    ("ask", &case.ask, 200),
                    ("look", &case.look, 220),
                    ("good", &case.good, 260),
                    ("up", &case.up, 200),
                ] {
                    let size = text.chars().count();
                    assert!(
                        size <= limit && !text.contains('\n') && (what == "up" || size > 0),
                        "{}: {what} has {size} of {limit}",
                        case.id
                    );
                }
                assert!(case.ask.contains('?'), "{}: `ask` asks", case.id);
                assert_eq!(
                    case.when.is_empty(),
                    case.scene.is_empty(),
                    "{}: a case with words has a scene to be asked for by, and only that",
                    case.id
                );
                assert_eq!(
                    case.when.is_empty(),
                    case.name().is_empty(),
                    "{}: the third part of an id is the scene's name",
                    case.id
                );
                assert!(
                    case.id.starts_with(&format!("{code}-{}", case.fork))
                        && case.scene.chars().count() <= 48,
                    "{}: named after its fork, its scene in a few words",
                    case.id
                );
            }
            let asked: BTreeSet<&String> = cases.iter().map(|case| &case.ask).collect();
            assert_eq!(asked.len(), cases.len(), "{layer}: the same question twice");
        }
    }

    /// The words of a title miss often; the reader can then name the scene.
    #[test]
    fn a_scene_is_offered_and_can_be_named() {
        let (some, layer) = LAYERS
            .iter()
            .flat_map(|layer| cases(layer).iter().map(move |case| (case, *layer)))
            .find(|(case, _)| !case.when.is_empty())
            .unwrap();
        let page = |asked: &str, scene: &str| super::page(None, asked, layer, scene);
        let plain = page(&some.fork, "").unwrap();
        assert!(
            !plain.contains(&some.ask)
                && plain.contains(&format!("{} ({})", some.name(), some.scene)),
            "{plain}"
        );
        for asked in [some.fork.as_str(), ""] {
            let named = page(asked, some.name()).unwrap();
            assert!(
                named.contains(&some.ask) && !named.contains("Rather one of these"),
                "{named}"
            );
        }
        let error = page("", "nothing-like-it").unwrap_err();
        assert!(error.message.contains(&some.scene), "{}", error.message);
    }

    /// A question that two layers share says nothing about the height.
    #[test]
    fn no_two_layers_ask_the_same() {
        let mut asked = BTreeSet::new();
        for layer in LAYERS {
            for case in cases(layer) {
                assert!(
                    asked.insert(&case.ask),
                    "{}: another layer asks this too",
                    case.id
                );
            }
        }
    }

    #[test]
    fn a_word_is_met_whole_in_english_and_anywhere_in_chinese() {
        for (text, word, met) in [
            ("fix the flaky test", "flaky", true),
            ("two caches", "cache", true),
            ("add indexes", "index", true),
            ("the cached page", "cache", false),
            ("detest", "test", false),
            ("把队列拆开", "队列", true),
            ("把订单拆开", "队列", false),
            ("", "x", false),
        ] {
            assert_eq!(speaks_of(text, word), met, "{text} / {word}");
        }
    }

    /// Work as people title it, by layer: `<case id> <tab> <title>`, or `- <fork> <tab> <title>` where nothing special
    /// is asked at that fork.
    #[test]
    fn work_as_people_title_it_meets_the_question_meant_for_it() {
        let scenes = [
            include_str!("../../tests/judgement/p5.tsv"),
            include_str!("../../tests/judgement/p6.tsv"),
            include_str!("../../tests/judgement/p7.tsv"),
            include_str!("../../tests/judgement/p8.tsv"),
            include_str!("../../tests/judgement/p9.tsv"),
            include_str!("../../tests/judgement/p10.tsv"),
        ];
        let mut wrong = Vec::new();
        for (layer, text) in LAYERS.iter().zip(scenes) {
            let mut reached: BTreeSet<(&str, bool)> = BTreeSet::new();
            for line in text
                .lines()
                .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
            {
                let (wanted, title) = line
                    .split_once('\t')
                    .unwrap_or_else(|| panic!("{layer}: no tab in `{line}`"));
                let (fork, known) = match wanted.strip_prefix("- ") {
                    Some(fork) => (fork, None),
                    None => {
                        let case = cases(layer)
                            .iter()
                            .find(|case| case.id == wanted)
                            .unwrap_or_else(|| panic!("{layer}: no case {wanted}"));
                        reached.insert((&case.id, title.is_ascii()));
                        (case.fork.as_str(), Some(wanted))
                    }
                };
                let got = pick(layer, fork, title).unwrap();
                if known.map_or(!got.when.is_empty(), |known| got.id != known) {
                    wrong.push(format!(
                        "{layer} {fork}: \u{201c}{title}\u{201d} meets {}, not {wanted}",
                        got.id
                    ));
                }
            }
            for case in cases(layer).iter().filter(|case| !case.when.is_empty()) {
                for english in [true, false] {
                    if !reached.contains(&(case.id.as_str(), english)) {
                        wrong.push(format!(
                            "{}: no scene in {} reaches it",
                            case.id,
                            if english { "English" } else { "Chinese" }
                        ));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
