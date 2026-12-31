//! Decompose only conjunctions of independent regular-file predicates.
use crate::{config::GatePart, contract, paths::Project, util};
use std::path::Path;

fn file_predicate(root: &Path, run: &str) -> Option<String> {
    let tokens: Vec<_> = run.split_ascii_whitespace().collect();
    let ["test", "-f" | "-s", path] = tokens.as_slice() else {
        return None;
    };
    if run.contains(['\r', '\n'])
        || !path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
        || path
            .split('/')
            .any(|c| matches!(c, "" | "." | ".." | ".git"))
    {
        return None;
    }
    let mut file = root.to_path_buf();
    for segment in path.split('/') {
        file.push(segment);
        if file.symlink_metadata().ok()?.is_symlink() {
            return None;
        }
    }
    file.is_file().then(|| path.to_string())
}

pub(crate) fn inferred(root: &Path, command: &str) -> Option<Vec<GatePart>> {
    if command.contains(['\n', '\r']) {
        return None;
    }
    let mut parts = Vec::new();
    for run in command.split("&&").map(str::trim) {
        let file = file_predicate(root, run)?;
        parts.push(GatePart {
            id: format!("file-{}", parts.len() + 1),
            run: run.into(),
            reads: vec![file],
            live: false,
        });
    }
    (parts.len() > 1).then_some(parts)
}

pub fn parts(project: &Project, command: &str) -> Vec<GatePart> {
    let declared = contract::gate_parts(project, command);
    if declared.is_empty() {
        return inferred(&project.root, command).unwrap_or_default();
    }
    declared
}

/// Which files each part reads among `files`, and those no part reads at all.
/// A file no part reads can matter to every part, so callers treat it as reaching all of them.
pub fn reach(parts: &[GatePart], files: &[String]) -> (Vec<Vec<String>>, Vec<String>) {
    let per = parts
        .iter()
        .map(|part| {
            files
                .iter()
                .filter(|file| part.covers(file))
                .cloned()
                .collect()
        })
        .collect();
    let unread = files
        .iter()
        .filter(|file| !parts.iter().any(|part| part.covers(file)))
        .cloned()
        .collect();
    (per, unread)
}

/// The first few paths, with a count of the rest, for a sentence.
pub fn listed(files: &[String]) -> String {
    let shown: Vec<&str> = files.iter().take(3).map(String::as_str).collect();
    match files.len() {
        0..=3 => shown.join(", "),
        more => format!("{} (+{} more)", shown.join(", "), more - 3),
    }
}

/// Why the whole gate ran rather than only some parts, for a project that declares parts.
/// `first_pass` means no part has a receipt in this checkout yet (a fresh worktree, or the declared
/// inputs moved every key); `inputs_unknown` means the part keys could not be computed at all.
pub fn whole_reason(
    parts: &[GatePart],
    files: Option<&[String]>,
    command: &str,
    first_pass: bool,
    inputs_unknown: bool,
) -> String {
    if inputs_unknown {
        return "the tree or its declared inputs could not be read for the parts".to_string();
    }
    if parts.is_empty() {
        return format!("no accepted part is left for `{command}`");
    }
    let Some(files) = files else {
        return "git cannot say which files changed".to_string();
    };
    if files.is_empty() {
        return if first_pass {
            "no part has passed in this checkout yet (a fresh worktree starts with no receipts)"
                .to_string()
        } else {
            "nothing changed and no whole pass is remembered for this tree".to_string()
        };
    }
    let (per, unread) = reach(parts, files);
    if !unread.is_empty() {
        return format!(
            "no part reads {} (an unknown path reaches every part)",
            listed(&unread)
        );
    }
    if parts.iter().zip(&per).all(|(_, read)| !read.is_empty()) {
        let names: Vec<&str> = parts.iter().map(|part| part.id.trim()).collect();
        return format!("the change touches every part ({})", names.join(", "));
    }
    for (part, read) in parts.iter().zip(&per) {
        if !read.is_empty() && part.run.trim() == command.trim() {
            return format!(
                "part {} runs `{command}` itself: the whole command covers {}",
                part.id.trim(),
                listed(read)
            );
        }
    }
    if first_pass {
        return "no part has passed in this checkout yet (a fresh worktree starts with no receipts)".to_string();
    }
    format!("no part is left to run alone for {}", listed(files))
}

/// Which parts a pass with receipts ran and kept, and from which changed files, for a project that
/// declares parts: `part docs reads docs/a.md, which changed; part code reads none of the changed
/// files, so its pass stands`.
pub fn part_reason(
    parts: &[GatePart],
    files: Option<&[String]>,
    ran: &[String],
    kept: &[String],
) -> String {
    let files = files.unwrap_or(&[]);
    let (per, _) = reach(parts, files);
    let part_of = |id: &str| parts.iter().find(|part| part.id.trim() == id);
    let read_of = |id: &str| -> Vec<String> {
        parts
            .iter()
            .zip(&per)
            .find(|(part, _)| part.id.trim() == id)
            .map(|(_, read)| read.clone())
            .unwrap_or_default()
    };
    let globs = |id: &str| -> String {
        part_of(id)
            .map(|part| part.reads.join(", "))
            .filter(|reads| !reads.is_empty())
            .unwrap_or_else(|| "its inputs".to_string())
    };
    let mut pieces: Vec<String> = Vec::new();
    for id in ran {
        let read = read_of(id);
        pieces.push(if !read.is_empty() {
            format!("part {id} reads {}, which changed", listed(&read))
        } else if files.is_empty() {
            format!(
                "part {id} ran: the files it reads ({}) changed since its last pass",
                globs(id)
            )
        } else {
            format!("part {id} ran with nothing to compare")
        });
    }
    for id in kept {
        let read = read_of(id);
        pieces.push(if !read.is_empty() {
            format!(
                "part {id} reads {}, unchanged since it passed",
                listed(&read)
            )
        } else if files.is_empty()
            || files
                .iter()
                .all(|file| !part_of(id).is_some_and(|part| part.covers(file)))
        {
            format!("part {id} reads none of the changed files, so its pass stands")
        } else {
            format!("part {id} has a pass on this tree")
        });
    }
    if pieces.is_empty() {
        "nothing to run".to_string()
    } else {
        pieces.join("; ")
    }
}

/// One line for a new task's output when the project's gate runs in declared parts and one part
/// reads documentation: which check a docs-only change needs, why the first run in a fresh checkout
/// is still the whole gate, and that `--part` is a development check rather than what closes a task.
pub fn docs_hint(project: &Project, gate: &str) -> Option<String> {
    if gate.trim().is_empty() {
        return None;
    }
    let parts = parts(project, gate);
    let docs = parts.iter().find(|part| {
        !part.live
            && part.run.trim() != gate.trim()
            && ["docs/a.md", "README.md", "CHANGELOG.md", "docs/README.md"]
                .iter()
                .all(|file| part.covers(file))
    })?;
    let id = docs.id.trim();
    Some(format!(
        "Docs-only change: run `harness verify`; it runs only part {id} (`{}`) once a gate or that part has \
         passed for this tree, and the first run in a fresh worktree is the whole gate. `harness verify --part {id}` \
         is a development check only and never counts toward `harness done`. Do not pre-compile test targets first.",
        docs.run.trim()
    ))
}

pub fn portable(
    project: &Project,
    gate: &str,
    parts: &[GatePart],
    part: &GatePart,
    sealed: &str,
) -> Option<String> {
    if part.live || sealed.is_empty() || !contract::declared_artifacts(project).is_empty() {
        return None;
    }
    let runtime = if file_predicate(&project.root, &part.run).is_some() {
        "regular-file-v1".to_owned()
    } else {
        let runtime = std::env::var("HARNESS_VERIFY_RUNTIME").ok()?;
        if runtime.trim().is_empty() {
            return None;
        }
        format!(
            "{}:{}:{runtime}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    };
    let contract = serde_json::to_string(parts).ok()?;
    Some(util::digest(
        &format!("portable-v1\0{gate}\0{contract}\0{sealed}\0{runtime}"),
        64,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    #[test]
    fn reach_names_the_parts_each_changed_file_touches_and_any_it_leaves_unread() {
        let part = |id: &str, reads: &[&str]| GatePart {
            id: id.into(),
            run: format!("check-{id}"),
            reads: reads.iter().map(|glob| glob.to_string()).collect(),
            live: false,
        };
        let parts = vec![
            part("docs", &["docs/**"]),
            part("code", &["**", "!docs/**", "!NOTES"]),
        ];
        let files = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        let (per, unread) = reach(&parts, &files(&["docs/a.md"]));
        assert_eq!(per, vec![vec!["docs/a.md"], vec![]]);
        assert!(unread.is_empty());
        let (per, unread) = reach(&parts, &files(&["docs/a.md", "rust/src/a.rs"]));
        assert_eq!(per, vec![vec!["docs/a.md"], vec!["rust/src/a.rs"]]);
        assert!(unread.is_empty());
        let empty: Vec<Vec<String>> = vec![Vec::new(), Vec::new()];
        let (per, unread) = reach(&parts, &files(&["NOTES"]));
        assert_eq!(per, empty);
        assert_eq!(unread, vec!["NOTES"]);
    }

    #[test]
    fn unknown_syntax_or_nonlocal_inputs_abandon_the_split() {
        let home = Home::new("verify-predicates");
        let dir = home.dir.path();
        std::fs::write(dir.join("one"), "1").unwrap();
        std::fs::write(dir.join("two"), "2").unwrap();
        std::os::unix::fs::symlink("two", dir.join("link")).unwrap();
        assert_eq!(
            inferred(dir, "test -s one && test -f two").unwrap().len(),
            2
        );
        for bad in [
            "test -s one && test -f link",
            "test -s one && test -f ../two",
            "test -f one && echo two",
            "test -s one\n&& test -f two",
            "test -f one && test -s missing",
        ] {
            assert!(inferred(dir, bad).is_none(), "{bad}");
        }
    }
}
