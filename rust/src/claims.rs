//! A claim that something is done cites the run that shows it.
//!
//! In the task this module was born from, twenty of the human's corrections followed a message in
//! which the agent said that something was done, fixed or published — and was wrong every time:
//! "you did none of it", "two days and zero output". The words cost nothing; the run behind them
//! is what a reader can check.
//!
//! So the last message of a turn is read for claims: sentences that say an outcome is reached —
//! done, fixed, passing, merged, deployed. Every claim must cite an evidence id, which is a command
//! that went through harness with its output, exit code and commit kept, or a commit of a
//! repository the task works on. A citation is checked, not counted: the run must exist, must have
//! passed, and must have been made on the tree as it stands.
//!
//! What a change consists of — "fixed the gateway dropping two fields" — is not a claim. The
//! commit is its evidence, and the Definition of Done asks for that.
use std::path::Path;
use std::sync::OnceLock;
use std::time::SystemTime;

use regex::Regex;

use crate::evidence::{self, Evidence};
use crate::inbox::Message;
use crate::paths::Project;
use crate::requirements;
use crate::tasks::{self, Task};
use crate::util::{self};

/// One sentence of a final message that says an outcome is reached, with what its line cites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// The sentence, as the stop gate quotes it.
    pub said: String,
    /// The evidence ids the sentence's line cites.
    pub evidence: Vec<String>,
    /// The commits the sentence's line cites.
    pub commits: Vec<String>,
}

/// "is done", "was fixed", "tests pass", "no errors", a terse "Done." — the words an outcome is
/// announced with. A line is read sentence by sentence; a hit in any sentence makes the line a claim.
const SAYS: [&str; 12] = [
    r"已(?:经)?(?:按|对|做了|做过|进行了)?[^，。；]{0,24}回归验证",
    r"(?i)\b(?:is|are|was|were|has been|have been|now|'s|’s)\s+(?:now\s+|all\s+)?(?:done|fixed|complete[d]?|resolved|in place|merged|deployed|published|pushed|verified|tested|covered|green|working|live)\b",
    r"(?i)\b(?:tests?|checks?|build|lint|gates?|suite|ci|e2e|specs?|types?|compil\w+)\b[^.;!?]{0,60}?\b(?:pass(?:es|ed)?|green|succeed(?:s|ed)?|clean)\b",
    r"(?i)\b(?:all|everything|every test|both)\b[^.;!?]{0,40}\b(?:pass(?:es|ed)?|green|clean|covered|done|fixed|working|verified|good)\b",
    r"(?i)\b(?:no (?:errors?|failures?|warnings?|issues?|problems?|failing tests?)|nothing (?:fails|is broken|broke)|zero (?:failures?|errors?))\b",
    r"(?i)^\s*(?:all\s+)?(?:done|fixed|ready|shipped|complete[d]?|resolved|all (?:good|green|clear|passing)|it works|working now)\s*[.!]?\s*$",
    r"(?i)\b(?:it|everything|the (?:fix|build|test|page|feature|api|endpoint|flow|login))\s+(?:now\s+)?works\b",
    r"(?i)^\s*(?:i\s+|we\s+)?(?:pushed|merged|deployed|published|shipped|released|landed)\b",
    r"已(?:经)?(?:完成|修复|修好|搞定|合并|合入|部署|上线|实现|验证|提交|通过)|(?:完成|修复|修好|搞定|合并|合入|部署|上线|实现|提交|验证)了",
    r"(?:测试|用例|检查|构建|门禁|单测|回归|编译|验证)[^，。；]{0,20}(?:通过|成功|没问题|正常)|(?:全部|都|均|皆)(?:通过|完成|好了|正常)|(?:没问题|可以|正常|好了)了|(?:功能|接口|页面|服务|路由|构建|部署|上线)(?:已经?|都|均)?(?:可用|正常|跑通|通了|成功)",
    // An outcome stated as a state — the whole of something, no longer used or needed; a merge or
    // push named at the start of a sentence. The issue #41 message opened with
    // "全项目已不再使用 deepseek-v4-pro…已合入 master".
    r"(?i)^\s*(?:(?:the\s+)?(?:whole|entire)\s+\S+[^.;!?]{0,40}\bno longer\b|(?:i\s+|we\s+)?(?:merged|pushed|deployed|published|shipped|released|landed)\b[^.;!?]{0,60}\b(?:into|to)\s+[A-Za-z0-9_.\-/]+)",
    r"(?:全(?:部|项目|部)|整个|所有)[^，。；]{0,12}不再|已(?:经)?不再|已(?:经)?合入|(?:^|[。！？；\s])(?:已)?(?:合并|合入|部署|上线)(?:到|至|进)?\s*[A-Za-z0-9_.\-/]+",
];

/// "not done", "cannot verify", "will be", a condition, a plan: the same words, saying something
/// else. A sentence with one of these is not a claim.
const GUARDS: [&str; 2] = [
    r"(?i)\b(?:not|isn't|aren't|wasn't|weren't|don't|doesn't|didn't|won't|cannot|can't|can not|could not|couldn't|unable|fails?|failed|failure|failing|broken|missing|still|yet|will|would|should|shall|must|may|might|could|plans?|planned|going|needs?|has to|have to|to be|pending|todo|tbd|if|when|until|unless|why|how|whether)\b",
    r"未|没有|无法|不能|尚未|还没|待|需要|将要|计划|如果|为什么|怎么|是否|不过|但是|可是|然而|应该|建议",
];

/// An evidence id, as `harness prove` prints it.
const EVIDENCE_ID: &str = r"\bE-\d{8}-[0-9a-f]{6}\b";

/// A commit, abbreviated or whole.
const COMMIT: &str = r"\b[0-9a-f]{7,40}\b";

struct Rules {
    says: Vec<Regex>,
    guards: Vec<Regex>,
    evidence: Regex,
    commit: Regex,
    task_id: Regex,
    historical_merge: Regex,
    table_merge: Regex,
}

fn compiled(texts: &[&str]) -> Vec<Regex> {
    texts
        .iter()
        .map(|text| Regex::new(text).expect("a claim pattern compiles"))
        .collect()
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| Rules {
        says: compiled(&SAYS),
        guards: compiled(&GUARDS),
        evidence: Regex::new(EVIDENCE_ID).expect("the evidence id pattern compiles"),
        commit: Regex::new(COMMIT).expect("the commit pattern compiles"),
        task_id: Regex::new(r"(?-u:\b)T-[A-Za-z0-9_.-]+").expect("the task id pattern compiles"),
        historical_merge: merge_status(
            r"(?:历史记录显示|旧交接记录显示|(?:the )?(?:history|handoff) (?:says|shows) )",
        ),
        table_merge: merge_status(r"(?:后续(?:实施|实现)?)?"),
    })
}

fn merge_status(source: &str) -> Regex {
    Regex::new(&format!(
        r"(?i)^{source}\s*(?:PR(?:\s*#?\d+)?|\[#\d+\]\(https?://[^\s()]+/pull/\d+\))\s*(?:已(?:经)?合(?:并|入)|was merged)[，。；,.!;！]?$"
    ))
    .expect("the merge status pattern compiles")
}

/// A handoff table can mention an earlier PR. Only its standalone status is attributed
/// to the old record. A new claim, even in an adjacent clause, still needs its own proof.
fn historical_merge(rules: &Rules, line: &str, sentence: &str) -> bool {
    if rules.historical_merge.is_match(sentence) {
        return true;
    }
    if !line.starts_with('|') || !line.contains("/HANDOFF.md") || !rules.task_id.is_match(line) {
        return false;
    }
    let mut cells = sentence.trim_end_matches('|').rsplit('|');
    let status = cells.next().unwrap_or_default().trim();
    rules.table_merge.is_match(status)
        && !cells.any(|cell| rules.says.iter().any(|says| says.is_match(cell)))
}

/// Non-Latin task titles can yield an eight-hex-digit slug. A task or a file path
/// cannot prove a claim, nor should it make an otherwise valid citation fail.
fn commits(rules: &Rules, line: &str) -> Vec<String> {
    let rest = rules.evidence.replace_all(line, " ");
    let rest = rules.task_id.replace_all(&rest, " ");
    rules
        .commit
        .find_iter(&rest)
        .filter_map(|m| {
            let before = &rest[..m.start()];
            let after = &rest[m.end()..];
            let revision_link = ["/commit/", "/commits/", "/blob/", "/tree/"]
                .iter()
                .any(|prefix| before.ends_with(prefix));
            if !revision_link && (before.ends_with(['/', '\\']) || after.starts_with(['/', '\\'])) {
                return None;
            }
            // A run of digits alone is a number, not a commit.
            m.as_str()
                .bytes()
                .any(|c| c.is_ascii_alphabetic())
                .then(|| m.as_str().to_string())
        })
        .collect()
}

fn found(pattern: &Regex, text: &str) -> Vec<String> {
    pattern
        .find_iter(text)
        .map(|found| found.as_str().to_string())
        .collect()
}

/// The line without its list marker and its table cells' edges.
fn bare(line: &str) -> &str {
    let line = line.trim_start_matches(['-', '*', '+', '|']).trim();
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return line;
    }
    line[digits..].trim_start_matches(['.', ')']).trim_start()
}

fn is_separator(line: &str) -> bool {
    let kept: String = line
        .chars()
        .filter(|ch| !matches!(ch, '|' | '-' | ':' | ' '))
        .collect();
    line.contains('-') && kept.is_empty()
}

/// A sentence ends at a full stop, or at a comma followed by a space: a clause is as far as one
/// claim reaches.
fn sentences(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut start = 0;
    for (index, (at, ch)) in chars.iter().enumerate() {
        let next = chars.get(index + 1).map(|(_, next)| *next);
        let cut = match ch {
            '。' | '！' | '？' | '；' | '，' => true,
            '.' | '!' | '?' | ';' => next.map_or(true, char::is_whitespace),
            ',' => next.is_some_and(char::is_whitespace),
            _ => false,
        };
        if !cut {
            continue;
        }
        let end = at + ch.len_utf8();
        if end > start {
            out.push(&line[start..end]);
        }
        start = end;
    }
    if start < line.len() {
        out.push(&line[start..]);
    }
    out
}

/// In a labeled list, a proposed PR merge with an approval number is an
/// action to check in the list gate. Never suppress a separate outcome or
/// a claim that the merge has already taken place.
fn proposed_merge(message: &str, line: &str, sentence: &str) -> bool {
    if !sentence.starts_with("合并") || !is_bullet(line) || !line.contains("R-") {
        return false;
    }
    static ACTION: OnceLock<Regex> = OnceLock::new();
    let action = ACTION.get_or_init(|| {
        Regex::new(concat!(
            r"^合并\s*PR(?:\s*#?\d+)?(?:\s*并(?:安装|更新|部署)\s*[\p{Han}A-Za-z0-9_-]+)?",
            r"\s*[（(]R-\d{8}-[a-f0-9]{6}[）)][。.！!]?$",
        ))
        .expect("the proposed merge pattern compiles")
    });
    action.is_match(sentence)
        && !sentence.contains(['已', '了'])
        && !rules()
            .says
            .iter()
            .any(|rule| rule.is_match(&sentence["合并".len()..]))
        && leftovers(message).iter().any(|item| {
            item.label != UNLABELED && bare(&item.text) == bare(line).trim_end_matches('.')
        })
}

/// A neutral PR status in a discussion must identify its source. Do not treat
/// a decorated action ("I merged ...") or a mismatched link as an attribution.
fn cited_merge(sentence: &str) -> bool {
    static STATUS: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^\[(?:([a-z0-9_.-]+(?:/[a-z0-9_.-]+)?)\s+)?#([1-9][0-9]*)\]",
            r"\(https://github\.com/([a-z0-9_.-]+)/([a-z0-9_.-]+)/pull/([1-9][0-9]*)\)",
            r"\s*(?:已(?:经)?合(?:并|入)|was merged)[，。；,.!;！]?$"
        ))
        .expect("linked merge status")
    });
    STATUS.captures(sentence).is_some_and(|m| {
        m[2] == m[5]
            && m.get(1).is_none_or(|label| {
                let label = label.as_str();
                label.eq_ignore_ascii_case("PR")
                    || label.eq_ignore_ascii_case(&m[4])
                    || label.eq_ignore_ascii_case(&format!("{}/{}", &m[3], &m[4]))
            })
    })
}

/// The claims of `message`, in the order it makes them. Code fences, headings, a table's rule line
/// and a quotation are not read.
pub fn claims(message: &str) -> Vec<Claim> {
    reply_claims(message, false)
}

pub(crate) fn reply_claims(message: &str, discussion: bool) -> Vec<Claim> {
    let rules = rules();
    let mut out = Vec::new();
    let mut fenced = false;
    for raw in message.lines() {
        let line = raw.trim();
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced || line.is_empty() || line.starts_with(['#', '>']) || is_separator(line) {
            continue;
        }
        let evidence = found(&rules.evidence, line);
        let commits = commits(rules, line);
        for sentence in sentences(bare(line)) {
            let sentence = sentence.trim();
            if sentence.is_empty() || sentence.contains(['?', '？']) {
                continue;
            }
            if rules.guards.iter().any(|guard| guard.is_match(sentence)) {
                continue;
            }
            if rules.says.iter().any(|says| says.is_match(sentence)) {
                // Explicit run and revision citations always go through the normal checks.
                if evidence.is_empty()
                    && commits.is_empty()
                    && (historical_merge(rules, line, sentence)
                        || proposed_merge(message, line, sentence)
                        || (discussion && cited_merge(sentence)))
                {
                    continue;
                }
                out.push(Claim {
                    said: util::truncate(sentence, 160),
                    evidence: evidence.clone(),
                    commits: commits.clone(),
                });
            }
        }
    }
    out
}

/// The repositories a task's evidence can be filed under: its root, and every repository under it.
pub(crate) fn projects(task: &Task) -> Vec<Project> {
    let mut out = Vec::new();
    if task.root.is_empty() {
        return out;
    }
    let root = Path::new(&task.root);
    out.push(Project::new(root));
    for baseline in &task.baselines {
        if baseline.path.is_empty() {
            continue;
        }
        let path = root.join(&baseline.path);
        // A baseline path that no longer holds a repository of its own (an uninitialised
        // submodule recorded by an older task) is skipped: asking git for its origin would
        // resolve to the parent, which is already in the list — one extra `git config` per
        // stale path (#746).
        if !crate::tasks::is_repo_root(&path) {
            continue;
        }
        out.push(Project::new(path));
    }
    out
}

/// Where a cited id was recorded, with its record.
fn find(task: &Task, id: &str) -> Option<(Project, Evidence)> {
    projects(task).into_iter().find_map(|project| {
        evidence::load(&project, id)
            .ok()
            .map(|meta| (project, meta))
    })
}

fn has_commit(task: &Task, commit: &str) -> bool {
    projects(task).into_iter().any(|project| {
        util::git_ask(
            &project.root,
            &["cat-file", "-e", &format!("{commit}^{{commit}}")],
        )
        .0 == 0
    })
}

// --- what an attestation rests on --------------------------------------------------------------------------

/// A human's message, as the inbox numbers it.
const MESSAGE_ID: &str = r"\bM-[1-9]\d*\b";

/// Even a real commit or a green run from a sibling task says nothing about this regression.
/// Stop hooks read receipts only. The check itself runs at DoD time.
pub(crate) fn correction_gaps(message: &str, task: &Task) -> Vec<String> {
    static VERIFICATION: OnceLock<Regex> = OnceLock::new();
    let verification = VERIFICATION.get_or_init(|| Regex::new(
        r"(?i)回归|验证|测试|单测|用例|检查|\b(?:tests?|checks?|suite|regressions?|tested|verified|ci)\b"
    ).unwrap());
    let reports: Vec<_> = claims(message)
        .into_iter()
        .filter(|c| verification.is_match(&c.said))
        .collect();
    if reports.is_empty() || task.root.is_empty() {
        return Vec::new();
    }
    let project = Project::new(Path::new(&task.root));
    let messages = crate::inbox::logged(&project);
    let required: Vec<_> = task
        .dod
        .iter()
        .filter(|item| {
            crate::correction::origin(item)
                .is_some_and(|id| crate::correction::holds(&messages, &task.id, id))
        })
        .collect();
    let said: Vec<_> = messages
        .into_iter()
        .filter_map(crate::inbox::of_human)
        .collect();
    if required.is_empty() && crate::correction::reminder(&said, &task.id).is_none() {
        return Vec::new();
    }
    let mut gaps = Vec::new();
    for claim in reports {
        let runs: Vec<_> = claim
            .evidence
            .iter()
            .filter_map(|id| {
                let (repo, run) = find(task, id)?;
                (run.task == task.id
                    && repo.root == project.root
                    && run.exit_code == 0
                    && !run.timed_out
                    && crate::correction::latest(&repo, &task.id, &run.command, id)
                    && !proves_nothing(&run.command)
                    && changed_record(task, id).is_none()
                    && not_standing(id, &run).is_none()
                    && stale(&run, &repo).is_none())
                .then_some(run.command)
            })
            .collect();
        if required.is_empty() && runs.is_empty() {
            gaps.push("Verification of corrected behavior needs a current passing run of this task on the same line. Cite its evidence ID or say what remains unverified.".to_string());
        }
        for item in &required {
            if !runs.contains(&item.check) {
                gaps.push(format!("Correction check {} ({}) needs its current passing receipt on this line. Run the task checks and cite the evidence ID or narrow the claim.", item.id, item.text));
            }
        }
    }
    gaps.sort();
    gaps.dedup();
    gaps
}

/// Programs whose exit code says nothing about the work.
const PROVES_NOTHING: [&str; 7] = [":", "true", "echo", "printf", "exit", "sleep", "pwd"];

/// Programs that only carry another command line: what they prove is what they were given to run.
const CARRIES_OTHERS: [&str; 4] = ["sh", "bash", "zsh", "ssh"];

pub(crate) fn proves_nothing(command: &str) -> bool {
    let segments = crate::shell::parse(command, "", None);
    // A shell handed a command line is read as that command line, and the reader keeps the shell
    // itself as a segment beside what it found inside. Judging the shell would let `sh -c 'true'`
    // pass for work, so the carrier is set aside and the commands it carries are read (#459). A
    // carrier with nothing inside it, `sh build.sh`, carries a script this cannot read: it stands.
    let inside: Vec<&str> = segments
        .iter()
        .map(|one| one.name())
        .filter(|name| !CARRIES_OTHERS.contains(name))
        .collect();
    !inside.is_empty() && inside.iter().all(|one| PROVES_NOTHING.contains(one))
}

/// The human's own messages that `text` names, each said since the task began.
fn human_messages(text: &str, task: &Task, project: &Project) -> util::Result<Vec<Message>> {
    static ID: OnceLock<Regex> = OnceLock::new();
    let ids = ID.get_or_init(|| Regex::new(MESSAGE_ID).expect("the message id pattern compiles"));
    let mut said = Vec::new();
    for id in found(ids, text) {
        let message = crate::inbox::get(project, &id)?;
        if message.source == "manual" {
            crate::bail!("{id} is a summary an agent wrote, not the human's own message");
        }
        if util::parse_iso(&message.at)? < util::parse_iso(&task.created)? {
            crate::bail!("{id} was said before this task existed: it confirms nothing about it");
        }
        said.push(message);
    }
    Ok(said)
}

fn as_quoted(said: &[Message]) -> String {
    let quoted: Vec<String> = said
        .iter()
        .map(|message| {
            format!(
                "{}: \u{201c}{}\u{201d}",
                message.id,
                util::one_line(&message.text, 120)
            )
        })
        .collect();
    quoted.join("; ")
}

/// The human's own words that `text` names, quoted, so that whoever reads the record sees what was
/// taken for a yes. None when it names no message.
pub fn human_word(text: &str, task: &Task, project: &Project) -> util::Result<Option<String>> {
    let said = human_messages(text, task, project)?;
    Ok((!said.is_empty()).then(|| as_quoted(&said)))
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where a run has the words — its `command` or its `output` — or `None` when it has them nowhere.
fn where_shows(run: &Evidence, words: &str) -> Option<&'static str> {
    if squeezed(&run.command).contains(words) {
        return Some("command");
    }
    let log = run
        .path
        .as_ref()
        .map(|path| Path::new(path).join("output.log"));
    let output = log
        .and_then(|log| std::fs::read(log).ok())
        .unwrap_or_default();
    squeezed(&String::from_utf8_lossy(&output))
        .contains(words)
        .then_some("output")
}

/// Whether a run's output, or the command itself, holds the words.
fn shows(run: &Evidence, words: &str) -> bool {
    where_shows(run, words).is_some()
}

/// How a run that did not pass ended, said so that the reader can go and look: what it ran, and
/// what that came back with.
fn how_it_ended(meta: &Evidence) -> String {
    let ended = if meta.timed_out {
        format!("timed out (exit code {})", meta.exit_code)
    } else {
        format!("failed with exit code {}", meta.exit_code)
    };
    format!("`{}` {ended}", util::one_line(&meta.command, 80))
}

/// What a refusal says of the runs that passed when the words are in none of them.
fn silent_passed(passed: &[Evidence]) -> String {
    match passed.len() {
        0 => String::new(),
        1 => format!(" {} passed and does not show them.", passed[0].id),
        more => format!(
            " {} and {} more passed and do not show them.",
            passed[0].id,
            more - 1
        ),
    }
}

/// The inner argv of `run` that carries a flag which quiets a runner's per-test lines, when one does
/// (#458). Common spellings only: `-q` (`cargo test -q`) and `--quiet` / `--silent`.
fn quieter(run: &Evidence) -> Option<&Vec<String>> {
    run.argv.iter().find(|argv| {
        argv.iter()
            .skip(1)
            .any(|word| matches!(word.as_str(), "-q" | "--quiet" | "--silent"))
    })
}

/// A hint when a passing run that showed none of the words ran with a quiet flag inside it: the
/// flag can suppress the per-test lines a by-name quote matches. Advisory only — the quote is still
/// not found and the check is not loosened.
fn quiet_hint(passed: &[Evidence]) -> String {
    passed
        .iter()
        .find_map(|run| {
            quieter(run).map(|argv| {
                format!(
                    " {} ran `{}` inside it, and a quiet flag can suppress the per-test lines a by-name quote matches; run it without the quiet flag and quote the line.",
                    run.id,
                    util::one_line(&crate::evidence::argv_text(argv), 120)
                )
            })
        })
        .unwrap_or_default()
}

/// The evidence of an item no command decides, checked: it names a run of this task's repositories
/// that passed, or the human's own message. An agent's word alone is not evidence, nor is a message
/// that says no, or one the human has since changed the requirement after. `quote` is the words in
/// the message or the run that show the item; from `module` up, and for a task that names no layer,
/// a run is cited with them, so that a green run about something else does not pass for this. A run
/// that did not pass supports nothing, so a refusal that follows one names the run, what it ran and
/// how it ended — never the quote, which can be in that run's own output (#435). A run that started
/// before the task record was created is set aside too: its result was already in hand when the item
/// was written, so the item could have been written to fit the result instead of the result
/// answering the item. That rule costs whoever meets it a re-run, so the refusal gives the reason
/// and not only the verdict. Returns the text to keep, with the words.
pub fn attestation(
    text: &str,
    quote: &str,
    item: &str,
    task: &Task,
    project: &Project,
) -> util::Result<String> {
    let mut passed: Vec<Evidence> = Vec::new();
    let mut weak = Vec::new();
    // The cited runs that are not counted, each with why, kept whole: only `passed` is read for the
    // quote, so a run set aside here is what answers a quote found nowhere else.
    let mut set_aside: Vec<(Evidence, String)> = Vec::new();
    for id in found(&rules().evidence, text) {
        let Some((_, meta)) = find(task, &id) else {
            crate::bail!("{id}: no run recorded for this task's repositories produced it");
        };
        let why = if meta.timed_out || meta.exit_code != 0 {
            format!("did not pass: {}", how_it_ended(&meta))
        } else if crate::seal::omitted(&meta) {
            "arrived without its raw output (omitted, not verified)".to_string()
        } else if util::parse_iso(&meta.started)? < util::parse_iso(&task.created)? {
            "ran before this task existed: its result was already in hand when the item was written, so the \
             item could have been written to fit it"
                .to_string()
        } else if proves_nothing(&meta.command) {
            format!(
                "is `{}`, which passes whatever the work is",
                util::one_line(&meta.command, 60)
            )
        } else {
            passed.push(meta);
            continue;
        };
        weak.push(format!("{id} {why}"));
        set_aside.push((meta, why));
    }
    let quote = squeezed(quote);
    let holds = |message: &Message| !quote.is_empty() && squeezed(&message.text).contains(&quote);
    let mut said = human_messages(text, task, project)?;
    // A string baked into an inline program can be found twice, in the command and
    // in its output. Neither occurrence independently observes what the string claims.
    let mut inline = None;
    let supports = |run: &Evidence| {
        if !shows(run, &quote) {
            return false;
        }
        if crate::shell::parse(&run.command, "", None)
            .iter()
            .filter_map(|segment| segment.inline_source())
            .any(|source| squeezed(&source).contains(&quote))
        {
            inline = Some(run.id.clone());
            return false;
        }
        true
    };
    if !quote.is_empty() && !said.iter().any(holds) && !passed.iter().any(supports) {
        if let Some(id) = inline {
            crate::bail!(
                "{id}: the quoted words are already in the inline program or print arguments. Printing them cannot establish “{}”. \
                 Review what the check measured. Cite an observed result or leave the item open for review.",
                util::one_line(item, 80)
            );
        }
        // The words can be in a run that was set aside, and then the run is why nothing read them:
        // say which side of that run has them, and why the run does not count. The quote is not what
        // is wrong (#435, #449).
        let quiet = quiet_hint(&passed);
        if let Some((run, why, side)) = set_aside
            .iter()
            .find_map(|(run, why)| where_shows(run, &quote).map(|side| (run, why, side)))
        {
            crate::bail!(
                "\u{201c}{quote}\u{201d} is in the {side} of {id}, and that run {why}, so what it printed is not \
                 read as evidence. The run is what is wrong here, not the quote \u{2014} a run that was set aside \
                 supports nothing, whatever it printed.{silent}{quiet} Cite a run that passed \
                 (`harness prove -- <command>`), or the human's message that confirms it (M-\u{2026})",
                id = run.id,
                silent = silent_passed(&passed),
            );
        }
        // No run that was set aside has them either. The runs are still named first: a red run is the
        // cause a reader can act on, and the quote may well be there once it passes.
        if !set_aside.is_empty() {
            let why = set_aside
                .iter()
                .map(|(run, why)| format!("{} {why}", run.id))
                .collect::<Vec<String>>()
                .join("; ");
            crate::bail!(
                "{why}. A run that was set aside supports nothing, whatever it printed; and \
                 \u{201c}{quote}\u{201d} matches none of what is cited here \u{2014} not a run that passed, not the \
                 human's messages, not the command or output of a run that was set aside.{quiet} Cite a run that passed \
                 (`harness prove -- <command>`), or quote the words as they stand in the message, the command or \
                 its output"
            );
        }
        crate::bail!("\u{201c}{quote}\u{201d} is in none of what is cited: quote the words as they stand in the message, the command or its output.{quiet}");
    }
    let last_change = requirements::changes(task).pop();
    for message in &said {
        if let Some((clause, about)) = requirements::denial(&message.text, item) {
            if about {
                crate::bail!("{} says \u{201c}{clause}\u{201d}: that is about this item, and it is not a yes. Do what is missing, then cite the run or the human's next message", message.id);
            }
            if !holds(message) || requirements::denial(&quote, item).is_some() {
                crate::bail!("{} also says \u{201c}{clause}\u{201d}. Add `--quote \"<the words that confirm this item>\"`, or cite something else", message.id);
            }
        }
        if let Some(change) = last_change
            .as_ref()
            .filter(|change| !text.contains(&change.id))
        {
            if util::parse_iso(&change.at)? > util::parse_iso(&message.at)? {
                crate::bail!("{} was said before {} changed the requirement (\u{201c}{}\u{201d}). Cite something newer, or name {} too when it does not touch this item",
                    message.id, change.id, util::one_line(&change.text, 80), change.id);
            }
        }
    }
    // A message that changed the requirement confirms nothing, unless its words that do are quoted.
    said.retain(|message| {
        let confirms = message.kind != "change" || holds(message);
        if !confirms {
            weak.push(format!(
                "{} changed the requirement, it does not confirm the result",
                message.id
            ));
        }
        confirms
    });
    if !said.is_empty() {
        return Ok(format!("{} [the human, {}]", text.trim(), as_quoted(&said)));
    }
    if let Some(run) = passed.first() {
        if !quote.is_empty() {
            return Ok(format!(
                "{} [\u{201c}{}\u{201d}]",
                text.trim(),
                util::one_line(&quote, 120)
            ));
        }
        if tasks::asks_for_quote(&task.layer) {
            crate::bail!(
                "{} passed `{}`. Say where it shows \u{201c}{}\u{201d}: add `--quote \"<the words in its output, such as the name of the test>\"` (asked from P6 up, and of a task that names no layer)",
                run.id, util::one_line(&run.command, 60), util::one_line(item, 80)
            );
        }
        return Ok(text.trim().to_string());
    }
    crate::bail!(
        "nothing here can be checked{}. Name one of: a run that passed (`harness prove -- <command>` prints its \
         E-… id); the human's own message that confirms it (M-…, `harness inbox list --all`). The human can also \
         run this themselves, in their own terminal. Better still, let a command decide the item: \
         `harness dod add \"…\" --check \"<command>\"`",
        if weak.is_empty() { String::new() } else { format!(" ({})", weak.join("; ")) }
    )
}

// --- leftovers: what a final message lists as still to do ------------------------------------------------

/// A label that announces a list of what is still left: "遗留", "**Remaining**", "TODO left:",
/// "Follow-ups:", "Pending:". Matched at the start of a line (after a list or heading marker).
/// A generic "next step" is no label: the contract asks every report for one.
const LEFTOVER_LABEL: &str = r"(?i)(?:^|(?P<lead>[.!?。！？;；—–]\s+|\s+[—–-]\s+|(?:均为|列为|标为)\s*))(?:[#*+\-]+\s*)?(?:\*\*|__)?\s*(?P<label>遗留(?:事项|问题|任务|工作)?|待办(?:事项|列表|清单|任务)?|待处理(?:事项|问题|任务|工作)?|剩余(?:事项|工作|任务|问题)|未完成(?:事项|工作|任务|项)?|后续(?:事项|工作|任务)|remaining(?:\s+(?:work|items?|todos?|tasks?))?|leftovers?|left\s+over|pending(?:\s+(?:items?|work|tasks?))?|follow[- ]?ups?|to-?dos?(?:\s+(?:left|list|items?))?|still\s+(?:to\s+do|open|left|remaining)|what(?:'s| is| remains)\s+(?:left|open|next)|open\s+items?|not\s+done(?:\s+yet)?|outstanding)(?P<after>.*)$";

/// A bullet that says something is still open even without a label above it.
const LEFTOVER_WORDS: &str = r"(?i)\b(?:pending|follow[- ]?up|todo|tbd|not\s+done|still\s+(?:open|pending|left|to\s+be|needs?|has\s+to)|needs?\s+(?:to\s+be|another|a\s+release|a\s+deploy)|waiting\s+(?:on|for)|awaiting|blocked\s+(?:on|by|until)|until\s+[^.;!?]{0,40}\b(?:ships?|lands?|merges?|closes?|deploys?|happens?|releases?))\b|遗留|待(?:办|发布|部署|确认|合并|完成)|还需|尚未|还没|未完成|等(?:待|下一|发布|部署|确认|合并)|后再|才能";

/// Words that turn an item into its opposite: "no remaining items", "nothing pending", "无遗留".
const NO_LEFTOVER: &str = r"(?i)^\s*(?:no|zero|nothing|none|not\s+any|without)\b|^\s*(?:无|没有|已无|零)|(?i)(?::\s*)?(?:none|nothing|n/a|no\s+\w+)\s*[.!]?\s*$|(?:无|没有|暂无|已无)\s*[。.!]?\s*$";

/// What sits in front of a label that means its opposite: "no remaining work", "无遗留".
const NO_LEFTOVER_BEFORE: &str =
    r"(?i)(?:\b(?:no|zero|nothing|none|not\s+any|without)\s+$)|(?:无|没有|已无|零)\s*$";

/// The label of an item that no heading announced.
pub const UNLABELED: &str = "leftover";

/// One leftover item as the stop gate quotes it, with the words that announced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// The line or clause naming what is left, as the gate quotes it.
    pub said: String,
    /// The label of the list it is in, when it had one ("遗留", "Remaining", ...); [`UNLABELED`] otherwise.
    pub label: String,
    /// The whole item, untruncated, where the ids it cites are read.
    pub text: String,
}

fn label_pattern() -> &'static Regex {
    static LABEL: OnceLock<Regex> = OnceLock::new();
    LABEL.get_or_init(|| Regex::new(LEFTOVER_LABEL).expect("the leftover label pattern compiles"))
}

fn leftover_words() -> &'static Regex {
    static WORDS: OnceLock<Regex> = OnceLock::new();
    WORDS.get_or_init(|| Regex::new(LEFTOVER_WORDS).expect("the leftover word pattern compiles"))
}

fn no_leftover() -> &'static Regex {
    static NONE: OnceLock<Regex> = OnceLock::new();
    NONE.get_or_init(|| Regex::new(NO_LEFTOVER).expect("the no-leftover pattern compiles"))
}

fn no_leftover_before() -> &'static Regex {
    static NONE: OnceLock<Regex> = OnceLock::new();
    NONE.get_or_init(|| Regex::new(NO_LEFTOVER_BEFORE).expect("the no-leftover prefix compiles"))
}

fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
}

/// Only the reported classification, never another cue in the same sentence.
pub(crate) fn reported_wait(before: &str) -> bool {
    static PREFIX: OnceLock<Regex> = OnceLock::new();
    PREFIX
        .get_or_init(|| Regex::new(r"误(?:判|认)为(?:助手|模型|代理|我)?(?:正在|在)?$").unwrap())
        .is_match(before.trim_end())
}

fn is_bullet(line: &str) -> bool {
    let trimmed = line.trim_start();
    (trimmed.starts_with(['-', '*', '+', '•']) && !trimmed.starts_with("**"))
        || trimmed
            .chars()
            .take_while(char::is_ascii_digit)
            .count()
            .gt(&0)
            && (trimmed.contains(". ") || trimmed.contains(") ") || trimmed.contains('、'))
}

/// What follows a label when the label really opens a list: the end of the line, a colon, or a
/// word for a list and then one of those. `None` for "Remaining balance is 10".
fn after_label(after: &str) -> Option<&str> {
    static OPENING: OnceLock<Regex> = OnceLock::new();
    let opening = OPENING.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:\*\*|__)?\s*(?:(?:items?|work|tasks?|todos?|things|list|事项|问题|任务|工作|列表|清单)(?:\*\*|__)?\s*)?(?:[（(][^)）]{0,12}[)）](?:\*\*|__)?\s*)?(?P<end>[:：]|。(?:\*\*|__)?$|$)",
        )
        .expect("the label opening pattern compiles")
    });
    let found = opening.captures(after)?;
    let end = found.get(0)?.end();
    Some(after[end..].trim().trim_start_matches(['*', '_']).trim())
}

/// The label that opens `line`, and what follows it on that line.
fn opening_label(line: &str) -> Option<(String, &str)> {
    let pattern = label_pattern();
    let mut from = 0;
    while from <= line.len() {
        let found = pattern.captures_at(line, from)?;
        let whole = found.get(0)?;
        let label = found.name("label")?;
        let after = found.name("after")?.as_str();
        let negated = no_leftover_before().is_match(&line[..whole.start()])
            || no_leftover_before().is_match(&line[..label.start()]);
        if !negated {
            if let Some(rest) = after_label(after) {
                return Some((label.as_str().trim().to_string(), rest));
            }
        }
        // The match ran to the end of the line: look again after this label.
        from = label.end();
    }
    None
}

/// An item already ticked off: `- [x] …`, `~~…~~`, `✅ …`.
fn ticked(item: &str) -> bool {
    let item = item.trim_start();
    let lower = item.get(..3).map(str::to_ascii_lowercase);
    lower.as_deref() == Some("[x]")
        || item.starts_with(['✅', '☑', '✔'])
        || (item.starts_with("~~")
            && item.len() > 4
            && item.trim_end_matches(['.', '。']).ends_with("~~"))
}

/// One item: a clause or a whole bullet, trimmed of markup.
fn as_item(text: &str, label: &str) -> Option<Leftover> {
    let cleaned = text
        .trim()
        .trim_start_matches(['-', '*', '+', '|', '•'])
        .trim()
        .trim_matches('*')
        .trim()
        .trim_end_matches(['.', '!'])
        .trim();
    if cleaned.is_empty() || ticked(bare(cleaned)) || no_leftover().is_match(bare(cleaned)) {
        return None;
    }
    // A lone word ("Remaining", "Pending") is the label itself, not an item.
    if !has_cjk(cleaned) && cleaned.split_whitespace().count() < 2 {
        return None;
    }
    Some(Leftover {
        said: util::truncate(cleaned, 160),
        label: label.to_string(),
        text: cleaned.to_string(),
    })
}

/// The leftovers of `message`, in the order they are listed: what each label announces, and any
/// bullet that says on its own that something is pending, waiting or not done ([`UNLABELED`]).
/// Code fences and quotations are not read.
pub fn leftovers(message: &str) -> Vec<Leftover> {
    let words = leftover_words();
    let mut out: Vec<Leftover> = Vec::new();
    let mut fence: Option<&str> = None;
    let mut section = String::new();
    let mut in_section = false;
    let mut last_was_label = false;
    let mut bulleted = false;
    for raw in message.lines() {
        let line = raw.trim();
        if let Some(marker) = ["```", "~~~"].into_iter().find(|m| line.starts_with(m)) {
            if fence.is_none() {
                fence = Some(marker);
            } else if fence == Some(marker) {
                fence = None;
            }
            continue;
        }
        if fence.is_some() || line.starts_with('>') {
            continue;
        }
        if line.is_empty() {
            if !last_was_label {
                in_section = false;
            }
            continue;
        }
        let is_heading = line.starts_with('#');
        if let Some((word, rest)) = opening_label(line) {
            section = word;
            bulleted = false;
            if !rest.is_empty() {
                out.extend(
                    rest.split(['；', ';'])
                        .filter_map(|part| as_item(part, &section)),
                );
                in_section = false;
            } else {
                in_section = true;
            }
            last_was_label = in_section;
            continue;
        }
        let bullet = is_bullet(line);
        if in_section && !is_heading {
            // A plain line after a bulleted list is the next paragraph, not one more item.
            if bulleted && !bullet && !raw.starts_with([' ', '\t']) {
                in_section = false;
            } else {
                bulleted |= bullet;
                out.extend(as_item(line, &section));
                last_was_label = false;
                continue;
            }
        }
        last_was_label = false;
        if is_heading {
            in_section = false;
            continue;
        }
        if bullet
            && !ticked(bare(line))
            && words
                .find_iter(line)
                .any(|m| m.as_str() != "等待" || !reported_wait(&line[..m.start()]))
        {
            out.extend(
                line.split(['；', ';'])
                    .filter_map(|part| as_item(part, UNLABELED)),
            );
        }
    }
    let mut seen: Vec<String> = Vec::new();
    out.retain(|item| {
        if seen.contains(&item.said) {
            false
        } else {
            seen.push(item.said.clone());
            true
        }
    });
    out
}

/// The newest moment anything under `path` was written: a directory's own time moves only when an
/// entry is added, not when a file in it is edited.
fn newest(path: &Path, visits: &mut usize) -> Option<SystemTime> {
    *visits -= 1;
    if *visits == 0 {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    let mut latest = meta.modified().ok();
    if meta.is_dir() {
        for entry in std::fs::read_dir(path).ok()?.flatten() {
            if entry.file_name().to_string_lossy() == ".git" {
                continue;
            }
            if let Some(found) = newest(&entry.path(), visits) {
                latest = latest.max(Some(found));
            }
        }
    }
    latest
}

/// The first ten of a commit, the way git prints it short.
fn short(sha: &str) -> String {
    sha.chars().take(10).collect()
}

/// Why a passed run no longer stands for the tree: it ran before a commit was made, or before a
/// file that is still uncommitted was written.
pub(crate) fn stale(meta: &Evidence, project: &Project) -> Option<String> {
    let root = &project.root;
    let head = util::git_head(root);
    if !head.is_empty() && !meta.head.is_empty() && head != meta.head {
        return Some(format!(
            "it ran on {} and the repository is at {}",
            short(&meta.head),
            short(&head)
        ));
    }
    // The run's directory was last written when the run ended: the file system's clock for both
    // sides of the comparison, never a clock a test can pin.
    let Some(started) = std::fs::metadata(meta.path.as_deref()?)
        .ok()
        .and_then(|meta| meta.modified().ok())
    else {
        return None;
    };
    let entries = util::git_status(root)?;
    let mut visits = 20_000usize;
    let touched: Vec<&str> = entries
        .iter()
        .filter(|entry| {
            newest(&root.join(&entry.path), &mut visits).is_some_and(|written| written > started)
        })
        .map(|entry| entry.path.as_str())
        .collect();
    if touched.is_empty() {
        return None;
    }
    Some(format!(
        "{} was written after it",
        match touched.len() {
            1 => touched[0].to_string(),
            _ => format!("{} and {} more", touched[0], touched.len() - 1),
        }
    ))
}

fn changed(id: &str, why: &str) -> String {
    format!("cites {id}, and its record is not what was written when it ran ({why}): run the check again")
}

/// Why a cited run's record no longer counts, whether or not its `meta.json` still reads.
fn changed_record(task: &Task, id: &str) -> Option<String> {
    if let Some((_, meta)) = find(task, id) {
        return crate::seal::altered(&meta);
    }
    projects(task)
        .into_iter()
        .find_map(|project| evidence::altered_here(&project, id))
}

/// Why a cited run cannot support a claim here: its record changed, or it arrived without its raw
/// output (a bundle exported without logs). `None` when it stands as it was written.
fn not_standing(id: &str, meta: &Evidence) -> Option<String> {
    if let Some(why) = crate::seal::altered(meta) {
        return Some(changed(id, &why));
    }
    if crate::seal::omitted(meta) {
        return Some(format!(
            "cites {id}, and its raw output is not carried (omitted, not verified): run the check again here"
        ));
    }
    None
}

/// The runs `text` names whose records changed after they were made: an attestation that rests on one
/// rests on nothing.
pub fn altered(text: &str, task: &Task) -> Vec<String> {
    found(&rules().evidence, text)
        .iter()
        .filter_map(|id| match find(task, id) {
            Some((_, meta)) => not_standing(id, &meta),
            None => changed_record(task, id).map(|why| changed(id, &why)),
        })
        .collect()
}

/// Whether a run that `text` cites shows what it is cited for. `None` when it cites none; an error when the
/// run does not exist, did not pass or was altered; `false` when it says nothing about this task's work.
pub fn observed(text: &str, task: &Task) -> Option<Result<bool, String>> {
    let ids = found(&rules().evidence, text);
    let mut seen = false;
    for id in &ids {
        let Some((_, meta)) = find(task, id) else {
            if let Some(why) = changed_record(task, id) {
                return Some(Err(changed(id, &why)));
            }
            return Some(Err(format!(
                "no run {id} is recorded for this task's repositories"
            )));
        };
        if meta.timed_out || meta.exit_code != 0 {
            return Some(Err(format!("{id} did not pass")));
        }
        if let Some(why) = not_standing(id, &meta) {
            return Some(Err(why));
        }
        let since = util::parse_iso(&meta.started).ok() >= util::parse_iso(&task.created).ok();
        seen |= since && !proves_nothing(&meta.command);
    }
    (!ids.is_empty()).then_some(Ok(seen))
}

/// The run with this id in one of the task's repositories.
pub(crate) fn run_of(id: &str, task: &Task) -> Option<Evidence> {
    find(task, id).map(|(_, meta)| meta)
}

/// The runs `text` names, each once.
pub(crate) fn cited(text: &str) -> Vec<String> {
    found(&rules().evidence, text)
}

/// Why none of the runs `text` cites is a passing run about everything `wanted` names (#236): empty when
/// one is.
pub fn not_about(
    wanted: &std::collections::BTreeMap<String, String>,
    text: &str,
    task: &Task,
) -> Vec<String> {
    let ids = found(&rules().evidence, text);
    if ids.is_empty() {
        return vec!["it cites no run (E-…)".to_string()];
    }
    let mut why = Vec::new();
    for id in ids {
        let Some((_, meta)) = find(task, &id) else {
            why.push(format!(
                "no run recorded for this task's repositories is {id}"
            ));
            continue;
        };
        if meta.exit_code != 0 || meta.timed_out {
            why.push(format!("{id} did not pass"));
            continue;
        }
        let missing = evidence::missing_under_test(wanted, &meta);
        if missing.is_empty() {
            return Vec::new();
        }
        why.extend(missing);
    }
    why
}

/// What is wrong with the claims of `message`, for `task`: empty when each is supported by a run
/// that exists, passed, and was made on the tree as it stands.
pub fn problems(message: &str, task: &Task) -> Vec<String> {
    let mut out = Vec::new();
    for claim in claims(message) {
        if claim.evidence.is_empty() && claim.commits.is_empty() {
            out.push(format!(
                "“{}” says an outcome is reached and cites no evidence. Run the check through harness — `harness prove -- <command>` keeps its output, exit code and commit — and cite the id it prints.",
                claim.said
            ));
            continue;
        }
        for id in &claim.evidence {
            if let Some(why) = changed_record(task, id) {
                out.push(changed(id, &why));
                continue;
            }
            let Some((project, meta)) = find(task, id) else {
                out.push(format!(
                    "cites {id}: no run recorded for this task's repositories produced it"
                ));
                continue;
            };
            if meta.timed_out {
                out.push(format!(
                    "cites {id}, and that run timed out: a run that did not end supports nothing"
                ));
            } else if meta.exit_code != 0 {
                out.push(format!(
                    "cites {id}, and that run failed (exit code {}): a failing run supports nothing — fix it and run it again",
                    meta.exit_code
                ));
            } else if let Some(why) = not_standing(id, &meta) {
                out.push(why);
            } else if let Some(why) = stale(&meta, &project) {
                out.push(format!(
                    "cites {id}, but {why}: run it again on the tree as it stands"
                ));
            }
        }
        for commit in &claim.commits {
            if !has_commit(task, commit) {
                out.push(format!(
                    "cites {commit}: no repository of this task has that commit"
                ));
            }
        }
    }
    out
}

/// What is wrong with the claims of `message` for a session with no task in hand, judged against
/// `project`: a cited evidence id must be a passing run of this project on the tree as it stands,
/// and a cited commit must exist in the project's repository. Same rules as [`problems`].
pub fn problems_in_project(message: &str, project: &Project) -> Vec<String> {
    project_claim_problems(&claims(message), project)
}

pub(crate) fn project_claim_problems(claims: &[Claim], project: &Project) -> Vec<String> {
    let mut out = Vec::new();
    for claim in claims {
        if claim.evidence.is_empty() && claim.commits.is_empty() {
            out.push(format!(
                "“{}” says an outcome is reached and cites no evidence. Run the check through harness — `harness prove -- <command>` keeps its output, exit code and commit — and cite the id it prints.",
                claim.said
            ));
            continue;
        }
        for id in &claim.evidence {
            let meta = match evidence::load(project, id) {
                Ok(meta) => meta,
                Err(_) => {
                    if let Some(why) = evidence::altered_here(project, id) {
                        out.push(changed(id, &why));
                    } else {
                        out.push(format!(
                            "cites {id}: no run recorded for this project produced it"
                        ));
                    }
                    continue;
                }
            };
            if meta.timed_out {
                out.push(format!(
                    "cites {id}, and that run timed out: a run that did not end supports nothing"
                ));
            } else if meta.exit_code != 0 {
                out.push(format!(
                    "cites {id}, and that run failed (exit code {}): a failing run supports nothing — fix it and run it again",
                    meta.exit_code
                ));
            } else if let Some(why) = crate::seal::altered(&meta) {
                out.push(changed(id, &why));
            } else if crate::seal::omitted(&meta) {
                out.push(format!(
                    "cites {id}, and its raw output is not carried (omitted, not verified): run the check again here"
                ));
            } else if let Some(why) = stale(&meta, project) {
                out.push(format!(
                    "cites {id}, but {why}: run it again on the tree as it stands"
                ));
            }
        }
        for commit in &claim.commits {
            if !in_project(project, commit) {
                out.push(format!(
                    "cites {commit}: this project's repository has no such commit"
                ));
            }
        }
    }
    out
}

fn in_project(project: &Project, commit: &str) -> bool {
    util::git_ask(
        &project.root,
        &["cat-file", "-e", &format!("{commit}^{{commit}}")],
    )
    .0 == 0
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::evidence::CommandSpec;
    use crate::paths;
    use crate::tasks;
    use crate::testutil::{self, Home};

    struct World {
        repo: PathBuf,
        project: Project,
        task: Task,
        _home: Home,
    }

    fn world(prefix: &str) -> World {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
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
            repo,
            project,
            task,
            _home: home,
        }
    }

    fn prove(world: &World, command: &str) -> Evidence {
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

    fn commit(world: &World, name: &str) -> String {
        std::fs::write(world.repo.join(name), "one more line\n").unwrap();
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
                name,
            ],
        );
        util::git_head(&world.repo)
    }

    fn said(message: &str) -> Vec<String> {
        claims(message)
            .into_iter()
            .map(|claim| claim.said)
            .collect()
    }

    fn strs(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn an_outcome_is_heard_in_english_and_in_chinese() {
        assert_eq!(
            said("The migration is done. All tests pass. No errors."),
            strs(&["The migration is done.", "All tests pass.", "No errors."])
        );
        assert_eq!(
            said("- Pushed 1a2b3c4 to origin.\n- It was deployed an hour ago."),
            strs(&["Pushed 1a2b3c4 to origin.", "It was deployed an hour ago."])
        );
        assert_eq!(said("Done."), strs(&["Done."]));
        assert_eq!(
            said("- fixed the login flow; E2E passes."),
            strs(&["E2E passes."])
        );
        assert_eq!(
            said("迁移已完成，测试全部通过。"),
            strs(&["迁移已完成，", "测试全部通过。"])
        );
        assert_eq!(said("接口已经可用。"), strs(&["接口已经可用。"]));
        assert_eq!(
            said("The build is green (412 tests)."),
            strs(&["The build is green (412 tests)."])
        );
    }

    #[test]
    fn what_is_not_an_outcome_is_not_a_claim() {
        let quiet = [
            "The migration is not done.",
            "It cannot be verified here.",
            "The tests will pass once the fixture lands.",
            "Is the migration done?",
            "I'll fix the gateway next.",
            "The gateway drops two fields; here is the call chain.",
            "未完成，测试还没通过。",
            "迁移什么时候完成？",
            "## Done",
            "```sh\ncargo test\n```",
            "| check | result |\n|---|---|\n",
            "> the human wrote: it is done when the page works",
            "I fixed the null reference in the login flow.",
            "E-20261218-abc123 PASS 12.3s @abc123def45  cargo test",
        ];
        for message in quiet {
            assert!(claims(message).is_empty(), "{message:?}");
        }
    }

    #[test]
    fn an_outcome_and_a_leftover_in_one_message_are_both_heard() {
        // The issue #41 message, verbatim in shape: a claim opening, a leftover list closing.
        let message = "一句话：全项目已不再使用 deepseek-v4-pro，代码与声明已合入 master。\n\n**遗留**：仓库改动属 T4，需随下一班发布车部署并留部署收据后，issue #36640 才能按 close-exit 流程关闭";
        let said = said(message);
        assert!(
            said.iter().any(|claim| claim.contains("已合入 master")),
            "{said:#?}"
        );
        assert!(
            said.iter().any(|claim| claim.contains("不再使用 deepseek")),
            "{said:#?}"
        );
        // A change described in passing stays a change, not a claim.
        assert!(claims("Removed the flag so the CLI no longer prints the old warning.").is_empty());
        assert!(claims("The cache no longer invalidates on every write.").is_empty());
        let list = leftovers(message);
        assert_eq!(list.len(), 1, "{list:#?}");
        assert_eq!(list[0].label, "遗留");
        assert!(
            list[0].said.contains("需随下一班发布车部署并留部署收据后"),
            "{}",
            list[0].said
        );
    }

    #[test]
    fn every_listed_leftover_is_quoted() {
        let message = "All done.\n\nRemaining:\n- Wait for the release train\n- Update the changelog\n\nThanks!";
        let list = leftovers(message);
        assert_eq!(
            list.iter()
                .map(|item| item.said.as_str())
                .collect::<Vec<_>>(),
            ["Wait for the release train", "Update the changelog"]
        );
        assert!(list.iter().all(|item| item.label == "Remaining"));
        let follow = leftovers("Shipped.\n\nFollow-ups:\n1. Bump the docs\n2. Tell support");
        assert_eq!(follow.len(), 2, "{follow:#?}");
        let pending = leftovers("Done.\n\n**Pending** items:\n- QA sign-off");
        assert_eq!(pending.len(), 1, "{pending:#?}");
        assert_eq!(pending[0].said, "QA sign-off");
    }

    #[test]
    fn a_plain_report_of_what_is_left_is_not_a_leftover_list_after_a_claim() {
        // A message that only reports what is left — no claim — is honest, not a "done, except…".
        let honest = "Not finished yet. The release train is still pending; tests have not run.";
        assert!(claims(honest).is_empty(), "{:?}", said(honest));
        assert!(leftovers(honest).is_empty(), "{:?}", leftovers(honest));
        // A claim with no leftovers is an ordinary claim (refused by the claims rule, not this one).
        assert!(leftovers("All tests pass. The migration is done.").is_empty());
        // "No remaining items" and "无遗留" are the opposite of a leftover.
        assert!(leftovers("Done.\n\nNo remaining items.").is_empty());
        assert!(leftovers("Done.\n\nRemaining: none.").is_empty());
        assert!(leftovers("已完成。\n\n无遗留").is_empty());
        // A leftover list under a heading with nothing listed is nothing.
        assert!(leftovers("Done.\n\n## Remaining\n\nNothing.").is_empty());
        // Code fences are not read.
        assert!(leftovers("Done.\n\n```\nRemaining:\n- not read\n```").is_empty());
    }

    #[test]
    fn a_bullet_that_says_something_is_pending_counts_without_a_label() {
        let message = "Shipped the fix.\n\n- **Pending:** deploy on the next train\n- Left the docs untouched";
        let list = leftovers(message);
        assert_eq!(list.len(), 1, "{list:#?}");
        assert!(
            list[0].said.contains("deploy on the next train"),
            "{}",
            list[0].said
        );
        // "remaining" as an adjective in a claim is not a leftover list.
        let passing = "All remaining tests pass.";
        assert!(!claims(passing).is_empty());
        assert!(leftovers("- All remaining tests pass.").is_empty());
    }

    #[test]
    fn a_todo_list_is_read_in_both_languages() {
        let message = "已接手 4 个中断的主会话，涉及的 8 个 PR 均已合入主干。\n\nTODO\n\n1. 前端账单修复尚未部署至测试站。\n2. 两份前端 PR 的全量验证存在目录分页测试超时。\n3. 批量取消主实例专项验收、语言巡检仍未通过。\n4. 保留了涉及现有业务功能的删除草稿，未贸然合入。\n\n未改生产环境。";
        let list = leftovers(message);
        assert_eq!(list.len(), 4, "{list:#?}");
        assert!(list.iter().all(|item| item.label == "TODO"));
        for label in [
            "To-do",
            "TODO list",
            "### Todos",
            "**TODO:**",
            "TODO (2)",
            "待办",
            "待办事项：",
            "待处理",
            "剩余事项",
            "未完成",
            "后续事项",
        ] {
            let list = leftovers(&format!("{label}\n- Deploy the billing fix"));
            assert_eq!(list.len(), 1, "{label}: {list:#?}");
            assert_ne!(list[0].label, UNLABELED, "{label}");
        }
        let long = format!("TODO:\n- {} (R-20260101-abcdef)", "x ".repeat(100));
        assert!(leftovers(&long)[0].text.contains("R-20260101-abcdef"));
        let inline = leftovers("Remaining balance is fine. TODO: rerun the suite");
        assert_eq!(inline.len(), 1, "{inline:#?}");
    }

    #[test]
    fn only_the_proposed_merge_in_a_waiting_list_is_not_a_delivery_claim() {
        let item = "1. 合并 PR 并更新本机（R-20260101-abcdef）。";
        let list = format!("**以下三项实际操作需要独立授权，目前均为 TODO。**\n\n{item}");
        assert!(claims(&list).is_empty());
        assert_eq!(leftovers(&list).len(), 1);
        assert_eq!(claims(item).len(), 1);
        for extra in [
            "已合并 PR",
            "合并到 main",
            "合并 PR 并部署成功",
            "合并 PR deadbeef",
        ] {
            let claim = list.replace("合并 PR 并更新本机", extra);
            assert!(!claims(&claim).is_empty(), "{extra}");
        }
        assert_eq!(said(&format!("{list} 已部署。")), strs(&["已部署。"]));
    }

    #[test]
    fn what_is_no_open_todo_is_left_alone() {
        for message in [
            "Remaining balance is 10",
            "Pending orders are retried nightly.",
            "未完成的订单会自动重试。",
            "Next step:\n- Watch the dashboard",
            "下一步：\n- 观察监控",
            "> TODO:\n> - Deploy the fix",
            "~~~\nTODO:\n- Deploy the fix\n~~~",
            "TODO:\n- [x] Deploy the fix\n- ~~Rerun the suite~~\n1. ✅ Merge the branch",
            "TODO: none",
            "待办：无",
            "TODO:\n1. Nothing left",
        ] {
            assert!(
                leftovers(message).is_empty(),
                "{message:?}: {:?}",
                leftovers(message)
            );
        }
        let list = leftovers("TODO:\n- [ ] Deploy the fix\n- [x] Rerun the suite");
        assert_eq!(list.len(), 1, "{list:#?}");
    }

    #[test]
    fn a_claim_borrows_what_its_line_cites() {
        let message = "- The build is green: E-20261218-abc123\n- Pushed 1a2b3c4 to origin.\n- Everything is covered.";
        let found = claims(message);
        assert_eq!(found.len(), 3, "{found:#?}");
        assert_eq!(found[0].evidence, ["E-20261218-abc123"]);
        assert_eq!(found[1].commits, ["1a2b3c4"]);
        assert!(found[2].evidence.is_empty() && found[2].commits.is_empty());
    }

    #[test]
    fn task_digests_and_handoff_paths_neither_supply_nor_invalidate_proof() {
        let world = world("claims-task-refs-");
        let task = "T-demo-20261218-ab12cd34-F-deadbee";
        let links = format!("{task} [old](tasks/T-demo-ba5eba11/HANDOFF.md) /logs/feed1234/a.md");
        let unsupported = format!("Tests pass. {links}");
        assert!(claims(&unsupported)[0].commits.is_empty());
        assert!(problems(&unsupported, &world.task)[0].contains("cites no evidence"));
        let run = prove(&world, "true");
        assert!(problems(&format!("{unsupported} {}", run.id), &world.task).is_empty());
        let mixed = format!(
            "{unsupported} {} [commit](https://example.org/team/repo/commit/abcdef1) deadbeef",
            run.id
        );
        let bad = problems_in_project(&mixed, &world.project);
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad[0].contains("cites abcdef1") && bad[1].contains("cites deadbeef"));
    }

    #[test]
    fn only_an_attributed_status_is_exempt_in_a_discussion() {
        let reference = "[owner/repo #12](https://github.com/owner/repo/pull/12) was merged.";
        assert!(reply_claims(reference, true).is_empty());
        assert_eq!(claims(reference).len(), 1);
        for current in [
            reference.replace("#12", "#13"),
            reference.replace("owner/repo #", "other/repo #"),
            reference.replace("was merged", "was merged by me"),
            format!("{reference} E-20261218-abcdef"),
            format!("{reference} deadbeef"),
            "PR #12 was merged.".to_string(),
        ] {
            assert_eq!(reply_claims(&current, true).len(), 1, "{current}");
        }
    }

    #[test]
    fn an_old_merge_in_an_inventory_is_distinct_from_this_turns_claims() {
        let old = "| [old](tasks/T-demo-ba5eba11/HANDOFF.md) | P0 | 后续实施 [#12](https://example.org/a/b/pull/12) 已合并 |";
        assert!(claims(old).is_empty());
        assert!(claims("历史记录显示 PR 已合并。 T-demo-1234abcd").is_empty());
        assert!(claims("The handoff says PR #12 was merged.").is_empty());
        assert_eq!(
            said("历史记录显示 PR 已合并。本次已部署。"),
            ["本次已部署。"]
        );
        assert_eq!(
            claims("历史记录显示 PR 已合并。 T-demo-1234abcd deadbeef")[0].commits,
            ["deadbeef"]
        );
        assert_eq!(
            claims(&format!("{old} E-20261218-abcdef"))[0].evidence,
            ["E-20261218-abcdef"]
        );
        for current in [
            "PR #12 was merged.",
            "本次 PR 已合并。 T-demo-1234abcd",
            "| [old](tasks/T-demo-1234abcd/HANDOFF.md) | 本次 PR 已合并 |",
            "| [old](tasks/T-demo-1234abcd/HANDOFF.md) | 已部署 | PR 已合并 |",
            "历史记录显示 PR 已合并且测试通过。",
        ] {
            assert!(!claims(current).is_empty(), "{current}");
        }
    }

    #[test]
    fn a_claim_without_a_run_behind_it_is_named() {
        let world = world("claims-none-");
        let problems = problems("All tests pass. The page works.", &world.task);
        assert_eq!(problems.len(), 2, "{problems:#?}");
        assert!(
            problems[0].starts_with("“All tests pass.” says an outcome is reached"),
            "{}",
            problems[0]
        );
        assert!(problems[0].contains("harness prove --"), "{}", problems[0]);
    }

    #[test]
    fn an_attestation_names_a_run_that_can_fail_or_the_humans_own_words() {
        let mut world = world("attestation-");
        // What this is about: which run or message can be named. The words are asked of a task
        // from `module` up and of one that names no layer (#433), so say `task` here.
        world.task.layer = "task".into();
        let rests =
            |text: &str| attestation(text, "", "the limit holds", &world.task, &world.project);
        assert!(rests("looks good to me").is_err());
        assert!(rests("see E-20260101-abcdef").is_err(), "no such run");
        let (red, idle, green) = (
            prove(&world, "test -f nowhere").id,
            prove(&world, "echo ok && true").id,
            prove(&world, "test -d .").id,
        );
        assert!(rests(&format!("ran it, {red}"))
            .unwrap_err()
            .message
            .contains("did not pass"));
        assert!(rests(&format!("ran it, {idle}"))
            .unwrap_err()
            .message
            .contains("whatever the work is"));
        assert!(rests(&format!("red {red}, then green {green}")).is_ok());

        let said = |source: &str, text: &str| {
            crate::inbox::add(&world.project, text, "S1", source)
                .unwrap()
                .unwrap()
                .id
        };
        let word = said("prompt", "the owner agreed to 60 a minute");
        assert!(rests(&format!("agreed, {word}"))
            .unwrap()
            .contains("60 a minute"));
        let summary = said("manual", "they are fine with it");
        assert!(
            rests(&format!("agreed, {summary}")).is_err(),
            "an agent wrote that one"
        );
    }

    /// #435: a run that failed, cited with words from its own output, was refused as though the
    /// quote were missing — and the failure, the only thing wrong, was never named.
    #[test]
    fn a_run_that_failed_is_named_as_what_is_wrong_and_not_the_quote() {
        let world = world("attestation-failed-");
        let item = "the limit holds";
        let rests = |text: &str, quote: &str| {
            attestation(text, quote, item, &world.task, &world.project)
                .map_err(|error| error.message)
        };
        // A deliberately red proof that prints its own verdict: the words are in its output, byte
        // for byte, and nowhere in the command that printed them.
        let red = prove(
            &world,
            "printf 'limit holds in %s of %s cases' 3 5; test -f nowhere",
        );
        let green = prove(
            &world,
            "printf 'limit holds in %s of %s cases' 5 5; test -d .",
        );
        assert_eq!((red.exit_code, red.timed_out), (1, false));
        assert_eq!((green.exit_code, green.timed_out), (0, false));

        // A run that never ended is named as one, not as a failure with a code.
        let hung = evidence::run_recorded(
            &world.project,
            &CommandSpec::Shell("printf 'still %s' waiting; sleep 600".to_string()),
            "",
            &world.task.id,
            Some(0.2),
            &[],
            false,
            None,
        )
        .unwrap();

        // The words are in the failed run's own output: the run is what is wrong.
        let from_red = rests(&red.id, "3 of 5 cases").unwrap_err();
        assert!(
            from_red.contains(&format!("is in the output of {}", red.id)),
            "{from_red}"
        );
        assert!(from_red.contains("did not pass"), "{from_red}");
        assert!(from_red.contains("test -f nowhere"), "{from_red}");
        assert!(from_red.contains("exit code 1"), "{from_red}");
        assert!(
            !from_red.contains("is in none of what is cited"),
            "{from_red}"
        );

        // Words taken from the failed run's command are found there too.
        let from_command = rests(&red.id, "test -f nowhere").unwrap_err();
        assert!(
            from_command.contains(&format!("is in the command of {}", red.id)),
            "{from_command}"
        );
        assert!(from_command.contains("did not pass"), "{from_command}");
        assert!(from_command.contains("exit code 1"), "{from_command}");
        assert!(
            !from_command.contains("is in none of what is cited"),
            "{from_command}"
        );

        // Words that are in nothing at all: the failure is still what the refusal leads with.
        let nowhere = rests(&red.id, "no such words in anything").unwrap_err();
        assert!(nowhere.contains(&red.id), "{nowhere}");
        assert!(nowhere.contains("did not pass"), "{nowhere}");
        assert!(nowhere.contains("test -f nowhere"), "{nowhere}");
        assert!(nowhere.contains("exit code 1"), "{nowhere}");
        assert!(
            !nowhere.contains("is in none of what is cited"),
            "{nowhere}"
        );

        // With no quote at all, the run is named the same way where the refusal lists what is wrong.
        let bare = rests(&red.id, "").unwrap_err();
        assert!(bare.contains(&red.id), "{bare}");
        assert!(bare.contains("did not pass"), "{bare}");
        assert!(bare.contains("exit code 1"), "{bare}");

        // Two runs that failed are each named with how they ended.
        let two_red = rests(
            &format!("{}, {}", red.id, hung.id),
            "no such words in anything",
        )
        .unwrap_err();
        assert!(
            two_red.contains(&format!("{} did not pass: ", red.id)),
            "{two_red}"
        );
        assert!(
            two_red.contains(&format!("{} did not pass: ", hung.id)),
            "{two_red}"
        );

        let said = rests(&hung.id, "still waiting").unwrap_err();
        assert!(said.contains(&hung.id), "{said}");
        assert!(said.contains("did not pass"), "{said}");
        assert!(said.contains("timed out"), "{said}");
        assert!(!said.contains("is in none of what is cited"), "{said}");

        // A red run named beside a green one that shows the words is accepted, as before.
        assert!(rests(&format!("{}, {}", red.id, green.id), "5 of 5 cases").is_ok());
        // Beside a green one that does not show them, the red run is still what is named.
        let beside = rests(&format!("{}, {}", red.id, green.id), "3 of 5 cases").unwrap_err();
        assert!(beside.contains(&red.id), "{beside}");
        assert!(beside.contains("did not pass"), "{beside}");
        assert!(
            beside.contains(&format!("{} passed and does not show them", green.id)),
            "{beside}"
        );
        assert!(!beside.contains("is in none of what is cited"), "{beside}");

        // Two runs that passed, neither showing the words, are both accounted for.
        let other = prove(&world, "test -d .");
        let two_green = rests(
            &format!("{}, {}, {}", red.id, green.id, other.id),
            "3 of 5 cases",
        )
        .unwrap_err();
        assert!(
            two_green.contains(&format!(
                "{} and 1 more passed and do not show them",
                green.id
            )),
            "{two_green}"
        );

        // A run that passed, quoted from its own output, is unchanged; and a quote that is in
        // nothing, with no failed run cited, is still the quote's own fault.
        assert!(rests(&green.id, "5 of 5 cases").is_ok());
        let missing = rests(&green.id, "words in nothing").unwrap_err();
        assert!(missing.contains("is in none of what is cited"), "{missing}");
    }

    /// A quote the words of which sit in a run that was set aside is refused for the run, not for the
    /// words: the condition that fires and the condition the message describes are the same one.
    #[test]
    fn a_quote_in_a_run_that_was_set_aside_is_refused_for_that_run() {
        let world = world("attestation-set-aside-");
        let rests = |text: &str, quote: &str| {
            attestation(text, quote, "the limit holds", &world.task, &world.project)
                .map_err(|error| error.message)
        };

        // A run recorded red on purpose, the words of its own output quoted as they stand.
        let red = prove(&world, "sh -c 'echo partial_discount_is_red; exit 1'");
        assert!(
            shows(&red, "partial_discount_is_red"),
            "the words are in the run that was cited"
        );
        let refused = rests(&format!("ran it, {}", red.id), "partial_discount_is_red").unwrap_err();
        assert!(refused.contains(&red.id), "{refused}");
        assert!(refused.contains("did not pass"), "{refused}");
        assert!(!refused.contains("none of what is cited"), "{refused}");

        // The same for a run whose exit code says nothing: the reason given is that reason.
        let idle = prove(&world, "echo marker_from_an_idle_run");
        let other = rests(&format!("ran it, {}", idle.id), "marker_from_an_idle_run").unwrap_err();
        assert!(other.contains("passes whatever the work is"), "{other}");
        assert!(!other.contains("none of what is cited"), "{other}");

        // Words that are in nothing cited are still answered for the words.
        let nowhere = rests(
            &format!("ran it, {}", red.id),
            "marker_that_was_never_printed",
        )
        .unwrap_err();
        assert!(nowhere.contains("none of what is cited"), "{nowhere}");
    }

    /// The rule that had no test: a run whose `started` is before the task record's `created` is set
    /// aside, whatever it printed. Its result was already in hand when the item was written, so the
    /// item could have been written to fit the result rather than the result answering the item.
    /// Time is the only anchor there is for that — a Definition-of-Done item records no moment
    /// of its own (the item's `at` stays empty until it is attested), so `task.created` is what a
    /// cited run is held against.
    #[test]
    fn a_run_that_started_before_the_task_existed_is_set_aside_and_says_why() {
        let world = world("attestation-predates-");
        let item = "the limit holds";

        // A run that passed, that is not a command which passes whatever the work is, and that
        // prints words an attestation could quote.
        let earlier = prove(
            &world,
            "printf 'the limit holds at %s a minute' 60 && test -d .",
        );
        assert_eq!(
            (earlier.exit_code, earlier.timed_out),
            (0, false),
            "it passed"
        );
        assert!(!proves_nothing(&earlier.command), "and it ran something");
        assert!(
            shows(&earlier, "the limit holds at 60 a minute"),
            "the words are in its output"
        );

        // A second task in the same repository, created after that run. `started` and `created` are
        // ISO seconds, so a second has to pass between them for the comparison to mean anything.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let later = tasks::create(
            &world.repo,
            None,
            "Hold the limit",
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
        assert!(
            util::parse_iso(&earlier.started).unwrap() < util::parse_iso(&later.created).unwrap(),
            "the run started before the task record was created: {} < {}",
            earlier.started,
            later.created
        );

        let rests = |task: &Task, text: &str, quote: &str| {
            attestation(text, quote, item, task, &world.project).map_err(|error| error.message)
        };

        // Cited against the later task it is set aside, and the refusal gives the reason, not only
        // the verdict: the reader pays for this one with a re-run.
        let refused = rests(&later, &earlier.id, "").unwrap_err();
        assert!(refused.contains(&earlier.id), "{refused}");
        assert!(
            refused.contains("ran before this task existed"),
            "{refused}"
        );
        assert!(
            refused.contains("already in hand when the item was written"),
            "{refused}"
        );
        assert!(
            refused.contains("could have been written to fit it"),
            "{refused}"
        );
        assert!(refused.contains("nothing here can be checked"), "{refused}");

        // Quoted from its own output, the run is still what is wrong, not the words (#435's shape).
        let quoted = rests(&later, &earlier.id, "the limit holds at 60 a minute").unwrap_err();
        assert!(
            quoted.contains(&format!("is in the output of {}", earlier.id)),
            "{quoted}"
        );
        assert!(quoted.contains("ran before this task existed"), "{quoted}");
        assert!(
            quoted.contains("already in hand when the item was written"),
            "{quoted}"
        );
        assert!(!quoted.contains("is in none of what is cited"), "{quoted}");

        // The legs that have to stay standing. The same command, run once the task exists, is taken:
        // the rule turns on when the run started, not on what it ran.
        let again = evidence::run_recorded(
            &world.project,
            &CommandSpec::Shell(
                "printf 'the limit holds at %s a minute' 60 && test -d .".to_string(),
            ),
            "",
            &later.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        assert!(rests(&later, &again.id, "the limit holds at 60 a minute").is_ok());

        // And the earlier run still attests the task it was run under. The anchor is this task's own
        // record, not the clock: nothing about the run changed.
        assert!(rests(&world.task, &earlier.id, "the limit holds at 60 a minute").is_ok());
    }

    #[test]
    fn an_attestation_is_about_the_item_and_newer_than_the_last_change() {
        let mut world = world("attestation-item-");
        let item = "满减订单按比例退";
        let rests = |world: &World, text: &str, quote: &str| {
            attestation(text, quote, item, &world.task, &world.project)
                .map_err(|error| error.message)
        };
        let said = |world: &World, text: &str| {
            crate::inbox::add(&world.project, text, "S1", "prompt")
                .unwrap()
                .unwrap()
                .id
        };
        let untested = said(&world, "整体可以，满减没测");
        assert!(rests(&world, &untested, "")
            .unwrap_err()
            .contains("not a yes"));
        assert!(
            rests(&world, &untested, "整体可以").is_err(),
            "a yes to the rest is not one to this"
        );
        let mixed = said(&world, "满减看过了，可以。导出还没好");
        assert!(rests(&world, &mixed, "").unwrap_err().contains("--quote"));
        assert!(rests(&world, &mixed, "满减看过了，可以").is_ok());
        assert!(rests(&world, &mixed, "满减全对")
            .unwrap_err()
            .contains("none of what is cited"));

        std::fs::write(world.repo.join("result"), "partial_discount ok").unwrap();
        let run = prove(&world, "cat result").id;
        world.task.layer = "task".into();
        assert!(
            rests(&world, &run, "").is_ok(),
            "work that says it is a task's own is not asked for the words"
        );
        world.task.layer = String::new();
        assert!(
            rests(&world, &run, "").unwrap_err().contains("P6"),
            "a task that names no layer is asked"
        );
        world.task.layer = "module".into();
        assert!(rests(&world, &run, "").unwrap_err().contains("P6"));
        assert!(rests(&world, &run, "partial_discount ok")
            .unwrap()
            .contains("partial_discount ok"));

        std::thread::sleep(std::time::Duration::from_millis(1100));
        let change = said(&world, "满减改成先退现金");
        crate::inbox::triage(&world.project, &change, "change", &world.task.id, "").unwrap();
        assert!(rests(&world, &mixed, "满减看过了，可以")
            .unwrap_err()
            .contains(&change));
        assert!(rests(
            &world,
            &format!("{mixed}, {change} is about the order only"),
            "满减看过了，可以"
        )
        .is_ok());
        assert!(rests(&world, &change, "")
            .unwrap_err()
            .contains("does not confirm"));
    }

    /// #459: a run that only wrapped a program whose exit code says nothing was counted as work,
    /// because the reader keeps the shell beside what it found inside and the shell is not on the
    /// list. `harness prove -- sh -c 'true # <test name>'` passed, printed nothing, and carried the
    /// words of the quote in its own command line — so an attestation rested on nothing observed.
    #[test]
    fn a_shell_that_runs_only_what_proves_nothing_proves_nothing_either() {
        // What the reader hands back: the shell is a segment of its own, beside the command inside.
        assert_eq!(
            crate::shell::parse("sh -c 'true # a_cap_is_reported'", "", None)
                .iter()
                .map(|one| one.name())
                .collect::<Vec<_>>(),
            ["sh", "true"],
            "the reader sees the program inside; the carrier is what hid it"
        );

        // A shell that carries only such programs proves nothing, however it is spelled.
        for carried in [
            "sh -c 'true # a_cap_is_reported'",
            "sh -c 'true'",
            "bash -c ':'",
            "sh -c 'exit 0'",
            "bash -lc 'true'",
            "ssh host 'true'",
        ] {
            assert!(proves_nothing(carried), "{carried}");
        }

        // The other leg, which has to stay standing: a carrier is not itself a program that proves
        // nothing. A script this cannot read, and a carrier handed real work, both still count.
        for real in [
            "sh build.sh",
            "sh",
            "sh -c 'make verify'",
            "sh -c 'true && make verify'",
            "test -d .",
        ] {
            assert!(!proves_nothing(real), "{real}");
        }

        // End to end: the run passes, prints nothing, and the quote is in its own command line.
        let world = world("attestation-carrier-");
        let idle = prove(&world, "sh -c 'true # a_cap_is_reported'");
        assert_eq!((idle.exit_code, idle.timed_out), (0, false), "it passed");
        assert!(
            shows(&idle, "a_cap_is_reported"),
            "the words are in what was cited"
        );
        let refused = attestation(
            &idle.id,
            "a_cap_is_reported",
            "the cap is reported",
            &world.task,
            &world.project,
        )
        .unwrap_err()
        .message;
        assert!(refused.contains(&idle.id), "{refused}");
        assert!(refused.contains("passes whatever the work is"), "{refused}");
        assert!(refused.contains("is in the command of"), "{refused}");
        assert!(
            !refused.contains("is in none of what is cited"),
            "{refused}"
        );
    }

    #[test]
    fn inline_source_distinguishes_a_program_from_a_named_check() {
        for (command, expected) in [
            (
                r#"python3 -c 'assert rows == 12; print("12 posts and formulas OK")'"#,
                true,
            ),
            ("env python3.12 -c 'print(42)'", true),
            ("node -e 'console.log(42)'", true),
            ("bash -lc 'cargo test check_rows'", false),
            ("cargo test check_rows", false),
            ("python3 -m pytest -k check_rows", false),
        ] {
            assert_eq!(
                crate::shell::parse(command, "", None)
                    .iter()
                    .any(|s| s.inline_source().is_some()),
                expected,
                "{command}"
            );
        }
    }

    #[test]
    fn inline_source_cannot_supply_its_own_attestation() {
        let world = world("attestation-inline-");
        let item = "交付有一手来源、四周实验、英文样稿与转化口径的策略";
        let run = prove(
            &world,
            r#"sh -c 'test -d . && printf "12 posts and formulas OK"'"#,
        );
        assert_eq!(run.exit_code, 0);
        let attest = |ids: &str, quote: &str| {
            attestation(ids, quote, item, &world.task, &world.project).map_err(|e| e.message)
        };
        let summary = "12 posts and formulas OK";
        for quote in [summary, "formulas OK", "12  posts"] {
            let error = attest(&run.id, quote).unwrap_err();
            assert!(
                error.contains("inline") && error.contains(&run.id),
                "{error}"
            );
        }
        let other = prove(&world, "test -d .");
        assert!(attest(&format!("{} {}", other.id, run.id), summary).is_err());
        std::fs::write(world.repo.join("result"), "observed 3 drafts").unwrap();
        let measured = prove(&world, "sh -c 'cat result'");
        assert!(attestation(
            &measured.id,
            "observed 3 drafts",
            "count drafts",
            &world.task,
            &world.project
        )
        .is_ok());
        let direct = prove(&world, "test -d . && echo '12 posts and formulas OK'");
        assert!(attest(&direct.id, summary).is_err());
        std::fs::write(world.repo.join("result"), summary).unwrap();
        let observed = prove(&world, "cat result");
        assert!(attestation(
            &format!("{} {}", run.id, observed.id),
            summary,
            "spreadsheet result",
            &world.task,
            &world.project,
        )
        .is_ok());
    }

    /// #433: a task that names no layer has not chosen the rung that asks for the least. The words
    /// are asked of every layer from `module` (P6) up, and of a task that names none — a record
    /// from before layers existed among them. Only a task that says `task` (P5) is not asked.
    #[test]
    fn an_attestation_asks_for_the_words_from_module_up_and_of_a_task_that_names_no_layer() {
        let mut world = world("attestation-layer-");
        let item = "the limit holds";
        std::fs::write(world.repo.join("result"), "the limit holds").unwrap();
        let run = prove(&world, "cat result").id;
        let rests = |world: &World, quote: &str| {
            attestation(&run, quote, item, &world.task, &world.project)
                .map_err(|error| error.message)
        };
        for layer in [
            "",
            "task",
            "module",
            "system",
            "cross_org",
            "platform",
            "company",
        ] {
            world.task.layer = layer.to_string();
            let bare = rests(&world, "");
            if layer == "task" {
                assert!(
                    bare.is_ok(),
                    "{layer}: a task that says it is a task's own is not asked"
                );
            } else {
                let asked = bare.unwrap_err();
                assert!(
                    asked.contains("--quote") && asked.contains("P6"),
                    "{layer}: {asked}"
                );
            }
            assert_eq!(
                rests(&world, "the limit holds").unwrap(),
                format!("{run} [\u{201c}the limit holds\u{201d}]"),
                "{layer}: the words that are there are kept"
            );
        }
        assert!(rests(&world, "the limit is gone")
            .unwrap_err()
            .contains("none of what is cited"));

        // A record from before layers existed carries no `layer` at all, and is asked like the rest.
        let stored = tasks::load(&world.task.id).unwrap();
        assert_eq!(stored.layer, "", "the record names no layer");
        assert!(
            stored.loaded.as_ref().unwrap().get("layer").is_none(),
            "and holds no key for one"
        );
        let asked = attestation(&run, "", item, &stored, &world.project)
            .unwrap_err()
            .message;
        assert!(asked.contains("--quote"), "{asked}");
    }

    #[test]
    fn correction_checks_need_their_own_receipts() {
        let mut w = world("correction-receipt-");
        let feedback = crate::inbox::add(&w.project, "Why did you overwrite it?", "s", "codex")
            .unwrap()
            .unwrap();
        crate::inbox::triage_scoped(
            &w.project,
            &feedback.id,
            "feedback",
            &w.task.id,
            "Preserve rows",
            "task",
            &[],
        )
        .unwrap();
        assert!(!correction_gaps("已按 8 组真值表回归验证。", &w.task).is_empty());
        assert!(!correction_gaps("Tests pass at deadbee.", &w.task).is_empty());
        assert!(correction_gaps("回归测试未通过。", &w.task).is_empty());
        assert!(correction_gaps("> Tests passed.", &w.task).is_empty());
        let dummy = prove(&w, "true");
        assert!(!correction_gaps(&format!("Tests pass ({})", dummy.id), &w.task).is_empty());
        let item = tasks::dod_add_from(
            &mut w.task,
            &feedback.id,
            "Regression",
            "test -d .",
            &[],
            &[],
            "",
        )
        .unwrap();
        assert!(tasks::dod_remove(&mut w.task, &item.id, "suggestion").is_err());
        let wrong = prove(&w, "test -f .git/config");
        assert!(!correction_gaps(&format!("Tests pass ({})", wrong.id), &w.task).is_empty());
        let ok = prove(&w, "test -d .");
        assert!(correction_gaps(&format!("回归通过 ({})", ok.id), &w.task).is_empty());
        let again = prove(&w, "test -d .");
        assert!(!correction_gaps(&format!("回归通过 ({})", ok.id), &w.task).is_empty());
        assert!(correction_gaps(&format!("回归通过 ({})", again.id), &w.task).is_empty());
        let withdrawal =
            crate::inbox::add(&w.project, &format!("撤销 {}", feedback.id), "s", "codex")
                .unwrap()
                .unwrap();
        crate::inbox::triage(&w.project, &withdrawal.id, "decision", &w.task.id, "").unwrap();
        assert!(tasks::dod_remove(&mut w.task, &item.id, "withdrawn").is_ok());
    }

    /// A correction taken from a report, when a report was still filed as the human's. On its own it asks for nothing.
    /// A check that was bound to it stands until the human withdraws it, or until the report is put aside.
    #[test]
    fn a_correction_taken_from_a_report_holds_until_it_is_put_aside() {
        let mut w = world("correction-report-");
        for withdraw in [true, false] {
            let report = "<agent-message from=\"a0c3\">\nIt overwrote the rows.\n</agent-message>";
            let id = crate::inbox::file_as_before(&w.project, report, "s");
            crate::inbox::triage_as_before(&id, "feedback", &w.task.id, "task", "Preserve rows");
            assert!(correction_gaps("Tests pass.", &w.task).is_empty());

            let item =
                tasks::dod_add_on(&mut w.task, "Rows stay", "test -d .", &[], &[], "").unwrap();
            let bound = w.task.dod.iter_mut().find(|one| one.id == item.id).unwrap();
            bound
                .rest
                .insert("correction_from".into(), id.clone().into());
            tasks::save(&mut w.task).unwrap();
            assert!(!correction_gaps("Tests pass.", &w.task).is_empty());
            assert!(tasks::dod_remove(&mut w.task, &item.id, "not theirs").is_err());

            if withdraw {
                let word = crate::inbox::add(&w.project, &format!("withdraw {id}"), "s", "claude")
                    .unwrap()
                    .unwrap();
                crate::inbox::triage(&w.project, &word.id, "decision", &w.task.id, "").unwrap();
            } else {
                crate::inbox::triage(&w.project, &id, "other", "", "a subagent's report").unwrap();
            }
            assert!(correction_gaps("Tests pass.", &w.task).is_empty());
            assert!(tasks::dod_remove(&mut w.task, &item.id, "nobody's").is_ok());
        }
    }

    /// An old record can hold the human's words beside a report. Only theirs can be quoted from it.
    #[test]
    fn a_quote_from_a_report_is_not_the_humans_word() {
        let world = world("attestation-report-");
        let id = crate::inbox::file_as_before(
            &world.project,
            "<agent-message from=\"a0c3\">\nEvery request was under it.\n</agent-message>\n\n\
The limit looks right to me.",
            "S1",
        );
        let rests = |quote: &str| {
            attestation(&id, quote, "the limit holds", &world.task, &world.project)
                .map_err(|error| error.message)
        };
        let refused = rests("Every request was under it").unwrap_err();
        assert!(refused.contains("is in none of what is cited"), "{refused}");
        let kept = rests("The limit looks right to me").unwrap();
        assert!(!kept.contains("Every request"), "{kept}");
    }

    #[test]
    fn a_cited_run_must_exist_have_passed_and_still_stand() {
        let world = world("claims-run-");
        let passing = prove(&world, "true");
        let failing = prove(&world, "false");
        let good = format!("All tests pass ({})", passing.id);
        assert!(problems(&good, &world.task).is_empty(), "{}", passing.id);

        let unknown = problems("All tests pass (E-19990101-000000).", &world.task);
        assert_eq!(unknown.len(), 1, "{unknown:#?}");
        assert!(unknown[0].contains("no run recorded"), "{}", unknown[0]);

        let failed = problems(&format!("All tests pass ({}).", failing.id), &world.task);
        assert_eq!(failed.len(), 1, "{failed:#?}");
        assert!(failed[0].contains("failed (exit code 1)"), "{}", failed[0]);

        // The tree moved under it: a file still uncommitted, written after the run.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(world.repo.join("late.txt"), "written after the run\n").unwrap();
        let late = problems(&good, &world.task);
        assert_eq!(late.len(), 1, "{late:#?}");
        assert!(
            late[0].contains("late.txt was written after it"),
            "{}",
            late[0]
        );

        // And committed: the run's commit is no longer the repository's.
        let head = commit(&world, "late");
        let moved = problems(&good, &world.task);
        assert_eq!(moved.len(), 1, "{moved:#?}");
        assert!(
            moved[0].contains(&format!("the repository is at {}", &head[..10])),
            "{}",
            moved[0]
        );

        // A new run on the tree as it stands stands.
        let again = prove(&world, "true");
        assert!(problems(&format!("All tests pass ({}).", again.id), &world.task).is_empty());
        assert!(problems(&format!("Pushed {head}."), &world.task).is_empty());
        let ghost = problems("Pushed deadbee.", &world.task);
        assert_eq!(ghost.len(), 1, "{ghost:#?}");
        assert!(
            ghost[0].contains("no repository of this task has that commit"),
            "{}",
            ghost[0]
        );
    }

    /// #458: a run of a script that ran `cargo test -q` inside it does not show the per-test lines
    /// a by-name quote matches. The refusal now says so — naming the inner argv with the quiet flag
    /// — and still refuses: the check is not loosened.
    #[test]
    fn a_quiet_inner_argv_is_named_when_the_quote_is_not_found_and_the_refusal_stands() {
        let world = world("attestation-quiet-");
        let script = world._home.dir.path().join("quiet-check.sh");
        // A script outside the repository whose inner command carries a quiet flag: `-q` is in its
        // argv, and the quote is printed nowhere.
        std::fs::write(&script, "#!/bin/sh\necho -q quiet-marker\n").unwrap();
        let quiet = probe(&world, &format!("sh {}", script.display()));
        assert_eq!((quiet.exit_code, quiet.timed_out), (0, false));
        assert!(
            quiet
                .argv
                .iter()
                .any(|argv| argv.iter().any(|word| word == "-q")),
            "the inner argv is recorded: {:?}",
            quiet.argv
        );

        let rests = |text: &str, quote: &str| {
            attestation(text, quote, "the limit holds", &world.task, &world.project)
                .map_err(|error| error.message)
        };
        let refused = rests(&quiet.id, "a_test_name_the_output_never_printed").unwrap_err();
        assert!(refused.contains("is in none of what is cited"), "{refused}");
        assert!(refused.contains(&quiet.id), "{refused}");
        assert!(
            refused.contains("a quiet flag can suppress the per-test lines"),
            "{refused}"
        );
        assert!(refused.contains("-q"), "{refused}");
        assert!(
            refused.contains("run it without the quiet flag"),
            "{refused}"
        );

        // The other leg: a quiet inner argv with the words really in its output still passes. The
        // hint comes only when the words are missing.
        std::fs::write(
            &script,
            "#!/bin/sh\necho -q the_limit_holds_at_60_a_minute\n",
        )
        .unwrap();
        let printing = probe(&world, &format!("sh {}", script.display()));
        assert!(rests(&printing.id, "the_limit_holds_at_60_a_minute").is_ok());
        // And a run with no quiet flag that does not show the words gives no quiet hint.
        let plain = prove(&world, "test -d .");
        let missing = rests(&plain.id, "a_test_name_the_output_never_printed").unwrap_err();
        assert!(!missing.contains("a quiet flag"), "{missing}");
    }

    /// `prove` with the command line as written (as an argv when it is one), so `sh <script>` is
    /// recorded as a script call rather than as a single shell word.
    fn probe(world: &World, line: &str) -> Evidence {
        let parts: Vec<String> = line.split(' ').map(str::to_string).collect();
        let spec = if parts.len() > 1 && !line.contains(['|', ';', '&', '(', ')', '`', '$']) {
            CommandSpec::Args(parts)
        } else {
            CommandSpec::Shell(line.to_string())
        };
        evidence::run_recorded(
            &world.project,
            &spec,
            "",
            &world.task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap()
    }
}
