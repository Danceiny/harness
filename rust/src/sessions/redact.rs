//! Takes what looks like a credential, or like a number that names a person, out of a text that goes to a
//! model or into a record.
//!
//! The kinds a task bundle is checked for ([`crate::sensitive`]), and those that only the words around them or
//! a rarer beginning give away. By shape, so it is a net and no proof: a password in the middle of a sentence
//! passes. It would rather take out too much, because what is lost here is only missing from a summary.
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::{paths, sensitive};

pub const REDACTED: &str = "[redacted]";

/// A shape, and what of a match goes: the value in brackets behind a name, or all of it where there is none, when
/// `when` finds it likely.
struct Shape {
    regex: Regex,
    when: fn(&str) -> bool,
}

impl Shape {
    /// What it finds in `text`. Behind the name of a secret may stand the next name, as in `secrets:` and under it
    /// `password: …`. That is no value, and the end of one is looked at once more.
    fn find(&self, text: &str) -> Vec<Range<usize>> {
        const NAME: usize = 64;
        let (mut found, mut from) = (Vec::new(), 0);
        while let Some(captures) = self.regex.captures_at(text, from) {
            let whole = captures.get(0).expect("the match").range();
            let part = captures.iter().skip(1).flatten().next();
            let part = part.map_or(whole.clone(), |part| part.range());
            from = whole.end;
            if part.start > whole.start {
                let tail = part.start.max(part.end.saturating_sub(NAME));
                from = (tail..part.end)
                    .find(|at| text.is_char_boundary(*at))
                    .unwrap_or(part.end);
            }
            let value = &text[part.clone()];
            let lines = text[whole.start..part.start].contains('\n');
            if (self.when)(value) && !NEXT[usize::from(lines)].is_match(value) {
                found.push(part);
            }
        }
        found
    }
}

fn always(_: &str) -> bool {
    true
}

fn with_digit(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_digit())
}

/// What follows a name such as `token`: a type or a count is not a key.
fn a_value(text: &str) -> bool {
    text.len() >= 8 && a_short_value(text)
}

fn a_short_value(text: &str) -> bool {
    with_digit(text) && !text.chars().all(|c| c.is_ascii_digit())
}

/// The check digit every payment card carries.
fn card(text: &str) -> bool {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(10)).collect();
    let doubled = |(at, digit): (usize, &u32)| match digit * (1 + at as u32 % 2) {
        two if two > 9 => two - 9,
        one => one,
    };
    digits.iter().rev().enumerate().map(doubled).sum::<u32>() % 10 == 0
}

/// Words that name a secret, whatever stands behind them.
const NAMES: &str = r"(?:pass(?:word|wd|phrase|code)s?|pwd|secrets?|_pass|>)";
/// Words that name a key, or as often a count or a kind of keys.
const KEYS: &str =
    r"(?:token|(?:api|access|secret|private)[ _-]?key(?:[ _-]?id)?|credentials?|cookies?)";
const CHINESE: &str = "(?:密码|口令|密钥)";
/// From the name to the value: `password=`, `"password": `, `**Password:** `.
const THEN: &str = r#"["'`*_\\^]*\s*[:=：]{1,2}>?[*_\s]*"#;
/// From the name of a setting to its value where each has a word of its own, before it: `name: DB_PASSWORD`, on the
/// next line `value: …`; `"Key":"…","Value":"…"`.
const SETTING: [&str; 2] = [
    r#"(?:name|key)\\?["']?\s*[:=]\s*\\?["']?[\w.-]*"#,
    r#"\\?["']?\s*,?\s*\\?["']?\w*value\\?["']?\s*[:=]\s*"#,
];
/// The same as elements: `<password>…</password>`, `<key>API_KEY</key><string>…</string>`.
const ELEMENT: [&str; 2] = [
    r"<(?:key>)?[\w.:-]*",
    r"(?:</key>\s*<string)?>([^<>\n]{4,})</",
];
/// The next name with its sign, where a value could stand: on the next line one like `JWT_SECRET=` too. Not one in the
/// middle of a word, since a key may end in `=`.
static NEXT: LazyLock<[Regex; 2]> = LazyLock::new(|| {
    ["", r"(?:[\w.-]*[_.-])?"].map(|before| {
        let name = format!(r"(?i)^\W*{before}(?:{NAMES}|{KEYS}|pass)");
        with_edges(&format!(r#"{name}["'`*_\\]*[:=：]{{1,2}}>?$"#))
    })
});
/// One character of a string that stands in a string itself, `<in>` in a shape: the inner one's quotes have a backslash
/// before them, and one that is part of it has three.
const INNER: &str = r#"(?:\\\\\\?.|\\[^"\\\n]|[^"\\\n])"#;
/// A value in quotes, to the end of the line where nothing closes them.
const QUOTED: &str = r#"\\"(<in>{4,})|"((?:\\.|[^"\\\n]){4,})|\$?'((?:\\.|[^'\\\n]){4,})|`([^`\n]{4,})|“([^”\n]{4,})"#;
/// One without: up to a blank, and not the punctuation of the sentence it closes.
const BARE: &str = r#"([^\s"'`“，。；、）][^\s，。；、）]{2,}[^\s，。；、）"'`,;.)\]}>*|])"#;
/// What stands behind an option of a command, with its quotes left where they are. In `"…"` and `$'…'` a quote may stand
/// with a backslash, though a password may also end in one, and for a prompt of Windows a browser writes `^"…^\^"…^"`.
const ARGUMENT: &str = r#"(?:\\"(<in>+)\\"|[$^]?"((?:\\\^?.|[^"\\\n])+)"|"([^"\n]+)"|\$'((?:\\.|[^'\\\n])+)'|'([^'\n]+)'|([^\s"']+))"#;
/// The same where it is a cookie and not the name of a file.
const COOKIE: &str = r#"(?:\\"(<in>*=<in>*)\\"|[$^]?"((?:\\\^?.|[^"\\\n])*=(?:\\\^?.|[^"\\\n])*)"|"([^"\n]*=[^"\n]*)"|\$'((?:\\.|[^'\\\n])*=(?:\\.|[^'\\\n])*)'|'([^'\n]*=[^'\n]*)'|([^\s"']*=[^\s"']*))"#;
/// `curl` and what comes before one of its options: more of them, on several lines, and quoted text with anything in
/// it. What a browser copies looks like this.
const CURL: &str = r#"<|curl|>(?:[\\^]\n|"[^"]*"|"(?:\\(?s:.)|[^"\\])*"|\$'(?:\\.|[^'\\])*'|'[^']*'|[^\n|;&"'])*?\s"#;
/// The same where Chinese may follow without a blank.
const ASCII: &str = r#"([!-~]{3,}[!-~&&[^"'`,;.)\]}>*|]])"#;

/// `<|` and `|>`: the edge of a word in ASCII, so that Chinese right beside a key does not hide it. `<in>`: [`INNER`].
fn with_edges(pattern: &str) -> Regex {
    let edge = r"(?-u:\b)";
    let pattern = pattern.replace("<|", edge).replace("|>", edge);
    Regex::new(&pattern.replace("<in>", INNER)).expect("a shape")
}

static SHAPES: LazyLock<Vec<Shape>> = LazyLock::new(|| {
    let shape = |pattern: &str, when: fn(&str) -> bool| Shape {
        regex: with_edges(pattern),
        when,
    };
    vec![
        // The whole of a private key, or what there is of one cut short. Something hidden may lie in its last line,
        // behind `END`.
        shape(
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----.*?(?:-----\s?END[^\n]{0,80}?-----|\z)",
            always,
        ),
        // Whoever has the address of a chat bot can speak through it.
        shape(
            r"(?:/open-apis/bot/v2/hook/|/cgi-bin/webhook/send\?key=|/robot/send\?access_token=|hooks\.slack\.com/[a-z]+/|/api/webhooks/)([A-Za-z0-9_/-]{16,})",
            always,
        ),
        // Rarer keys that say whose they are by how they start; then those of the clouds.
        shape(
            r"<|(?:rk_|pk_live_|github_pat_|glpat-|xapp-|npm_|pypi-|hf_|dop_v1_|shp(?:at|ss|ca)_|SG\.|lin_api_|figd_|ATATT|ya29\.|AGE-SECRET-KEY-)[A-Za-z0-9_.=-]{11,}[A-Za-z0-9_=-]",
            with_digit,
        ),
        shape(
            r"<|(?:LTAI[0-9A-Za-z]{12,}|AKID[0-9A-Za-z]{16,}|AKLT[0-9A-Za-z_-]{16,})",
            with_digit,
        ),
        shape(
            r"(?i)<|(?:bearer|basic)\s+([A-Za-z0-9._~+/=-]{11,}[A-Za-z0-9_~+/=-])",
            |text| with_digit(text) || text.ends_with('='),
        ),
        // All of a request's cookies: in quotes, on a line of their own, and wherever else they stand.
        shape(
            &[
                r#"(?i)\$'(?:set-)?cookies?\s*:\s*((?:\\.|[^'\\\n])*=(?:\\.|[^'\\\n])*)"#,
                r#"'(?:set-)?cookies?\s*:\s*([^'\n]*=[^'\n]*)"#,
                r#"\\"(?:set-)?cookies?\s*:\s*(<in>*=<in>*)"#,
                r#""(?:set-)?cookies?\s*:\s*((?:\\\^?.|[^"\\\n])*=(?:\\\^?.|[^"\\\n])*)"#,
                r#"(?m:^)[<>\s]*(?:set-)?cookies?\s*:\s*([^\s"'=]+=[^\n]*)"#,
                r#"<|cookies?["']?\s*:\s*["']?([^\s"'=]+=(?:[^\n"']|"[^"\n]*"(?:\s*[:,;}\]]|(?m:$)))*)"#,
            ]
            .join("|"),
            always,
        ),
        shape(&format!(r"{CURL}(?:-b|--cookie)(?:=|\s*){COOKIE}"), always),
        shape(&format!("(?i){NAMES}{THEN}(?:{QUOTED}|{BARE})"), always),
        shape(
            &format!("(?i)<|pass|>{THEN}(?:{QUOTED}|{BARE})"),
            a_short_value,
        ),
        shape(
            &format!("(?i)(?:{KEYS}|<|[as]k|>){THEN}(?:{QUOTED}|{BARE})"),
            a_value,
        ),
        // Where the name of a setting is a value itself, and as elements.
        shape(
            &format!("(?i){}{NAMES}{}(?:{QUOTED}|{BARE})", SETTING[0], SETTING[1]),
            always,
        ),
        shape(
            &format!("(?i){}{KEYS}{}(?:{QUOTED}|{BARE})", SETTING[0], SETTING[1]),
            a_value,
        ),
        shape(
            &format!("(?i){}{NAMES}{}", ELEMENT[0], ELEMENT[1]),
            always,
        ),
        shape(
            &format!("(?i){}{KEYS}{}", ELEMENT[0], ELEMENT[1]),
            a_value,
        ),
        // A line of `.netrc`.
        shape(
            &format!(r"(?i)<|login\s+\S+\s+password\s+{BARE}"),
            with_digit,
        ),
        // The same said in a sentence.
        shape(
            &format!(r#"(?i){NAMES}["'`*_]*\s+(?:is|was)\s+(?:{QUOTED}|{BARE})"#),
            with_digit,
        ),
        shape(
            &format!(r#"(?i){KEYS}["'`*_]*\s+(?:is|was)\s+(?:{QUOTED}|{BARE})"#),
            a_value,
        ),
        shape(
            &format!(
                r"(?i)--(?:password|passwd|secret|token|api-?key|access-?key)(?:=|\s+)(?:{QUOTED}|{BARE})"
            ),
            always,
        ),
        // curl -u user:password
        shape(
            &format!(
                r#"{CURL}(?:-u|--user)(?:=|\s*)(?:\$'[^:'\n]+:((?:\\.|[^'\\\n])+)|'[^:'\n]+:([^'\n]+)|\\"[^:"\n]+:(<in>+)|[$^]?"[^:"\n]+:((?:\\\^?.|[^"\\\n])+)|[^\s:"']+:{ARGUMENT})"#
            ),
            always,
        ),
        // Programs that take a password behind a single letter.
        shape(
            &format!(
                r"<|(?:mysql(?:dump|admin)?|>[^\n|;&]*?\s-p|sshpass\s+-p\s*|redis-cli|>[^\n|;&]*?\s-a\s+){ARGUMENT}"
            ),
            always,
        ),
        shape(
            &format!(
                r#"{CHINESE}["'`*_]*\s*(?:(?:是|为|改成|改为|设成|设为)\s*[:=：]?|[:=：])[*_\s]*(?:{QUOTED}|{ASCII})"#
            ),
            always,
        ),
        shape(&format!(r"{CHINESE}\s+{ASCII}"), with_digit),
        // Many keys are 32 hexadecimal digits. Forty are a commit, and those are all over these texts.
        shape(r"<|[0-9A-Fa-f]{32,}|>", |text| {
            text.len() != 40 && with_digit(text)
        }),
    ]
});

/// The password in `https://user:password@host`, and who somebody is where a number of theirs or a payment card is not
/// enough: `somebody@host`.
fn in_addresses(text: &str) -> Vec<Range<usize>> {
    static MAIL: LazyLock<Regex> =
        LazyLock::new(|| with_edges(r"<|[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+"));
    // A port is no password: a path that holds an @ may follow it, or the rest of a sentence without blanks, or of
    // JSON. And a password may stand behind it. What stands in front of a port is a machine: this one, a name with a
    // dot, or for a browser any name. In front of a password it is a person or a program.
    let port = |before: &str, host: &str, text: &str| {
        let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
        let closes = |c: char| matches!(c, '/' | '"' | '\'' | '`' | '\\') || !c.is_ascii();
        let web = ["http", "https", "ws", "wss"];
        let machine = host == "localhost"
            || host.contains('.')
            || web.iter().any(|scheme| before.ends_with(scheme));
        machine && (2..=5).contains(&(text.len() - rest.len())) && rest.starts_with(closes)
    };
    let (mut found, mut start) = (Vec::new(), 0);
    for word in text.split_inclusive(char::is_whitespace) {
        // It may hold an @ and a slash itself.
        let last = word.rfind('@').unwrap_or(0);
        let password = word[..last].match_indices("://").find_map(|(at, _)| {
            let user = at + 3;
            let colon = user + word[user..last].find(['/', ':', '@'])?;
            let password = colon + 1..last;
            let is_one = word[colon..].starts_with(':') && !password.is_empty();
            let port = port(&word[..at], &word[user..colon], &word[password.clone()]);
            (is_one && !port).then_some(password)
        });
        found.extend(password.map(|span| start + span.start..start + span.end));
        start += word.len();
    }
    let ends: Vec<usize> = found.iter().map(|password| password.end).collect();
    let mails = MAIL.find_iter(text).filter(|mail| {
        let at = mail.start() + mail.as_str().find('@').unwrap_or(0);
        // The end of a password and its host are nobody, and whom git speaks to is nobody either.
        ends.binary_search(&at).is_err() && !mail.as_str().starts_with("git@")
    });
    found.extend(mails.map(|mail| mail.range()));
    found
}

/// The numbers of people in mainland China in groups, as they are read out: of an identity card, and of a phone. A
/// count before a number may look like the first of its groups, so one that begins inside another is found too.
fn people(text: &str) -> Vec<Range<usize>> {
    static NUMBERS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        [
            r"<|[1-9][0-9]{5}[ -]?(?:19|20)[0-9]{2}[ -]?(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[ -]?[0-9]{3}[0-9Xx]|>",
            r"(?:(?:\+|<|)86[ -]?|<|)1[3-9][0-9](?:[ -]?[0-9]{4}[ -]?[0-9]{4}|[ -]?[0-9]{3}[ -]?[0-9]{5}|[0-9][ -]?[0-9]{3}[ -]?[0-9]{4})|>",
        ]
        .map(with_edges)
    });
    let mut found = Vec::new();
    for number in NUMBERS.iter() {
        let mut from = 0;
        while let Some(one) = number.find_at(text, from) {
            found.push(one.range());
            // Its first character is one of ASCII.
            from = one.start() + 1;
        }
    }
    found
}

/// The numbers of payment cards: 13 to 19 digits, in one or in groups of four and more with a rest, the last of which
/// checks the others. Any that lie together are tried: an expiry behind the number, or a count before it, is no part
/// of it.
fn cards(text: &str) -> Vec<Range<usize>> {
    static NUMBERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?-u:\b)[0-9]+(?:[ -][0-9]+)*(?-u:\b)").expect("numbers in a row")
    });
    static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new("[0-9]+").expect("one of them"));
    let mut found: Vec<Range<usize>> = Vec::new();
    for row in NUMBERS.find_iter(text) {
        let groups: Vec<Range<usize>> = GROUP
            .find_iter(row.as_str())
            .map(|group| row.start() + group.start()..row.start() + group.end())
            .collect();
        for (at, first) in groups.iter().enumerate() {
            let mut digits = 0;
            for last in &groups[at..] {
                digits += last.len();
                if (13..=19).contains(&digits) && card(&text[first.start..last.end]) {
                    match found.last_mut() {
                        Some(before) if before.end > first.start => {
                            before.end = before.end.max(last.end)
                        }
                        _ => found.push(first.start..last.end),
                    }
                }
                if digits > 19 || last.len() < 4 {
                    break;
                }
            }
        }
    }
    found
}

/// What a table holds beside the name of a secret, or under it.
fn in_tables(text: &str) -> Vec<Range<usize>> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        let names = NAMES.replace("|>", r"(?-u:\b)");
        let keys = r"(?-u:\b)(?:pass|(?:api|access|secret|private)[ _-]?key)(?-u:\b)";
        let whole = format!(r"(?i)^[^|]{{0,30}}(?:{names}|{keys}|{CHINESE})\W{{0,3}}$");
        Regex::new(&whole).expect("the names of secrets")
    });
    let mut found = Vec::new();
    let mut under: Vec<usize> = Vec::new();
    let mut start = 0;
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let mut cells: Vec<Range<usize>> = Vec::new();
        for cell in line.split('|') {
            cells.push(start..start + cell.len());
            start += cell.len() + 1;
        }
        // As many bars as there are cells, less one.
        start -= 1;
        let named: Vec<bool> = cells
            .iter()
            .map(|cell| NAMED.is_match(text[cell.clone()].trim()))
            .collect();
        let ruled =
            |line: &&str| line.contains("--") && line.trim().chars().all(|c| "|:- \t".contains(c));
        if cells.len() < 2 {
            under.clear();
        } else if lines.peek().is_some_and(ruled) {
            under = (0..cells.len()).filter(|at| named[*at]).collect();
            continue;
        }
        for (at, cell) in cells.iter().enumerate() {
            let beside = at > 0 && named[at - 1];
            if cells.len() > 1 && (beside || under.contains(&at)) {
                let markup = |c: char| c.is_whitespace() || "*_`".contains(c);
                let held = &text[cell.clone()];
                let from = cell.start + held.len() - held.trim_start_matches(markup).len();
                let held = held.trim_matches(markup);
                if held.len() > 3 && held.contains(char::is_alphanumeric) {
                    found.push(from..from + held.len());
                }
            }
        }
    }
    found
}

/// How often a text is looked at before all of a word with a secret in it goes, before all goes from the first one on,
/// and before nothing of it is left. What people write needs four looks at most, what somebody makes up for it any
/// number.
const LOOKS: [usize; 3] = [16, 32, 48];

/// Whether this was taken out before: a title is looked at when it is written down and when it is shown.
fn done(part: &str) -> bool {
    part.starts_with(REDACTED.trim_end_matches(']'))
}

/// Characters that show nothing.
const UNSEEN: &str =
    r"[\p{Cc}--[\t\n\r]]|[\p{Default_Ignorable_Code_Point}\u{2800}\u{fff9}-\u{fffb}]";
static NOTHING: LazyLock<Regex> = LazyLock::new(|| Regex::new(UNSEEN).expect("what shows nothing"));
/// What nobody sees: these, and what a text tells a terminal, such as a colour, also where that is written down
/// (`\033[33m`).
static HIDDEN: LazyLock<Regex> = LazyLock::new(|| {
    let told =
        r"(?:\x1b\[|\u{9b})[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b\n]*(?:\x07|\x1b\\)|\x1b[ -/]*[0-~]";
    let written = r"(?:\^\[|\\(?:e|x1[bB]|033|u001[bB]|u\{1[bB]\}))?\[[0-9;:]{0,40}[mK]";
    Regex::new(&format!("{told}|{written}|{UNSEEN}")).expect("what nobody sees")
});

/// What reads as a character of ASCII: the blanks and hyphens that web pages put between the groups of a number, and the
/// wide digits and letters of Chinese text. Not a tab, which stands between the numbers of a table.
static LIKE_ASCII: LazyLock<Regex> = LazyLock::new(|| {
    let blanks = r"[\p{Zs}--[ ]]";
    let hyphens = r"[\u{2010}-\u{2013}\u{2212}\u{fe63}\u{ff0d}]";
    let wide = r"[\u{ff10}-\u{ff19}\u{ff21}-\u{ff3a}\u{ff41}-\u{ff5a}]";
    Regex::new(&format!("{blanks}|{hyphens}|{wide}")).expect("what reads as ASCII")
});

fn in_ascii(like: char) -> char {
    match like {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(like as u32 - 0xfee0).unwrap_or(like),
        like if like.is_whitespace() => ' ',
        _ => '-',
    }
}

/// Something else to read where a text says one thing.
type Instead = (Range<usize>, String);

/// A text as the shapes look at it: a mark where something was taken out, and something else where that is easier to
/// search.
#[derive(Default)]
struct View {
    text: String,
    /// The pieces it is made of: where each begins in it, what it stands for, and whether it is that very text.
    pieces: Vec<(usize, Range<usize>, bool)>,
}

impl View {
    /// `whole` without what is `out`.
    fn of(whole: &str, out: &[Range<usize>], instead: &[Instead]) -> View {
        let out = out.iter().map(|span| (span, REDACTED));
        let instead = instead.iter().map(|(span, text)| (span, text.as_str()));
        let mut parts: Vec<(&Range<usize>, &str)> = out.chain(instead).collect();
        parts.sort_by_key(|(span, _)| (span.start, std::cmp::Reverse(span.end)));
        let (mut view, mut at) = (View::default(), 0);
        for (span, text) in parts {
            // Of two that overlap, the later stands for the rest.
            if span.end > at {
                let start = span.start.max(at);
                view.add(&whole[at..start], at..start, true);
                view.add(text, start..span.end, false);
                at = span.end;
            }
        }
        view.add(&whole[at..], at..whole.len(), true);
        view
    }

    fn add(&mut self, text: &str, of: Range<usize>, same: bool) {
        if !text.is_empty() {
            self.pieces.push((self.text.len(), of, same));
            self.text.push_str(text);
        }
    }

    /// What a stretch of it, which is not empty, stands for.
    fn origin(&self, span: Range<usize>) -> Range<usize> {
        let piece = |at: usize| {
            let after = self.pieces.partition_point(|(start, ..)| *start <= at);
            &self.pieces[after - 1]
        };
        let (from, of, same) = piece(span.start);
        let start = of.start + if *same { span.start - from } else { 0 };
        let (from, of, same) = piece(span.end - 1);
        let end = if *same {
            of.start + span.end - from
        } else {
            of.end
        };
        start..end
    }
}

/// The same stretches in order, and one where some overlap.
fn apart(mut spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    spans.sort_by_key(|span| span.start);
    let mut apart: Vec<Range<usize>> = Vec::with_capacity(spans.len());
    for span in spans {
        match apart.last_mut() {
            Some(before) if span.start < before.end => before.end = before.end.max(span.end),
            _ => apart.push(span),
        }
    }
    apart
}

/// Every stretch that looks like a secret. All shapes look at the same text: what one of them takes may be a part of
/// what another finds whole, and without it the rest would stay.
fn secrets(text: &str) -> Vec<Range<usize>> {
    let (mut found, mut values) = (Vec::new(), Vec::new());
    for shape in SHAPES.iter() {
        let behind_a_name = shape.regex.captures_len() > 1;
        let kind = if behind_a_name {
            &mut values
        } else {
            &mut found
        };
        kind.extend(shape.find(text));
    }
    values.sort_by_key(|value: &Range<usize>| value.start);
    for run in sensitive::spans(text) {
        // `API_KEY=` and its value may be one run of letters and digits. The name stays, unless it looks like a secret
        // by itself, or has more digits than names have: another secret may stand in front of it.
        let first = values.partition_point(|value| value.start <= run.start);
        let value = values.get(first).map(|value| value.start);
        let value = value.filter(|at| *at < run.end).unwrap_or(run.start);
        let name = &text[run.start..value];
        if name.bytes().filter(u8::is_ascii_digit).count() > 3 {
            found.push(run);
            continue;
        }
        let names = sensitive::spans(name).into_iter();
        found.extend(names.map(|name| run.start + name.start..run.start + name.end));
        found.push(value..run.end);
    }
    found.extend(values);
    found.extend(in_addresses(text));
    found.extend(in_tables(text));
    found.extend(people(text));
    found.extend(cards(text));
    found.retain(|span| !span.is_empty() && !done(&text[span.clone()]));
    found
}

/// The words these stretches are in, from blank to blank.
fn words(text: &str, spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    for span in spans {
        let from = words.last().map_or(0, |word| word.end);
        if span.end > from {
            let blank = char::is_whitespace;
            let before = text[from..span.start.max(from)].trim_end_matches(|c| !blank(c));
            let behind = text[span.end..]
                .find(blank)
                .unwrap_or(text.len() - span.end);
            words.push(from + before.len()..span.end + behind);
        }
    }
    words
}

/// The text without the characters nobody sees. What Persian and emoji are written with stays there. Between two
/// characters of ASCII it has nothing to do, and goes too.
fn legible(text: &str) -> String {
    let joins =
        |c| matches!(c, '\u{34f}' | '\u{61c}' | '\u{200c}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}');
    let (mut left, mut joiners) = (String::with_capacity(text.len()), String::new());
    for c in text.chars().filter(|c| !super::invisible(*c)) {
        if joins(c) {
            joiners.push(c);
            continue;
        }
        if !(c.is_ascii() && left.ends_with(|before: char| before.is_ascii())) {
            left.push_str(&joiners);
        }
        joiners.clear();
        left.push(c);
    }
    left + &joiners
}

/// The text without what looks like a secret, and how many times something was taken out. This user's home
/// directory, which names them, becomes `~`.
pub fn redact(text: &str) -> (String, usize) {
    let places = |pattern: &Regex| -> Vec<Range<usize>> {
        let found = pattern.find_iter(text);
        found.map(|found| found.range()).collect()
    };
    // The home directory is no part of a secret, and would make a long one of `ROOT=` and a path under it.
    let home = paths::user_home().to_string_lossy().into_owned();
    let homes = text.match_indices(&home).filter(|_| home.len() > 1);
    let homes: Vec<Instead> = homes
        .map(|(at, home)| (at..at + home.len(), "~".to_string()))
        .collect();
    let likes = LIKE_ASCII.find_iter(text).map(|like| {
        let ascii = like.as_str().chars().map(in_ascii).collect();
        (like.range(), ascii)
    });
    let likes: Vec<Instead> = likes.collect();
    let between = likes
        .iter()
        .filter(|(_, ascii)| !ascii.contains(char::is_alphanumeric));
    let between: Vec<Instead> = between.cloned().collect();
    let (hidden, nothing) = (places(&HIDDEN), places(&NOTHING));
    // Something hidden may stand in the middle of a secret, or be all there is between one and the next word: it is
    // looked for as if there were nothing, and as if there were a blank. What a terminal takes for a part of what it is
    // told, a reader may take for the first letters of a word. And a wide letter may be one of a secret's, or stand
    // right beside it, where it would be no edge if it were read as ASCII. What one way does not show, another may.
    let mut ways: Vec<Vec<Instead>> = Vec::new();
    for (gaps, gap) in [(&hidden, ""), (&hidden, " "), (&nothing, "")] {
        for likes in [&[], &between[..], &likes[..]] {
            let gaps = gaps.iter().map(|span| (span.clone(), gap.to_string()));
            let as_it_stands = gaps.chain(homes.iter().cloned());
            let way = as_it_stands.chain(likes.iter().cloned()).collect();
            if !ways.contains(&way) {
                ways.push(way);
            }
        }
    }
    let mut out: Vec<Range<usize>> = Vec::new();
    for look in 1.. {
        let mut all = out.clone();
        for instead in &ways {
            let view = View::of(text, &out, instead);
            let secrets = secrets(&view.text).into_iter();
            all.extend(secrets.map(|span| view.origin(span)));
        }
        // Another may have stood right beside one of these, and shows only without it.
        all = apart(all);
        if all == out {
            break;
        }
        out = match LOOKS.partition_point(|looks| *looks <= look) {
            0 => all,
            1 => words(text, all),
            2 => vec![words(text, all)[0].start..text.len()],
            _ => vec![0..text.len()],
        };
    }

    // Of a colour nothing is left; other control characters are for whoever shows the text.
    let told = hidden
        .iter()
        .filter(|span| span.len() > 1 && text[(*span).clone()].starts_with(['\u{1b}', '\u{9b}']));
    let told: Vec<Instead> = told.map(|span| (span.clone(), String::new())).collect();
    let left = legible(&View::of(text, &out, &told).text);
    // At the end, because something hidden may stand in it.
    let left = if home.len() > 1 {
        left.replace(&home, "~")
    } else {
        left
    };
    (left, out.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testutil, util};

    #[test]
    fn what_looks_like_a_secret_goes_and_the_words_around_it_stay() {
        // Put together here, so that no scanner takes this file for a leak.
        let key = [
            "Zx9", "Qw3", "Lm7", "Rt5", "Yp2", "Vb8", "Nc4", "Kd6", "Hs1", "Gf0",
        ]
        .concat();
        for (before, secret, after) in [
            ("use ", format!("sk-ant-{key}"), " for it"),
            ("push with ", format!("ghp_{key}"), ""),
            ("or with ", format!("github_pat_{key}"), "."),
            ("the bot is ", format!("xoxb-{key}"), "."),
            ("id ", format!("AKIA{}", "ABCDEFGH12345678"), " here"),
            ("id ", format!("LTAI{}", "5tAbCdEf12345678"), " here"),
            ("a jwt ", format!("eyJ{key}.{key}.{key}"), " ends"),
            ("Authorization: Bearer ", key.clone(), "\nnext"),
            ("export DB_PASSWORD=", "hunter2".to_string(), " && run"),
            ("{\"password\": \"", "hunter2".to_string(), "\"}"),
            ("mysql --password ", "hunter2".to_string(), " -h db"),
            ("登录密码是 ", "hunter2".to_string(), " 试试"),
            ("密码：", "hunter2".to_string(), "，再试"),
            ("密码是：", "hunter2".to_string(), "。"),
            ("密码为:", "hunter2".to_string(), "试试"),
            // All of it, whatever it holds.
            ("password: \"", "hunter 2, and more".to_string(), "\" is it"),
            ("password=", "p@ss,w0rd;x".to_string(), ", then"),
            ("{\\\"password\\\": \\\"", "hunter2".to_string(), "\\\"}"),
            (
                "\"secret\": \"",
                "it\\\"s in".to_string(),
                "\", \"next\": 1",
            ),
            ("pwd='", "never closed again".to_string(), "\nnext line"),
            ("**Password:** ", "hunter2".to_string(), " for it"),
            ("- `password`: `", "hunter2".to_string(), "`."),
            ("DB_PASS=", "correcthorse".to_string(), " run"),
            ("pass: ", "hunter2".to_string(), ""),
            ("curl -s -u ada:", "hunter2".to_string(), " https://x"),
            ("Cookie: ", "sid=abc; theme=dark".to_string(), "\nAccept: x"),
            // There may be JSON in one of them.
            (
                "GET / HTTP/1.1\n> Cookie: ",
                "g={\"i\":0}; sid=hunter2".to_string(),
                "\n> Accept: x",
            ),
            (
                "curl 'https://x' -H 'Cookie: ",
                "g={\"i\":0}; sid=hunter2".to_string(),
                "' -v",
            ),
            (
                "curl \"https://x\" -H \"cookie: ",
                "g={\\\"i\\\":0}; sid=hunter2".to_string(),
                "\" -v",
            ),
            (
                "< Set-Cookie: ",
                "g={\"i\":0}; sid=hunter2".to_string(),
                "\n< Server: x",
            ),
            (
                "14:02 cookie: ",
                "g={\"i\":\"a\"}; n=\"b\"; sid=\"hunter2\"".to_string(),
                "\n14:03",
            ),
            (
                "{\\\"h\\\":\\\"cookie: ",
                "g={\\\\\\\"i\\\\\\\":0}; sid=hunter2".to_string(),
                "\\\",\\\"note\\\":\\\"read this\\\"} and that",
            ),
            (
                "https://open.feishu.cn/open-apis/bot/v2/hook/",
                "0a1b2c3d-0a1b-2c3d-4e5f-0a1b2c3d4e5f".to_string(),
                " says it",
            ),
            (
                "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=",
                "0a1b2c3d-0a1b-2c3d-4e5f-0a1b2c3d4e5f".to_string(),
                "",
            ),
            // In a table: beside the name, and under it.
            ("| Password | `", "hunter two".to_string(), "` |"),
            (
                "| who | 密码 | role |\n|---|:--|---|\n| ada | ",
                "correcthorse".to_string(),
                " | admin |\n\n| 密码长度 | 12 |",
            ),
            ("API_KEY=", "a1b2c3d4e5".to_string(), ""),
            ("GITHUB_TOKEN=", format!("ghp_{key}"), " gh pr list"),
            ("postgres://app:", "p@ss/w0rd".to_string(), "@db:5432/x"),
            // One line, attribute or element says what it is, and the next holds it.
            (
                "- name: DB_PASSWORD\n  value: ",
                "hunter2".to_string(),
                "\n- name: PORT\n  value: 80801",
            ),
            (
                "{\"name\":\"DB_PASSWORD\",\"value\":\"",
                "hunter 2".to_string(),
                "\"},{\"name\":\"PORT\",\"value\":\"80801\"}",
            ),
            (
                "{\\\"Key\\\":\\\"JWT_SECRET\\\",\\\"Value\\\":\\\"",
                "hunter2".to_string(),
                "\\\"}",
            ),
            (
                "{\"name\":\"Cookie\",\"value\":\"",
                "sid=hunter2".to_string(),
                "\"}",
            ),
            (
                "name = \"API_TOKEN\"\n  value = \"",
                "a1b2c3d4e5".to_string(),
                "\"\n",
            ),
            (
                "<add key=\"DbPassword\" value=\"",
                "hunter 2".to_string(),
                "\" />",
            ),
            (
                "<username>ada</username><password>",
                "hunter 2".to_string(),
                "</password>",
            ),
            (
                "<key>API_KEY</key>\n  <string>",
                "a1b2c3d4e5".to_string(),
                "</string>",
            ),
            (
                "machine x login ada password ",
                "hunter2".to_string(),
                "\nmachine y",
            ),
            (
                "AWS Secret Access Key [None]: ",
                ["wJalrXUtnFEMI", "K7MDENG", "bPxRfiCYEXAMPLEKEY"].join("/"),
                "\nDefault region",
            ),
            // One that begins like a port.
            ("postgres://ada.l:", "7'kP2xQ9".to_string(), "@db:5432/x"),
            ("https://ada:", "7'kP2xQ9".to_string(), "@git.example.com/x"),
            ("postgres://app:", "7'kP2xQ9".to_string(), "@db:5432/x"),
            ("postgres://app:", "7/kP2xQ9+w=".to_string(), "@db:5432/x"),
            ("postgres://app:", "/kP2xQ9+w=".to_string(), "@db:5432/x"),
            ("redis://:", "7密kP2xQ9".to_string(), "@cache:6379/0"),
            // The name and the host say what it was for.
            (
                "postgres://app:",
                "p@ss.word1".to_string(),
                "@db.example.com/x",
            ),
            (
                "redis://:",
                "hunter2".to_string(),
                "@cache.example.com:6379/0",
            ),
            ("JWT_SECRET=", key.clone(), "\nDEBUG=true"),
            ("deploy --api-key=", key.clone(), " --region eu"),
            ("GET /v1/items?access_token=", key.clone(), " HTTP/1.1"),
            ("https://hooks.slack.com/services/", key.clone(), " says it"),
            ("the value ", format!("{key}{key}"), " leaked"),
            (
                "hash ",
                "0123456789abcdef0123456789abcdef".to_string(),
                " leaked",
            ),
            ("write to ", "ada.l@example.com".to_string(), " today"),
            ("call ", "13800138000".to_string(), " now"),
            ("号码", "13800138000".to_string(), "，请回电"),
            ("id ", "11010519491231002X".to_string(), " now"),
            ("pay with ", "4111 1111 1111 1111".to_string(), " now"),
            ("pay with ", "4111 1111 1111 1111".to_string(), " 12/28 123"),
            ("2 of them, ", "4111-1111-1111-1111".to_string(), " 12 28"),
            ("call ", "138 0013 8000".to_string(), " now"),
            ("call ", "+86 138-0013-8000".to_string(), "."),
            ("电话", "138 00138000".to_string(), "，请回电"),
            ("id ", "110105 19491231 002X".to_string(), " now"),
            ("API key: ", "a1b2c3d4e5".to_string(), " there"),
            ("Access Key ID: ", "a1b2c3d4e5".to_string(), ""),
            ("Secret key = `", "a1b2c3d4e5".to_string(), "`"),
            ("AK：id00, SK：", "a1b2c3d4e5".to_string(), "，再试"),
            ("the password is ", "hunter2".to_string(), ", try it"),
            ("the api key is \"", "a1b2c3d4e5".to_string(), "\"."),
            ("mysql -uroot -p", "hunter2".to_string(), " shop"),
            ("mysqldump -p'", "hunter 2".to_string(), "' shop"),
            ("curl -u ada:", "hunter2".to_string(), " https://x"),
            (
                "6222 0212 3456 7890 ",
                "4111 1111 1111 1111".to_string(),
                "",
            ),
            ("redis-cli -h db -a ", "correcthorse".to_string(), " ping"),
            ("sshpass -p '", "hunter 2".to_string(), "' ssh db"),
            (
                "curl -b '",
                "sid=abc; theme=dark".to_string(),
                "' https://x",
            ),
            ("curl https://x --cookie \"", "sid=abc".to_string(), "\""),
            (
                "curl 'https://x/y?a=1&b=2' \\\n  -H 'accept: */*' \\\n  -b '",
                "sid=abc; theme=dark".to_string(),
                "' \\\n  --data-raw '{}'",
            ),
            (
                "curl \"https://x/y?a=1&b=2\" -u ada:",
                "hunter2".to_string(),
                " -v",
            ),
            (
                "curl \"https://x\" -b \"",
                "g={\\\"i\\\":0}; sid=hunter2".to_string(),
                "\" -v",
            ),
            (
                "curl -u \"ada:",
                "hun\\\"ter2-more".to_string(),
                "\" https://x",
            ),
            ("curl -u $\"ada:", "hunter2".to_string(), "\" https://x"),
            // In a string that stands in a string itself, where more than a quote may have a backslash before it.
            (
                "{\"cmd\":\"curl https://x -H \\\"Cookie: ",
                r"lang=en\u0026tz=8; sid=hunter2".to_string(),
                "\\\"\"}",
            ),
            (
                "ssh box \"curl -H \\\"Cookie: ",
                r"theme=\$THEME; sid=hunter2".to_string(),
                "\\\" https://x\" and then",
            ),
            (
                "ssh box \"curl -b \\\"",
                "sid=hunter2; theme=dark".to_string(),
                "\\\" https://x\"",
            ),
            (
                "ssh box \"curl -u \\\"ada:",
                "hunter 2, more".to_string(),
                "\\\" https://x\"",
            ),
            (
                "ssh db \"mysql -uroot -p\\\"",
                "hunter 2".to_string(),
                "\\\" shop\"",
            ),
            (
                "{\\\"password\\\":\\\"",
                r"hunter2\u0026x9".to_string(),
                "\\\",\\\"user\\\":\\\"ada\\\"}",
            ),
            (
                "{\\\"password\\\":\\\"",
                "hunter2\\\\\\\"x9".to_string(),
                "\\\"}",
            ),
            // One may end in a backslash.
            ("mysql -uroot -p\"", r"hunter2\".to_string(), "\" shop"),
            ("curl -b \"", r"sid=hunter2\".to_string(), "\" https://x"),
            // As a browser copies it for a prompt of Windows.
            (
                "curl ^\"https://x^\" ^\n  -H ^\"x: ^\\^\"y^\\^\"^\" ^\n  -b ^\"",
                "g=^\\^\"i^\\^\"; sid=hunter2^".to_string(),
                "\" ^\n  -v",
            ),
            (
                "curl ^\"https://x^\" ^\n  -H ^\"cookie: ",
                "g=^\\^\"i^\\^\"; sid=hunter2^".to_string(),
                "\" ^\n  -v",
            ),
            (
                "--data-raw ^\"^{^\\^\"password^\\^\":",
                "^\\^\"hunter2^\\^\"^}^".to_string(),
                "\"",
            ),
            // As a browser copies it when there is a quote or a `!` in it.
            (
                "curl 'https://x' -b $'",
                r"sid=a\'b\u0021".to_string(),
                "' -v",
            ),
            (
                r"curl 'https://x' -H $'x: it\'s' -b '",
                "sid=hunter2".to_string(),
                "'",
            ),
            ("curl -u $'ada:", "hunter2".to_string(), "' https://x"),
            (
                "curl -u $'ada:",
                r"it\'s-hunter2".to_string(),
                "' https://x",
            ),
            ("curl -u 'ada:", "hunter 2, more".to_string(), "' https://x"),
            ("curl -u ada:'", "hunter 2, more".to_string(), "' https://x"),
            (
                "curl 'https://x' -H $'cookie: ",
                r"sid=abc; n=it\'s; auth=hunter2".to_string(),
                "' -v",
            ),
            ("DB_PASSWORD=$'", "hunter 2more".to_string(), "' run"),
            ("x --password $'", r"it\'s-hunter2".to_string(), "' -z"),
            ("mysql -uroot -p$'", "hunter 2".to_string(), "' shop"),
            (
                "",
                "-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----".to_string(),
                "\nafter",
            ),
        ] {
            let without = format!("{before}{REDACTED}{after}");
            assert_eq!(
                redact(&format!("{before}{secret}{after}")),
                (without.clone(), 1),
                "{before}…{after}"
            );
            assert_eq!(redact(&without), (without, 0), "once is enough");
        }
        // What stands behind one name may be the next, and an address before the one that holds a password.
        for (text, left) in [
            (
                "secrets:\n  password: hunter2\n  user: ada",
                "secrets:\n  password: [redacted]\n  user: ada",
            ),
            (
                "{\"secrets\": {\"password\": \"hunter2\"}}",
                "{\"secrets\": {\"password\": \"[redacted]\"}}",
            ),
            (
                "curl -c jar -b jar -b a=hunter2 -b 'b=hunter 3' https://x",
                "curl -c jar -b jar -b [redacted] -b '[redacted]' https://x",
            ),
            (
                "credentials:\n  token: a1b2c3d4e5",
                "credentials:\n  token: [redacted]",
            ),
            (
                "x --password hunter2|--password hunter3 -z",
                "x --password [redacted] [redacted] -z",
            ),
            (
                "password=hunter2.token: a1b2c3d4e5 now",
                "password=[redacted] [redacted] now",
            ),
            (
                "前端在http://localhost:5173，邮箱是ada@example.com",
                "前端在http://localhost:5173，邮箱是[redacted]",
            ),
        ] {
            assert_eq!(redact(text).0, left);
        }
        // A name stays, and a secret in front of one goes.
        for (name, left) in [
            ("S3_SECRET_KEY=", "S3_SECRET_KEY=[redacted]"),
            ("13800138000_password=", REDACTED),
            (&format!("SESSION={}/password=", &key[..18]), REDACTED),
        ] {
            assert_eq!(redact(&format!("{name}{key}QpAeXy")).0, left);
        }
        let port = "http://localhost:4873/@babel/core";
        let text = format!(
            "{port},postgres://app:hunter2@db/x,{port},{}@z",
            "x".repeat(99)
        );
        let left = format!("{port},postgres://app:{REDACTED}@z");
        assert_eq!(redact(&text).0, left);
        // Cut off in the middle, the rest of a key goes too.
        assert_eq!(
            redact("a -----BEGIN PRIVATE KEY-----\nMIIE\nabc").0,
            format!("a {REDACTED}")
        );
        // What one shape takes for a secret of its own may be a part of another: both go, whole.
        for text in [
            "600519 20261229 1380 013 8000",
            "150 4111-1111-1111-1111",
            "1500 138 0013 8000",
            "150 2048 1380 013 8000",
        ] {
            assert_eq!(redact(text), (REDACTED.to_string(), 1), "{text}");
        }
        for (text, left) in [
            (
                "11010519491231002X=_sk-ant-api03-Zx9Qp2LmN8vR4tY7wK3s.",
                "[redacted][redacted].",
            ),
            (
                "password: 4111 1111 1111 1111 now",
                "password: [redacted] now",
            ),
            (
                "password: token: a1b2c3d4e5 now",
                "password: token: [redacted] now",
            ),
        ] {
            assert_eq!(redact(text).0, left);
        }
        // Several in one text, two of them of one kind.
        let (text, count) =
            redact("13800138000 or 13900139000, password: hunter2; mail ada@example.com");
        assert_eq!(
            text,
            "[redacted] or [redacted], password: [redacted]; mail [redacted]"
        );
        assert_eq!(count, 4);
    }

    #[test]
    fn a_number_is_found_as_web_pages_and_chinese_text_write_it() {
        for text in [
            "pay with 4111\u{a0}1111\u{a0}1111\u{a0}1111 now",
            "pay with 4111\u{202f}1111\u{202f}1111\u{202f}1111 now",
            "pay with 4111\u{2011}1111\u{2011}1111\u{2011}1111 now",
            "pay with ４１１１ １１１１ １１１１ １１１１ now",
            "call 138\u{a0}0013\u{a0}8000 now",
            "call 138\u{2011}0013\u{2011}8000 now",
            "电话 １３８００１３８０００ 找我",
            "密码：ｈｕｎｔｅｒ２ 试试",
            "身份证 110105\u{200b}19491231002\u{200b}X 核对",
        ] {
            let (left, count) = redact(text);
            assert_eq!(count, 1, "{text}: {left}");
            for part in ["1111", "8000", "１１", "ｕｎｔ", "1101"] {
                assert!(!left.contains(part), "{text}: {left}");
            }
        }
        // What stands right beside it is no part of it, though it reads like a letter or a digit.
        let key = &["Zx9Qp2", "LmN8vR", "4tY7wK", "3sB6hJ", "1cF5dG", "0aQe"].concat();
        for (before, secret, after) in [
            ("加Ｖ", "13800138000", " 找我"),
            ("ＴＥＬ", "13800138000", ""),
            ("联系人１", "13800138000", ""),
            ("", "13800138000", "２楼"),
            ("联系人１", "138\u{2011}0013\u{2011}8000", "Ｖ"),
            ("卡Ａ", "4111111111111111", " 到期"),
            ("证Ａ", "11010519491231002X", " 核对"),
            ("密匙Ａ", "AKIAABCDEFGH12345678", " 用它"),
            ("用 ", "AKIAABCDEFGH12345678", "Ｂ 试试"),
            ("authentication\u{2013}", key, "\u{2013}unfortunately"),
        ] {
            assert_eq!(
                redact(&format!("{before}{secret}{after}")),
                (format!("{before}{REDACTED}{after}"), 1),
                "{before}…{after}"
            );
        }
        // A dash of Chinese text is no beginning of an option.
        for text in [
            "第１版\u{a0}在\u{3000}２０２６年 5\u{2013}7 点",
            "记住——token 不能出现在日志里",
        ] {
            assert_eq!(redact(text), (text.to_string(), 0));
        }
    }

    #[test]
    fn a_path_of_this_user_s_is_told_from_a_key() {
        let home = "/Users/ada";
        let _env = testutil::Env::set(&[("HOME", home)]);
        for (text, left) in [
            (
                "PROJECT_ROOT=<home>/Work/HarnessKit2",
                "PROJECT_ROOT=~/Work/HarnessKit2",
            ),
            (
                "ANDROID_SDK_ROOT=<home>/Library/Android/sdk",
                "ANDROID_SDK_ROOT=~/Library/Android/sdk",
            ),
            ("see <home>/Work/a.rs", "see ~/Work/a.rs"),
            ("password=<home>/x9 now", "password=[redacted] now"),
        ] {
            assert_eq!(redact(&text.replace("<home>", home)).0, left);
        }
        let (parent, name) = home.rsplit_once('/').unwrap();
        for hidden in ["\u{200b}", "\u{1b}[31m"] {
            let text = format!("see {parent}/{hidden}{name}/Work/a.rs");
            assert_eq!(redact(&text).0, "see ~/Work/a.rs");
        }
    }

    #[test]
    fn a_character_nobody_sees_hides_no_secret() {
        for hidden in [
            '\u{200b}', '\u{2060}', '\u{feff}', '\u{ad}', '\u{200d}', '\u{200e}',
        ] {
            for (text, left) in [
                ("use AKIAABCDEF|GH12345678 here", "use [redacted] here"),
                ("pass|word: hunter2 now", "password: [redacted] now"),
                ("password|:| hunter2 now", "password: [redacted] now"),
                ("pay with 4111|1111|1111|1111", "pay with [redacted]"),
                ("mail ada|@example.com now", "mail [redacted] now"),
            ] {
                let text = text.replace('|', &hidden.to_string());
                assert_eq!(redact(&text), (left.to_string(), 1), "{text:?}");
            }
        }
        // Characters that show nothing and are no blanks for Unicode; others that only a terminal knows; a colour.
        for hidden in [
            "\u{3164}",
            "\u{ffa0}",
            "\u{2800}",
            "\u{17b4}",
            "\u{180b}",
            "\u{1d173}",
            "\0",
            "\u{8}",
            "\u{86}",
            "\u{1b}[1;33m",
            "\u{1b}[0m",
            "\u{1b}]8;;https://x\u{7}",
            "\u{9b}31m",
            "\\033[33m",
            "^[[0m",
            "[33m",
            "[1;38;2;255;100;100m",
            "[m[K",
            "\\u{1b}[0m",
        ] {
            for text in [
                "use AKIAABCDEF|GH12345678 here",
                "password|: hunter2 now",
                "password: hun|ter2 now",
                "pay with 4111|1111|1111|1111",
                "密码|：hunter2",
                "call |13800138000| now",
                "found |AKIAABCDEFGH12345678| here",
            ] {
                let (left, count) = redact(&text.replace('|', hidden));
                assert_eq!(count, 1, "{hidden:?} in {text}: {left:?}");
                for secret in ["GH1", "hun", "ter2", "1111", "1380"] {
                    assert!(!left.contains(secret), "{hidden:?} in {text}: {left:?}");
                }
            }
        }
        // It may be all that stands between a secret and the next word, or between two secrets.
        for (text, left) in [
            ("use|AKIAABCDEFGH12345678|for it", "use[redacted]for it"),
            ("tel|13800138000|call", "tel[redacted]call"),
            (
                "order 20261201|13800138000 now",
                "order 20261201[redacted] now",
            ),
            ("4111111111111111|5500000000000004", "[redacted]"),
        ] {
            assert_eq!(redact(&text.replace('|', "\u{200b}")).0, left);
        }
        // A terminal takes the first letter for a part of what it is told; whoever reads the text does not.
        for text in [
            "\u{1b}password: hunter2 now",
            "\u{1b}[password: hunter2 now",
            "\u{1b}AKIAABCDEFGH12345678 now",
            "\u{1b}[AKIAABCDEFGH12345678 now",
            "\u{1b}]AKIAABCDEFGH12345678 now",
            "\u{1b}MAKIAABCDEFGH12345678 now",
        ] {
            let (left, count) = redact(text);
            assert_eq!(count, 1, "{text:?}: {left:?}");
            assert!(
                !left.contains("ter2") && !left.contains("GH1"),
                "{text:?}: {left:?}"
            );
        }
        // Of a colour nothing is left, where the terminal took it for one.
        assert_eq!(
            redact("\u{1b}[36mpassword\u{1b}[0m=\u{1b}[33mhunter2\u{1b}[0m now").0,
            "password=[redacted] now"
        );
        // Nor does it take the words behind a key.
        for hidden in ["\u{200b}", "\u{1b}[0m", "[0m"] {
            let key = format!(
                "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj34\n-----END RSA PRI{hidden}VATE KEY-----"
            );
            let text = format!("mine:\n{key}\nplease rotate it");
            assert_eq!(
                redact(&text).0,
                "mine:\n[redacted]\nplease rotate it",
                "{hidden:?}"
            );
        }
        // What never ends is no reason to lose the words behind it.
        assert!(redact("\u{1b}]0;a window and her words")
            .0
            .contains("her words"));
        // Persian and emoji are written with some of them.
        for text in [
            "می\u{200c}خواهم 1\u{fe0f}\u{20e3}",
            "👩\u{200d}💻 ok",
            "a [max] and a[1] stay",
        ] {
            assert_eq!(redact(text), (text.to_string(), 0));
        }
    }

    /// Each of these shows only when the one beside it is out.
    #[test]
    fn a_long_run_of_secrets_goes_in_few_looks() {
        let hex = "0123456789abcdef".repeat(2);
        let one = format!("Zx9Qp2LmN8vR4tY7wK3sB6hJ1cF5dG0aQeＡ8000{hex}4111-1111-1111-1111");
        let started = std::time::Instant::now();
        let (left, count) = redact(&format!("before {} after", one.repeat(2000)));
        assert_eq!(count, 1);
        assert_eq!(left, format!("before {REDACTED} after"));
        assert!(started.elapsed() < util::HANGS, "{:?}", started.elapsed());
        // And whatever shows one more with each look comes to an end.
        let cookies: String = (0..3000).map(|n| format!(" -b a{n}=1")).collect();
        assert_eq!(
            redact(&format!("as in\ncurl https://x{cookies}")).0,
            format!("as in\ncurl https://x -b {REDACTED}")
        );
        // Then also where each look finds one that stands before all the others.
        let keys = "ak:\"1 ".repeat(4000);
        let text = format!("as in\n{keys}ak:\"x curl -b \"a0=1\"{}", &cookies[..400]);
        assert_eq!(redact(&text).0, REDACTED);
    }

    #[test]
    fn ordinary_words_stay() {
        for text in [
            "max_tokens: 4096 and tokens = 120000",
            "type Token = { token: string; secretary: true }",
            "commit 9dc3db2a40c1f5c0c6f0a8b1f3ad1b0c7de0a111 broke it",
            "session 019b0000-aaaa-7aaa-8aaa-000000000002",
            "T-harness-20261225-bring-every-ai-session-on-the-ma",
            "rust/src/bridge/openviking/session_brief_recall_test_file_name.rs",
            "git clone git@github.com:Danceiny/harness.git",
            "the password must not be empty",
            "密码不能为空，要提示用户",
            "basic understanding of the bearer token",
            "Basic Authentication, then 密码登录 OAuth2.0 as before",
            "http://localhost:5173/src/@vite/client",
            "{\"registry\":\"http://localhost:4873\",\"@babel/core\":\"7.0.0\"}",
            "{\"registry\":\"http://verdaccio:4873\",\"@babel/core\":\"7.0.0\"}",
            "打开http://web:3000/home，再看@张三的评论",
            "at 1764921600000 ms, order 20261225134200",
            "https://example.com/a?b=c#d",
            "POSTGRES_PASSWORD=\nJWT_SECRET=\nSESSION_SECRET=\nSMTP_PASSWORD=",
            "pass: 1234 fail: 0, bypass: allowed1",
            "| Tokens | 120,000 |\n|---|---|\n| Passed | 1200 |",
            "| Password | Role |\n|---|---|\n| — | admin |",
            "| Password check | works |",
            "- name: LOG_LEVEL\n  value: debug1\n- name: MAX_TOKENS\n  value: 40960",
            "{\"name\":\"token\",\"value\":\"the next one\"}, <token>the next one</token>",
            "login and password must be there, <password></password> is empty",
            "the password is required, the token is valid until 2026-12-28",
            "the token is 4096 long, ask: why",
            "curl -b cookies.txt https://x; mysql -u root -p shop",
            "ssh box \"curl -H \\\"Accept: */*\\\" -o \\\"out.txt\\\" https://x\"; mysql -p \"shop\\\"",
            "13 14 15 16 17 18 19 20 21 22 23",
            "1380 of 1390, 2026-12-28 17:25",
            "150\t2048\t4096",
            "600519\t20261229\t1530\t1688.00",
            "2015\t2016\t2017\t2018\t2019\t2020\t2021\t2022",
        ] {
            assert_eq!(redact(text), (text.to_string(), 0));
        }
    }
}
