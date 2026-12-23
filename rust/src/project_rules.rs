//! Verify only explicit project obligations. Message bodies and local preferences stay in the inbox.
//! Resolve entry links from Git, so an absolute symlink that happens to work here cannot pass.
use crate::{inbox::Message, util};
use regex::Regex;
use std::path::{Component, Path};
use std::sync::OnceLock;

fn valid_path(path: &str) -> bool {
    !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".." | ".git"))
}

// Only the documents themselves may use relative links. CLI paths stay rooted at
// the checkout, even when a user cites a module-specific instruction file.
fn relative_to(source: &str, target: &str) -> Option<String> {
    let mut path = Path::new(source).parent()?.to_path_buf();
    for component in Path::new(target).components() {
        match component {
            Component::Normal(p) if p != ".git" => path.push(p),
            Component::CurDir => {}
            Component::ParentDir if path.pop() => {}
            _ => return None,
        }
    }
    path.into_os_string()
        .into_string()
        .ok()
        .filter(|p| valid_path(p))
}

fn file(root: &Path, path: &str, entry: bool) -> Result<(String, String), String> {
    if !valid_path(path) {
        return Err("use repository-relative paths without traversal".into());
    }
    let (code, listing, _) = util::git(
        root,
        &[
            "--literal-pathspecs",
            "ls-tree",
            "-l",
            "-z",
            "HEAD",
            "--",
            path,
        ],
    );
    let mut fields = listing.split_whitespace();
    let mode = fields.next();
    if code != 0 || fields.next() != Some("blob") {
        return Err(format!("{path} is not a committed file"));
    }
    let oid = fields.next().unwrap_or_default();
    if !fields
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .is_some_and(|size| size <= 4 * 1024 * 1024)
    {
        return Err(format!("{path} exceeds the 4 MiB rule file limit"));
    }
    // util::git trims output. Preserve all bytes, including the last newline and
    // whitespace in a symlink target, so an uncommitted edit cannot pass.
    let blob = util::capture_raw(
        &util::strings(&["git", "cat-file", "blob", oid]),
        root,
        util::GIT_TIMEOUT,
        &[],
    );
    if blob.code != 0 || blob.out.contains(&0) {
        return Err(format!("{path} is not readable text"));
    }
    let text = String::from_utf8(blob.out).map_err(|_| format!("{path} must be UTF-8"))?;
    let local = root.join(path);
    let expected = util::realpath(root).join(path);
    if local
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .as_deref()
        != expected.parent()
        || util::git(
            root,
            &[
                "--literal-pathspecs",
                "diff-index",
                "--cached",
                "--quiet",
                "HEAD",
                "--",
                path,
            ],
        )
        .0 != 0
    {
        return Err(format!(
            "{path} must be in the checkout and unchanged in the index"
        ));
    }
    if entry && mode == Some("120000") {
        let target = relative_to(path, &text)
            .ok_or_else(|| format!("{path} must link within the repository"))?;
        if local
            .read_link()
            .is_ok_and(|link| link.as_os_str() == text.as_str())
            && local.canonicalize().ok() == Some(util::realpath(root).join(&target))
        {
            return file(root, &target, false);
        }
        return Err(format!("{path} must match its committed symlink"));
    }
    if !matches!(mode, Some("100644" | "100755"))
        || !local
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == text.len() as u64)
        || !std::fs::read(&local).is_ok_and(|s| s == text.as_bytes())
    {
        return Err(format!("{path} must be a local text file matching HEAD"));
    }
    Ok((path.to_owned(), text))
}

fn mentions(text: &str, source: &str, resolved: &str, next: &str) -> bool {
    // A link label is not its destination. Read inline Markdown relative to the
    // page (or its entry alias), and keep supporting plain repository paths.
    static LINK: OnceLock<Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| Regex::new(r"\[[^\]\n]*\]\(([^)\n]+)\)").unwrap());
    for captures in link.captures_iter(text) {
        let target = captures[1].split('#').next().unwrap_or_default().trim();
        let target = target.trim_matches(['<', '>']).replace("%20", " ");
        if [source, resolved]
            .iter()
            .any(|base| relative_to(base, &target).as_deref() == Some(next))
        {
            return true;
        }
    }
    let plain = link.replace_all(text, " ");
    plain
        .split(|c: char| c.is_whitespace() || "`[]()<>\"'#,;".contains(c))
        .any(|word| {
            word.strip_prefix("./")
                .unwrap_or(word)
                .trim_end_matches('.')
                == next
        })
}

fn python_test_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    name.ends_with(".py") && (name.starts_with("test_") || name.ends_with("_test.py"))
}

// Outside a conventional test directory, require a named test, not an
// arbitrary match in production source. Running the check remains a separate gate.
fn named_test(path: &str, text: &str, name: &str) -> bool {
    static RUST: OnceLock<Regex> = OnceLock::new();
    static GO: OnceLock<Regex> = OnceLock::new();
    static PYTHON: OnceLock<Regex> = OnceLock::new();
    let pattern = if path.ends_with(".rs") {
        RUST.get_or_init(|| Regex::new(
            r"(?m)^\s*#\[(?:\w+::)*test(?:\([^\]\n]*\))?\]\s*(?:#\[[^\]]+\]\s*)*(?:async\s+)?fn\s+(\w+)\s*\("
        ).unwrap())
    } else if path.ends_with("_test.go") {
        GO.get_or_init(|| Regex::new(r"(?m)^\s*func\s+(Test\w*)\s*\(").unwrap())
    } else if python_test_file(path) {
        PYTHON.get_or_init(|| Regex::new(r"(?m)^[ \t]*(?:async\s+)?def\s+(test_\w+)\s*\(").unwrap())
    } else {
        return false;
    };
    pattern.captures_iter(text).any(|caps| &caps[1] == name)
}

fn check(root: &Path, rule: &str) -> Result<(), String> {
    let Some((chain, literal)) = rule.split_once('#').filter(|(_, s)| !s.trim().is_empty()) else {
        return Err("expected path#literal text".into());
    };
    let mut files = chain.split('>');
    let first = files.next().unwrap();
    let entry = matches!(first.rsplit('/').next(), Some("AGENTS.md" | "CLAUDE.md"));
    let test = first.split('/').any(|s| matches!(s, "test" | "tests"))
        || first.starts_with("scripts/")
        || matches!(first, ".harness/project.toml" | "Makefile");
    if !entry
        && (chain.contains('>')
            || !(test
                || first.ends_with(".rs")
                || first.ends_with("_test.go")
                || python_test_file(first)))
    {
        return Err(
            "start with AGENTS.md or CLAUDE.md, or cite a test or project check directly".into(),
        );
    }
    let (mut resolved, mut text) = file(root, first, entry)?;
    if !entry && !test && !named_test(first, &text, literal) {
        return Err(format!("missing named regression test in {first}"));
    }
    let mut source = first;
    for (index, next) in files.enumerate() {
        if index >= 7 {
            return Err("use at most eight files per reference".into());
        }
        if !mentions(&text, source, &resolved, next) {
            return Err(format!("missing entry reference to {next}"));
        }
        (resolved, text) = file(root, next, false)?;
        source = next;
    }
    if !text.contains(literal) {
        return Err(format!(
            "missing rule text in {}",
            chain.rsplit('>').next().unwrap()
        ));
    }
    Ok(())
}

pub fn verify(root: &Path, message: &Message) -> Result<(), String> {
    if message.rules.is_empty() {
        return Err("no repository reference".into());
    }
    for (i, rule) in message.rules.iter().enumerate() {
        check(root, rule).map_err(|e| format!("rule {}: {e}", i + 1))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use std::fs;

    #[test]
    fn a_private_note_or_traversal_is_not_a_project_rule() {
        for rule in [
            "memory/foo.md#rule",
            "/tmp/tests/foo#rule",
            "tests/../foo#rule",
            "AGENTS.md#",
            "tests/foo",
            "AGENTS.md#  ",
            "scripts/./foo#rule",
        ] {
            assert!(check(Path::new("."), rule).is_err(), "{rule}");
        }
    }

    fn commit(repo: &Path) {
        testutil::git(repo, &["git", "add", "-A"]);
        testutil::git(
            repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "guidance",
            ],
        );
    }

    #[test]
    fn module_guidance_resolves_relative_links_and_rejects_index_or_byte_drift() {
        let mut home = Home::new("module-rule-");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        let repo = home.machine().join("repo");
        testutil::repository(&repo);
        fs::create_dir(repo.join("module")).unwrap();
        fs::create_dir(repo.join("docs")).unwrap();
        fs::write(repo.join("module/AGENTS.md"), "[Read](../docs/index.md)").unwrap();
        fs::write(
            repo.join("docs/index.md"),
            "[Examples](./rules.md#examples)",
        )
        .unwrap();
        let leaf = repo.join("docs/rules.md");
        fs::write(&leaf, "Update examples\n").unwrap();
        commit(&repo);
        let rule = "module/AGENTS.md>docs/index.md>docs/rules.md#Update examples";
        check(&repo, rule).unwrap();
        fs::write(&leaf, "Update examples").unwrap();
        assert!(check(&repo, rule).is_err(), "lost newline");
        testutil::git(&repo, &["git", "add", "docs/rules.md"]);
        fs::write(&leaf, "Update examples\n").unwrap();
        assert!(
            check(&repo, rule).is_err(),
            "staged edit hidden by worktree"
        );
    }

    #[test]
    fn a_link_must_reach_its_target_in_the_repository() {
        let page = "module/AGENTS.md";
        for text in [
            "[docs/rule.md](other.md)",
            "[rule](docs/rule.md)",
            "[rule](../../docs/rule.md)",
            "[rule](/docs/rule.md)",
            "[rule](https://example.invalid/docs/rule.md)",
        ] {
            assert!(!mentions(text, page, page, "docs/rule.md"), "{text}");
        }
        assert!(mentions(
            "[rule](../docs/rule.md#how)",
            page,
            page,
            "docs/rule.md"
        ));
        assert!(mentions("See `docs/rule.md`.", page, page, "docs/rule.md"));
    }

    #[test]
    fn inline_and_colocated_regressions_require_the_named_test() {
        let mut home = Home::new("local-tests-");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        let repo = home.machine().join("repo");
        testutil::repository(&repo);
        fs::create_dir(repo.join("src")).unwrap();
        fs::write(
            repo.join("src/lib.rs"),
            "fn helper() {}\n#[test]\nfn check_examples() {}",
        )
        .unwrap();
        fs::write(
            repo.join("src/api_test.go"),
            "func TestExamples(t *testing.T) {}",
        )
        .unwrap();
        let python = "class ExportTest:\n    def test_example_matches_export_fields(self): pass\n    def helper(self): pass\n    # def test_removed(self): pass\n";
        for path in ["test_catalog.py", "src/catalog_test.py", "src/catalog.py"] {
            fs::write(repo.join(path), python).unwrap();
        }
        commit(&repo);
        check(&repo, "test_catalog.py#test_example_matches_export_fields").unwrap();
        check(
            &repo,
            "src/catalog_test.py#test_example_matches_export_fields",
        )
        .unwrap();
        check(&repo, "src/lib.rs#check_examples").unwrap();
        check(&repo, "src/api_test.go#TestExamples").unwrap();
        for rule in [
            "test_catalog.py#test_example",
            "test_catalog.py#test_removed",
            "test_catalog.py#helper",
            "src/catalog.py#test_example_matches_export_fields",
            "src/lib.rs#helper",
            "src/lib.rs#check",
            "src/api_test.go#TestExample",
        ] {
            assert!(check(&repo, rule).is_err(), "{rule}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn both_entry_links_work_in_a_fresh_clone_without_the_original_home() {
        use std::os::unix::fs::symlink;
        let mut home = Home::new("entry-clone-");
        let repo = home.machine().join("source");
        let clone = home.machine().join("clone");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        testutil::repository(&repo);
        fs::create_dir(repo.join("docs")).unwrap();
        fs::write(repo.join("docs/ENTRY.md"), "Update samples").unwrap();
        for name in ["AGENTS.md", "CLAUDE.md"] {
            symlink("docs/ENTRY.md", repo.join(name)).unwrap();
        }
        fs::create_dir(repo.join("module")).unwrap();
        symlink("../docs/ENTRY.md", repo.join("module/AGENTS.md")).unwrap();
        symlink("../../escape", repo.join("module/CLAUDE.md")).unwrap();
        commit(&repo);
        testutil::git(
            &repo,
            &[
                "git",
                "clone",
                "-q",
                "--no-local",
                ".",
                clone.to_str().unwrap(),
            ],
        );
        home.set_more("HARNESS_HOME", clone.join("empty").to_str().unwrap());
        for name in ["AGENTS.md", "CLAUDE.md"] {
            check(&clone, &format!("{name}#Update samples")).unwrap();
        }
        check(&clone, "module/AGENTS.md#Update samples").unwrap();
        assert!(check(&clone, "module/CLAUDE.md#Update samples").is_err());
        fs::remove_file(clone.join("AGENTS.md")).unwrap();
        symlink(repo.join("docs/ENTRY.md"), clone.join("AGENTS.md")).unwrap();
        assert!(check(&clone, "AGENTS.md#Update samples").is_err());
    }
}
