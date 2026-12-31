//! What a task or a script would run: `make publish`, `npm run release`, `./ship.sh`.
//!
//! Read, not run, and only looked at: nothing here asks. It shows which entry points hide a command
//! that would have asked on its own, so that the human can give them a rule.
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::shell::{self, Segment};
use crate::tripwires::Context;

const LARGEST: u64 = 512 * 1024;
/// An entry point that calls another one is followed this far.
pub const LEVELS: usize = 2;
const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "dash", "ksh"];
pub(crate) const MAKEFILES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];

/// The text of a file of this project; nothing outside it, nothing large.
pub(crate) fn text_of(path: &str, context: &Context) -> Option<String> {
    let root = if context.root.is_empty() {
        context.cwd
    } else {
        context.root
    };
    let path = shell::realpath(path);
    if root.is_empty() || !Path::new(&path).starts_with(shell::realpath(root)) {
        return None;
    }
    let about = std::fs::metadata(&path).ok()?;
    if !about.is_file() || about.len() > LARGEST {
        return None;
    }
    std::fs::read_to_string(&path).ok()
}

/// What an entry point runs, and what it is called: None for a command that is not one.
pub fn body(segment: &Segment, context: &Context) -> Option<(String, Vec<Segment>)> {
    if !segment.remote.is_empty() {
        return None; // the file is on the other machine
    }
    let directory = if segment.cwd.is_empty() {
        context.cwd
    } else {
        &segment.cwd
    };
    let (name, text, directory) = read(segment, directory, context)?;
    Some((
        name,
        shell::parse(&text, &directory, Some(&segment.variables)),
    ))
}

/// What an entry point a recorded run names would run, read wherever the command points — a script
/// kept outside the project included, since a flag it holds is exactly the deciding input the
/// record could not show (#458). Same cap and same reading as [`body`]; nothing is executed.
/// Returns the entry point's name, the commands its text runs, and the directory it runs in.
pub fn recorded_body(segment: &Segment, directory: &str) -> Option<(String, Vec<Segment>, String)> {
    if !segment.remote.is_empty() {
        return None;
    }
    let directory = if segment.cwd.is_empty() {
        directory
    } else {
        &segment.cwd
    };
    let context = Context::new(directory, "/", Vec::new());
    let (name, text, next) = read(segment, directory, &context)?;
    let segments = shell::parse(&text, &next, Some(&segment.variables));
    Some((name, segments, next))
}

/// What an entry point is called, the text it runs and the directory it runs in.
pub(crate) fn read(
    segment: &Segment,
    directory: &str,
    context: &Context,
) -> Option<(String, String, String)> {
    match segment.name() {
        "make" | "gmake" => make(segment.args(), directory, context),
        "npm" | "pnpm" | "yarn" | "bun" => package_script(segment, directory, context),
        _ => script(segment, directory, context),
    }
}

fn make(args: &[String], directory: &str, context: &Context) -> Option<(String, String, String)> {
    let (mut directory, mut file) = (directory.to_string(), None);
    let (mut goals, mut given) = (Vec::new(), BTreeMap::new());
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-n" | "--dry-run" | "--just-print" | "-q" | "--question" => return None,
            "-C" | "--directory" => directory = shell::join_path(&directory, words.next()?),
            "-f" | "--file" => file = words.next(),
            "-j" | "-l" | "-o" | "-W" | "-I" => {}
            _ if word.starts_with('-') => {}
            _ => match word.split_once('=') {
                Some((name, value)) => {
                    given.insert(name.to_string(), value.to_string());
                }
                None => goals.push(word.clone()),
            },
        }
    }
    let text = match file {
        Some(file) => text_of(&shell::join_path(&directory, file), context)?,
        None => MAKEFILES
            .iter()
            .find_map(|name| text_of(&shell::join_path(&directory, name), context))?,
    };
    let makefile = Makefile::read(&text, given);
    if goals.is_empty() {
        goals.extend(makefile.targets.first().map(|(name, _, _)| name.clone()));
    }
    let mut recipe = Vec::new();
    let mut seen = Vec::new();
    for goal in &goals {
        makefile.recipe(goal, &mut seen, &mut recipe);
    }
    (!recipe.is_empty()).then(|| {
        (
            format!("make {}", goals.join(" ")),
            recipe.join("\n"),
            directory,
        )
    })
}

/// As much of a makefile as says what a target runs: its rules, its recipes and plain variables.
struct Makefile {
    /// Name, prerequisites, recipe.
    targets: Vec<(String, Vec<String>, Vec<String>)>,
    variables: BTreeMap<String, String>,
}

impl Makefile {
    fn read(text: &str, given: BTreeMap<String, String>) -> Self {
        let mut found = Self {
            targets: Vec::new(),
            variables: BTreeMap::new(),
        };
        let joined = text.replace("\\\n", " ");
        let mut current = 0..0;
        for line in joined.lines() {
            if let Some(command) = line.strip_prefix('\t') {
                for index in current.clone() {
                    found.targets[index]
                        .2
                        .push(command.trim_start_matches(['@', '-', '+', ' ']).to_string());
                }
                continue;
            }
            let line = line.split('#').next().unwrap_or("");
            if line.trim().is_empty() {
                continue;
            }
            if let Some((name, value)) = line.split_once('=') {
                let name = name.trim_end_matches([':', '?', '+', ' ', '\t']).trim();
                if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    found
                        .variables
                        .insert(name.to_string(), value.trim().to_string());
                    continue;
                }
            }
            if let Some((names, rest)) = line.split_once(':') {
                let (needs, inline) = rest.split_once(';').unwrap_or((rest, ""));
                let needs: Vec<String> = needs
                    .trim_start_matches(':')
                    .split_whitespace()
                    .map(str::to_string)
                    .collect();
                let start = found.targets.len();
                for name in names
                    .split_whitespace()
                    .filter(|name| !name.starts_with('.'))
                {
                    let recipe = if inline.trim().is_empty() {
                        Vec::new()
                    } else {
                        vec![inline.trim().to_string()]
                    };
                    found
                        .targets
                        .push((name.to_string(), needs.clone(), recipe));
                }
                current = start..found.targets.len();
            }
        }
        found.variables.extend(given);
        found
    }

    /// The prerequisites' recipes first, as make runs them.
    fn recipe(&self, goal: &str, seen: &mut Vec<String>, into: &mut Vec<String>) {
        if seen.iter().any(|name| name == goal) {
            return;
        }
        seen.push(goal.to_string());
        for (_, needs, recipe) in self.targets.iter().filter(|(name, _, _)| name == goal) {
            for need in needs {
                self.recipe(need, seen, into);
            }
            into.extend(recipe.iter().map(|line| self.filled(line)));
        }
    }

    fn filled(&self, line: &str) -> String {
        let mut line = line.to_string();
        for _ in 0..3 {
            for (name, value) in &self.variables {
                line = line
                    .replace(&format!("$({})", name), value)
                    .replace(&format!("${{{}}}", name), value);
            }
        }
        line.replace("$(MAKE)", "make").replace("$$", "$")
    }
}

fn package_script(
    segment: &Segment,
    directory: &str,
    context: &Context,
) -> Option<(String, String, String)> {
    let words: Vec<&String> = segment
        .args()
        .iter()
        .filter(|word| !word.starts_with('-'))
        .collect();
    let task = match words.first()?.as_str() {
        "run" | "run-script" => words.get(1)?.as_str(),
        first => first, // `yarn release`, `npm test`
    };
    let text = text_of(&shell::join_path(directory, "package.json"), context)?;
    let package: Value = serde_json::from_str(&text).ok()?;
    let scripts = package.get("scripts")?.as_object()?;
    let own = scripts.get(task)?.as_str()?;
    let around = |when: &str| {
        scripts
            .get(&format!("{}{}", when, task))
            .and_then(Value::as_str)
    };
    let text = [around("pre"), Some(own), around("post")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    Some((
        format!("{} run {}", segment.name(), task),
        text,
        directory.to_string(),
    ))
}

fn script(
    segment: &Segment,
    directory: &str,
    context: &Context,
) -> Option<(String, String, String)> {
    let by_shell = SHELLS.contains(&segment.name());
    let (file, given) = if by_shell {
        let at = segment
            .args()
            .iter()
            .position(|word| !word.starts_with('-'))?;
        let options = &segment.args()[..at];
        if options
            .iter()
            .any(|word| !word.starts_with("--") && word.contains(['c', 'n']))
        {
            return None; // `-c` was read already, `-n` only checks the syntax
        }
        (&segment.args()[at], &segment.args()[at + 1..])
    } else if segment.program.contains('/') {
        (&segment.program, segment.args())
    } else {
        return None;
    };
    let path = shell::join_path(directory, file);
    let mut text = text_of(&path, context)?;
    let first = text.lines().next().unwrap_or("");
    let shebang = first
        .strip_prefix("#!")
        .map(|line| line.split(['/', ' ']).any(|word| SHELLS.contains(&word)));
    if !by_shell && !shebang.unwrap_or(file.ends_with(".sh")) {
        return None;
    }
    for (index, word) in given.iter().take(9).enumerate() {
        text = text
            .replace(&format!("${}", index + 1), word)
            .replace(&format!("${{{}}}", index + 1), word);
    }
    Some((file.clone(), text, directory.to_string()))
}

/// The entry points a project offers at its root, as they would be typed.
pub fn entry_points(root: &str) -> Vec<String> {
    let context = Context::new(root, root, Vec::new());
    let mut found = Vec::new();
    let makefile = MAKEFILES
        .iter()
        .find_map(|name| text_of(&shell::join_path(root, name), &context));
    if let Some(text) = makefile {
        for (name, _, _) in Makefile::read(&text, BTreeMap::new()).targets {
            let command = format!("make {}", name);
            if !name.contains(['%', '$', '/']) && !found.contains(&command) {
                found.push(command);
            }
        }
    }
    let package = text_of(&shell::join_path(root, "package.json"), &context)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    if let Some(scripts) = package
        .as_ref()
        .and_then(|package| package.get("scripts")?.as_object())
    {
        found.extend(scripts.keys().map(|name| format!("npm run {}", name)));
    }
    found
}
