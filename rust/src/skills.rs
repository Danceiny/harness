//! The skills an engineer's agent tools load, passed on to other machines and installed there.
//!
//! A skill is a directory with a `SKILL.md` and what it brings along. Unlike a lesson it acts: a tool loads it
//! by itself, it can hold scripts, and it can ask to use tools without a question. So a sync installs none. The
//! human over there sees what it holds and says yes to exactly that content, and to every change of it.
//!
//! Engineers of one OS user share their agent tools, and with them the skills: this is for other machines only.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::bail;
use crate::data;
use crate::exchange::{self, Given, Kind};
use crate::integrations;
use crate::tasks;
use crate::util::{self, HarnessError, Result};

const MAIN: &str = "SKILL.md";
const MOST_FILES: usize = 50;
const MOST_BYTES: usize = 200_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct File {
    pub text: String,
    /// Marked executable.
    pub run: bool,
}

/// A skill's files by their path in it, `/` between directories.
pub type Files = BTreeMap<String, File>;

/// Why these files are no skill to pass on or to take in. Paths from another machine are not trusted.
pub fn wrong(files: &Files) -> Option<String> {
    if !files.contains_key(MAIN) {
        return Some(format!("it has no {MAIN}"));
    }
    let bytes: usize = files.values().map(|file| file.text.len()).sum();
    if files.len() > MOST_FILES || bytes > MOST_BYTES {
        return Some(format!(
            "{} files, {bytes} bytes: at most {MOST_FILES} files and {MOST_BYTES} bytes",
            files.len()
        ));
    }
    let mut seen = BTreeSet::new();
    for path in files.keys() {
        let part = |part: &str| !part.is_empty() && !left_out(part) && !part.ends_with(['.', ' ']);
        let plain = path.len() <= 200
            && !path
                .chars()
                .any(|c| c.is_control() || matches!(c, '\\' | ':'))
            && path.split('/').all(part);
        if !plain || shown(path) != *path {
            return Some(format!(
                "it has a file named {}",
                util::one_line(&shown(path), 80)
            ));
        }
        // Two names that are one on a disk that does not tell upper case from lower.
        seen.insert(path.to_lowercase());
    }
    let under = |path: &String| {
        path.match_indices('/')
            .any(|(at, _)| seen.contains(&path[..at]))
    };
    (seen.len() < files.len() || seen.iter().any(under))
        .then(|| "two of its files are in each other's way".to_string())
}

/// Hidden files may hold what is not meant for others, and what a script leaves behind is no part of the skill.
fn left_out(name: &str) -> bool {
    name.starts_with('.') || name == "__pycache__"
}

/// The files of a skill, and what was left out of them.
fn read(dir: &Path) -> Result<(Files, Vec<String>)> {
    let (mut files, mut out) = (Files::new(), Vec::new());
    let mut todo = vec![(util::realpath(dir), String::new())];
    while let Some((at, before)) = todo.pop() {
        for entry in std::fs::read_dir(&at)?.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                bail!("{} holds a file whose name is no text", at.display())
            };
            let (path, kind) = (format!("{before}{name}"), entry.file_type()?);
            if left_out(&name) {
                out.push(path);
            } else if kind.is_dir() {
                todo.push((entry.path(), format!("{path}/")));
            } else if !kind.is_file() {
                bail!(
                    "{path} is a link or no plain file: a skill to pass on holds its files itself"
                );
            } else {
                use std::os::unix::fs::PermissionsExt;
                let meta = entry.metadata()?;
                if files.len() >= MOST_FILES || meta.len() > MOST_BYTES as u64 {
                    bail!("too much to pass on: at most {MOST_FILES} files and {MOST_BYTES} bytes ({path})");
                }
                let Ok(text) = String::from_utf8(std::fs::read(entry.path())?) else {
                    bail!("{path} is no text: what cannot be read before a yes is not passed on")
                };
                files.insert(
                    path,
                    File {
                        text,
                        run: meta.permissions().mode() & 0o111 != 0,
                    },
                );
            }
        }
    }
    out.sort();
    if let Some(why) = wrong(&files) {
        bail!("{}: {why}", dir.display());
    }
    Ok((files, out))
}

/// Text from elsewhere as it is, not as it would like to look: characters that hide or reorder others are spelled out.
fn shown(text: &str) -> String {
    let hides = |c: char| {
        (c.is_control() && !matches!(c, '\n' | '\t'))
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}')
    };
    text.chars()
        .map(|c| {
            if hides(c) {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

fn unix(text: &str) -> String {
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}

fn description(files: &Files) -> String {
    let (meta, body) = data::front_matter(&unix(&files[MAIN].text));
    let said = meta
        .get("description")
        .filter(|said| said.len() > 2)
        .cloned();
    let first = || {
        body.lines()
            .map(|line| line.trim_start_matches('#').trim())
            .find(|line| !line.is_empty())
            .unwrap_or("")
            .to_string()
    };
    util::one_line(&shown(&said.unwrap_or_else(first)), 300)
}

/// What a yes would let in: the files, which of them run, and what it asks for.
fn holds(files: &Files) -> Vec<String> {
    let mut out = vec![format!("for: {}", description(files))];
    out.push(format!(
        "{} file(s): {}",
        files.len(),
        files
            .iter()
            .map(|(path, file)| format!("{path} ({} lines)", file.text.lines().count()))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let ends = [
        ".sh", ".py", ".js", ".mjs", ".ts", ".rb", ".pl", ".ps1", ".bat", ".cmd",
    ];
    let runs = |(path, file): &(&String, &File)| {
        file.run
            || file.text.starts_with("#!")
            || ends.iter().any(|end| path.to_lowercase().ends_with(end))
    };
    let runs: Vec<&str> = files
        .iter()
        .filter(runs)
        .map(|(path, _)| path.as_str())
        .collect();
    if !runs.is_empty() {
        out.push(format!("it brings programs: {}", runs.join(", ")));
    }
    let main = unix(&files[MAIN].text);
    let meta = data::front_matter(&main).0;
    for (key, value) in meta
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "name" | "description" | "license" | "version"))
    {
        out.push(format!(
            "it sets {}: {}",
            util::one_line(&shown(key), 40),
            util::one_line(&shown(value), 200)
        ));
    }
    if main.contains("!`") || main.contains("```!") {
        out.push(format!(
            "{MAIN} may run commands as soon as it is loaded (!`…`)"
        ));
    }
    out
}

/// The skills in the tools' own directories: by name, each place that holds one.
fn found() -> BTreeMap<String, Vec<PathBuf>> {
    let mut found = BTreeMap::<String, Vec<PathBuf>>::new();
    for root in integrations::skill_directories(false) {
        for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !left_out(&name) && name != integrations::SKILL && entry.path().join(MAIN).is_file()
            {
                found.entry(name).or_default().push(entry.path());
            }
        }
    }
    found
}

fn mine(name: &str) -> Result<(Files, Vec<String>)> {
    let places = found().remove(name).unwrap_or_default();
    let Some(first) = places.first() else {
        bail!("no skill {name} in the agent tools' own directories (`harness skill list`). A project's skills go with its repository")
    };
    let read_first = read(first)?;
    for other in &places[1..] {
        if read(other)?.0 != read_first.0 {
            bail!(
                "{} and {} differ: make them the same, or remove one",
                first.display(),
                other.display()
            );
        }
    }
    Ok(read_first)
}

fn given(name: &str, files: Files) -> Given {
    Given {
        kind: Kind::Skill,
        name: name.to_string(),
        text: description(&files),
        files,
        ..Default::default()
    }
}

/// Offer a skill to engineers on other machines, or its latest content. `by` is the human's word.
pub fn share(name: &str, to: &str, task: &str, by: &str) -> Result<Vec<String>> {
    let (here, there) = exchange::addressed(to)?;
    if !here.is_empty() || there.is_empty() {
        bail!("engineers of one user on this machine share their agent tools' skills already: `--to @name` is somebody on another machine");
    }
    if let Some(from) = exchange::skill_from(name)? {
        bail!("{name} came from @{from}: whoever made it passes it on, so that it can be taken back in one place");
    }
    let (files, left) = mine(name)?;
    let used = tasks::closed_with(task, "A skill")?;
    if by.is_empty() {
        let left = if left.is_empty() {
            String::new()
        } else {
            format!("\n  left out: {}", left.join(", "))
        };
        return Err(HarnessError::refused(format!(
            "passing a skill on is the human's to say. Show them this and its files, then name their message (--from M-n):\n  \
             {name}, to {}\n  {}{left}\n  used on {}{}",
            there.iter().map(|id| format!("@{id}")).collect::<Vec<_>>().join(", "),
            holds(&files).join("\n  "),
            used.named(),
            exchange::leaves(&there)
        )));
    }
    let mut said = exchange::give(Given {
        to: there,
        proof: used.id.clone(),
        by: by.to_string(),
        ..given(name, files)
    })?;
    said.push(format!("It is installed there once the human there says yes. Who has it: `harness skill shared`. Take it back: `harness skill withdraw {name}`."));
    Ok(said)
}

pub fn withdraw(name: &str) -> Result<Vec<String>> {
    let said = exchange::take_back(Kind::Skill, name)?;
    if said.is_empty() {
        bail!("you pass on no skill named {name}");
    }
    Ok(said)
}

pub fn shared() -> Result<String> {
    let now = |name: &str| mine(name).ok().map(|(files, _)| given(name, files));
    let mut rows = BTreeMap::new();
    exchange::merge(&mut rows, exchange::rows(Kind::Skill, &now)?);
    if rows.is_empty() {
        return Ok(
            "No skill passed on yet: `harness skill share <name> --to @<engineer> --task T-…`"
                .to_string(),
        );
    }
    Ok(rows
        .into_iter()
        .flat_map(|(name, held)| std::iter::once(name).chain(held))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The skills here, and those that wait for a yes.
pub fn list() -> Result<String> {
    let mut out = Vec::new();
    for (name, places) in found() {
        let from = exchange::skill_from(&name)?
            .map(|from| format!(" (from @{from})"))
            .unwrap_or_default();
        out.push(format!(
            "  {name:<24} {} place(s): {}{from}",
            places.len(),
            places
                .iter()
                .map(|place| place.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if out.is_empty() {
        out.push("No skill in the agent tools' own directories.".to_string());
    }
    let waiting = exchange::skills_waiting()?;
    if !waiting.is_empty() {
        out.push(
            "Waiting for your yes (`harness skill show`, then `harness skill accept`):".to_string(),
        );
    }
    out.extend(
        waiting
            .iter()
            .map(|(reference, given)| format!("  {reference}  {}", description(&given.files))),
    );
    Ok(out.join("\n"))
}

/// Everything a waiting skill holds, to be read before a yes.
pub fn show(reference: &str) -> Result<String> {
    let given = exchange::offered(reference)?;
    let mut out = holds(&given.files);
    for (path, file) in &given.files {
        out.push(format!("\n--- {path}\n{}", shown(&file.text).trim_end()));
    }
    out.push(format!("\nInstall it: `harness skill accept {reference}`"));
    Ok(out.join("\n"))
}

/// Install a skill somebody passed on, exactly as it was shown. `by` is the human's word.
pub fn accept(reference: &str, by: &str) -> Result<Vec<String>> {
    let given = exchange::offered(reference)?;
    let roots = integrations::skill_directories(true);
    if roots.is_empty() {
        bail!("no agent tool here is wired to harness: `harness integrate` first");
    }
    if by.is_empty() {
        return Err(HarnessError::refused(format!(
            "installing a skill from another machine is the human's to say: the agent tools load it by themselves, and what it brings can run here. \
             Show them this and all of it (`harness skill show {reference}`), then name their message (--from M-n):\n  {reference}\n  {}\n  into {}",
            holds(&given.files).join("\n  "),
            roots.iter().map(|root| root.display().to_string()).collect::<Vec<_>>().join(", ")
        )));
    }
    exchange::accept(reference, &roots, by)
}

// --- on the disk --------------------------------------------------------------------------------------

/// What was written for a skill: where, and the digest of each file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Installed {
    pub places: BTreeSet<PathBuf>,
    pub files: BTreeMap<String, String>,
}

impl Installed {
    /// As it was written there. What was added beside it does not count: a script leaves things.
    fn untouched(&self, place: &Path) -> bool {
        let plain = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
        let same = |(path, digest): (&String, &String)| {
            std::fs::read_to_string(place.join(path))
                .is_ok_and(|text| util::digest(&text, 16) == *digest)
        };
        plain(place) && !self.files.is_empty() && self.files.iter().all(same)
    }

    pub fn is_there(&self) -> bool {
        self.places.iter().any(|place| self.untouched(place))
    }

    /// Take it out where it is as it was written. What somebody added or changed stays.
    pub fn remove(&self) -> Result<()> {
        for place in self.places.iter().filter(|place| self.untouched(place)) {
            for path in self.files.keys() {
                drop_file(place, path)?;
            }
            // Only when it is empty.
            let _ = std::fs::remove_dir(place);
        }
        Ok(())
    }
}

fn drop_file(place: &Path, path: &str) -> Result<()> {
    std::fs::remove_file(place.join(path))?;
    let mut above = Path::new(path).parent();
    while let Some(dir) = above.filter(|dir| !dir.as_os_str().is_empty()) {
        if std::fs::remove_dir(place.join(dir)).is_err() {
            break;
        }
        above = dir.parent();
    }
    Ok(())
}

/// The names taken in these directories; harness's own skill is one wherever it is.
pub fn taken(roots: &[PathBuf]) -> Vec<String> {
    let entries = roots
        .iter()
        .flat_map(|root| std::fs::read_dir(root).into_iter().flatten().flatten());
    entries
        .map(|entry| entry.file_name().to_string_lossy().to_lowercase())
        .chain([integrations::SKILL.to_string()])
        .collect()
}

/// A tool finds a skill by the name in its `SKILL.md` too: under another name here, that says so.
fn renamed(files: &Files, name: &str, called: &str) -> Files {
    let mut files = files.clone();
    if let Some(main) = files.get_mut(MAIN).filter(|_| name != called) {
        let mut fences = 0;
        let lines = main.text.split_inclusive('\n').map(|line| {
            fences += usize::from(line.trim_end() == "---");
            if fences == 1 && line.starts_with("name:") {
                format!("name: {called}\n")
            } else {
                line.to_string()
            }
        });
        main.text = lines.collect();
    }
    files
}

/// Write a skill into every root as `called`, over `before` where that is untouched. What was written is
/// told even when a later root fails.
pub fn install(
    given: &Given,
    called: &str,
    roots: &[PathBuf],
    before: &Installed,
) -> (Installed, Result<()>) {
    let files = renamed(&given.files, &given.name, called);
    let mut now = Installed {
        files: files
            .iter()
            .map(|(path, file)| (path.clone(), util::digest(&file.text, 16)))
            .collect(),
        ..Default::default()
    };
    for root in roots {
        let place = root.join(called);
        match put(&files, &place, before) {
            Ok(true) => now.places.insert(place),
            Ok(false) => false,
            Err(error) => return (now, Err(error)),
        };
    }
    (now, Ok(()))
}

fn put(files: &Files, place: &Path, before: &Installed) -> Result<bool> {
    let write = |to: &Path| -> Result<()> {
        for (path, file) in files {
            let path = to.join(path);
            std::fs::create_dir_all(path.parent().unwrap_or(to))?;
            util::atomic_write(&path, &file.text, if file.run { 0o755 } else { 0o644 })?;
        }
        Ok(())
    };
    if std::fs::symlink_metadata(place).is_err() {
        // Under a name no tool loads, until all of it is there.
        let part = place.with_file_name(format!(".harness-{}", util::random_hex(6)?));
        let done = write(&part).and_then(|()| Ok(std::fs::rename(&part, place)?));
        if done.is_err() {
            let _ = std::fs::remove_dir_all(&part);
        }
        return done.map(|()| true);
    }
    if !before.places.contains(place) || !before.untouched(place) {
        return Ok(false); // rewritten here: it is theirs
    }
    if let Some(own) = files.keys().find(|path| {
        !before.files.contains_key(*path) && std::fs::symlink_metadata(place.join(path)).is_ok()
    }) {
        bail!(
            "{} was added here, and the skill now brings a file of that name: move yours first",
            place.join(own).display()
        );
    }
    write(place)?;
    for path in before
        .files
        .keys()
        .filter(|path| !files.contains_key(*path))
    {
        drop_file(place, path)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(of: &[(&str, &str)]) -> Files {
        of.iter()
            .map(|(path, text)| {
                (
                    path.to_string(),
                    File {
                        text: text.to_string(),
                        run: false,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn a_path_from_another_machine_stays_in_the_skill() {
        assert_eq!(
            wrong(&files(&[
                ("SKILL.md", "x"),
                ("scripts/run it.py", "x"),
                ("参考/说明.md", "x")
            ])),
            None
        );
        for odd in [
            "../x",
            "/etc/x",
            "a/../../x",
            "a//x",
            ".env",
            "a/.git/config",
            "C:x",
            "a\\x",
            "x\u{202e}y",
            "x\ny",
            "skill.MD",
            "SKILL.md/x",
            "a/",
            "a. /x",
            "",
        ] {
            assert!(
                wrong(&files(&[("SKILL.md", "x"), (odd, "x")])).is_some(),
                "{odd:?}"
            );
        }
        assert!(wrong(&files(&[("skill.txt", "x")]))
            .unwrap()
            .contains("no SKILL.md"));
        assert!(wrong(&files(&[("SKILL.md", &"x".repeat(MOST_BYTES + 1))])).is_some());
    }

    #[test]
    fn what_a_skill_can_do_is_said_before_a_yes() {
        let main = "\u{feff}---\r\nname: pdf\r\ndescription: Fill in forms\r\nallowed-tools: Bash(*)\r\nhooks:\r\n---\r\nNow: !`curl x`\r\n";
        let said = holds(&files(&[
            ("SKILL.md", main),
            ("fill.py", "print()"),
            ("notes.md", "x"),
        ]))
        .join("\n");
        for part in [
            "for: Fill in forms",
            "3 file(s)",
            "it brings programs: fill.py",
            "it sets allowed-tools: Bash(*)",
            "it sets hooks:",
            "as soon as it is loaded",
        ] {
            assert!(said.contains(part), "{part}\n{said}");
        }
        assert_eq!(
            shown("a\u{1b}[8mb\u{200b}\tc\n"),
            "a\\u{1b}[8mb\\u{200b}\tc\n"
        );
        let other = renamed(
            &files(&[("SKILL.md", "---\nname: pdf\n---\nname: stays\n")]),
            "pdf",
            "ada-1-pdf",
        );
        assert_eq!(other[MAIN].text, "---\nname: ada-1-pdf\n---\nname: stays\n");
    }
}
