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
