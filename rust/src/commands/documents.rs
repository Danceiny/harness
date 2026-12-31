//! The documents harness ships inside the binary: the engineering playbooks and the templates.
//! Those are read, never edited; an engineer's own are in [`crate::methods`]. `harness playbook <name>` prints one page of method, `harness template
//! <name>` one shape of document. Ported from `commands.py`'s `cmd_playbook` and `cmd_template`;
//! the Python read them from its package, the binary carries them ([`crate::data`]).
use crate::bail;
use crate::cli::Args;
use crate::commands::{say, EXIT_OK};
use crate::data::{self, front_matter};
use crate::exchange;
use crate::methods;
use crate::paths;
use crate::skills;
use crate::util::{self, Result};

/// The way Python's `%r` shows a string: single quotes, unless it holds one and no double quote.
fn repr(text: &str) -> String {
    if text.contains('\'') && !text.contains('"') {
        format!("\"{}\"", text)
    } else {
        format!("'{}'", text)
    }
}

/// The documents of one table, by name without the extension, in file-name order as the Python
/// listed the directory.
fn documents(table: &[(&'static str, &'static str)]) -> Vec<(String, &'static str)> {
    let mut found: Vec<(String, &'static str)> = table
        .iter()
        .map(|(file, text)| (file.trim_end_matches(".md").to_string(), *text))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

pub fn cmd_playbook(args: &Args) -> Result<i32> {
    let found = documents(data::PLAYBOOKS);
    let own = methods::pages_in(&paths::home());
    let wanted = args.first("");
    let list = |name: &str, title: &str, when: &str| {
        say(&format!("  {name:<24} {title}"));
        if !when.is_empty() {
            say(&format!("  {:<24} when: {}", "", util::truncate(when, 110)));
        }
    };
    if wanted.is_empty() {
        say("Engineering playbooks — load the one that fits before you start (`harness playbook <name>`):");
        for (name, text) in &found {
            let (meta, _body) = front_matter(text);
            let word = |key: &str| meta.get(key).map(String::as_str).unwrap_or("");
            list(name, word("title"), word("load_when"));
        }
        if !own.is_empty() {
            say("Your own, and what others passed on to you:");
        }
        for page in &own {
            let from = if page.giver().is_empty() {
                String::new()
            } else {
                format!(" (from {})", page.giver())
            };
            list(&page.name, &format!("{}{from}", page.title), &page.when);
        }
        return Ok(EXIT_OK);
    }
    // The engineer's own first: a later harness may ship a page of the same name.
    let mut names: Vec<&str> = own
        .iter()
        .map(|page| page.name.as_str())
        .chain(found.iter().map(|(name, _)| name.as_str()))
        .collect();
    names.sort_unstable();
    names.dedup();
    let exact: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| *name == wanted)
        .collect();
    let matches: Vec<&str> = if exact.is_empty() {
        names
            .iter()
            .copied()
            .filter(|name| name.contains(wanted.as_str()))
            .collect()
    } else {
        exact
    };
    if matches.len() != 1 {
        bail!("no playbook {} (have: {})", repr(&wanted), names.join(", "));
    }
    if let Some(page) = own.iter().find(|page| page.name == matches[0]) {
        methods::opened(super::maybe_project().as_ref(), &page.name);
        if !page.giver().is_empty() {
            say(&format!("Passed on by {}.\n", page.giver()));
        }
        say(&page.text);
        return Ok(EXIT_OK);
    }
    let text = found
        .iter()
        .find(|(name, _)| name == matches[0])
        .map(|(_, text)| *text)
        .unwrap_or_default();
    say(front_matter(text).1.trim_end_matches('\n'));
    Ok(EXIT_OK)
}

pub fn cmd_playbook_add(args: &Args) -> Result<i32> {
    let file = paths::expand_user(args.opt("file"));
    let text = std::fs::read_to_string(&file)
        .map_err(|error| crate::util::HarnessError::new(format!("{}: {error}", file.display())))?;
    let page = methods::add(&args.first(""), &text, args.opt("title"), args.opt("when"))?;
    say(&format!(
        "Kept as {}: `harness playbook {}`. It is listed with when to load it.",
        page.name, page.name
    ));
    Ok(EXIT_OK)
}

pub fn cmd_playbook_rm(args: &Args) -> Result<i32> {
    methods::remove(&args.first(""))?;
    say(&format!("Removed {}.", args.first("")));
    Ok(EXIT_OK)
}

pub fn cmd_playbook_share(args: &Args) -> Result<i32> {
    let by = super::work::human_word(args)?;
    for line in methods::share(&args.first(""), args.opt("to"), args.opt("task"), &by)? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_playbook_shared(_args: &Args) -> Result<i32> {
    say(&methods::shared()?);
    Ok(EXIT_OK)
}

pub fn cmd_playbook_withdraw(args: &Args) -> Result<i32> {
    for line in methods::withdraw(&args.first(""))? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_skill_list(_args: &Args) -> Result<i32> {
    say(&skills::list()?);
    Ok(EXIT_OK)
}

pub fn cmd_skill_show(args: &Args) -> Result<i32> {
    say(&skills::show(&args.first(""))?);
    Ok(EXIT_OK)
}

pub fn cmd_skill_accept(args: &Args) -> Result<i32> {
    let by = super::work::human_word(args)?;
    for line in skills::accept(&args.first(""), &by)? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_skill_share(args: &Args) -> Result<i32> {
    let by = super::work::human_word(args)?;
    for line in skills::share(&args.first(""), args.opt("to"), args.opt("task"), &by)? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_skill_shared(_args: &Args) -> Result<i32> {
    say(&skills::shared()?);
    Ok(EXIT_OK)
}

pub fn cmd_skill_withdraw(args: &Args) -> Result<i32> {
    for line in skills::withdraw(&args.first(""))? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_exchange_join(args: &Args) -> Result<i32> {
    let by = super::work::human_word(args)?;
    for line in exchange::join(&args.first(""), args.opt("as"), &by)? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_exchange_sync(_args: &Args) -> Result<i32> {
    for line in exchange::sync()? {
        say(&line);
    }
    if crate::team::State::joined(&crate::paths::home()) {
        crate::commands::team::nudge();
    }
    Ok(EXIT_OK)
}

pub fn cmd_exchange_list(_args: &Args) -> Result<i32> {
    say(&exchange::list()?);
    Ok(EXIT_OK)
}

pub fn cmd_exchange_leave(_args: &Args) -> Result<i32> {
    for line in exchange::leave()? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_template(args: &Args) -> Result<i32> {
    let found = documents(data::TEMPLATES);
    let wanted = args.first("");
    if wanted.is_empty() {
        say("Templates (`harness template <name>`):");
        for (name, text) in &found {
            // A template may open with front matter for tools to read; the list shows its heading.
            let (_meta, body) = front_matter(text);
            let first = body
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("")
                .trim_start_matches(['#', ' '])
                .trim();
            say(&format!("  {:<14} {}", name, first));
        }
        return Ok(EXIT_OK);
    }
    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    let Some((_, text)) = found.iter().find(|(name, _)| name.as_str() == wanted) else {
        bail!("no template {} (have: {})", repr(&wanted), names.join(", "));
    };
    say(text.trim_end_matches('\n'));
    Ok(EXIT_OK)
}

/// The commands of this file, by the path typed on the command line; `None` when it is another
/// file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "playbook" => cmd_playbook,
        "skill list" => cmd_skill_list,
        "skill show" => cmd_skill_show,
        "skill accept" => cmd_skill_accept,
        "skill share" => cmd_skill_share,
        "skill shared" => cmd_skill_shared,
        "skill withdraw" => cmd_skill_withdraw,
        "exchange join" => cmd_exchange_join,
        "exchange sync" => cmd_exchange_sync,
        "exchange list" => cmd_exchange_list,
        "exchange leave" => cmd_exchange_leave,
        "playbook add" => cmd_playbook_add,
        "playbook rm" => cmd_playbook_rm,
        "playbook share" => cmd_playbook_share,
        "playbook shared" => cmd_playbook_shared,
        "playbook withdraw" => cmd_playbook_withdraw,
        "template" => cmd_template,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{capture, Capture};
    use crate::testutil::Home;

    fn out_of(cell: &Capture) -> String {
        cell.borrow().lines().join("\n")
    }

    // tests/test_docs.py::PlaybooksAndTemplatesTest

    #[test]
    fn test_every_playbook_is_listed_and_prints() {
        let _home = Home::new("playbooks-");
        let (cell, held) = capture();
        let result = cmd_playbook(&Args::new("playbook"));
        drop(held);
        result.unwrap();
        let listing = out_of(&cell);
        for (name, text) in documents(data::PLAYBOOKS) {
            assert!(
                listing.contains(&format!("\n  {name:<24} "))
                    || listing.starts_with(&format!("  {name:<24} ")),
                "{name} is listed: {listing}"
            );
            let (result, cell) = {
                let (cell, held) = capture();
                let result = cmd_playbook(&Args {
                    positionals: vec![name.clone()],
                    ..Args::new("playbook")
                });
                drop(held);
                (result, cell)
            };
            result.unwrap();
            let (_meta, body) = front_matter(text);
            assert_eq!(out_of(&cell), body.trim_end_matches('\n'), "{name}");
        }
    }

    #[test]
    fn test_a_playbook_can_be_found_by_a_word_from_its_title() {
        let _home = Home::new("playbooks-");
        let (cell, held) = capture();
        let result = cmd_playbook(&Args {
            positionals: vec!["rca".to_string()],
            ..Args::new("playbook")
        });
        drop(held);
        result.unwrap();
        assert!(out_of(&cell).to_lowercase().contains("root cause"));
    }

    #[test]
    fn test_an_unknown_playbook_lists_the_ones_that_exist() {
        let _home = Home::new("playbooks-");
        let (cell, held) = capture();
        let result = cmd_playbook(&Args {
            positionals: vec!["astrology".to_string()],
            ..Args::new("playbook")
        });
        drop(held);
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(out_of(&cell).is_empty());
        let names: Vec<String> = documents(data::PLAYBOOKS)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            error.message,
            format!("no playbook 'astrology' (have: {})", names.join(", "))
        );
    }

    #[test]
    fn test_every_template_is_listed_and_prints() {
        let (cell, held) = capture();
        let result = cmd_template(&Args::new("template"));
        drop(held);
        result.unwrap();
        let listing = out_of(&cell);
        for (name, text) in documents(data::TEMPLATES) {
            assert!(
                listing.contains(&format!("  {name:<14} ")),
                "{name}: {listing}"
            );
            let (cell, held) = capture();
            let result = cmd_template(&Args {
                positionals: vec![name.clone()],
                ..Args::new("template")
            });
            drop(held);
            result.unwrap();
            assert_eq!(out_of(&cell), text.trim_end_matches('\n'), "{name}");
        }
    }

    #[test]
    fn an_unknown_template_says_which_there_are() {
        let (cell, held) = capture();
        let result = cmd_template(&Args {
            positionals: vec!["sonnet".to_string()],
            ..Args::new("template")
        });
        drop(held);
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(out_of(&cell).is_empty());
        assert_eq!(
            error.message,
            "no template 'sonnet' (have: adr, context-brief, design, pack-domain, pack-repo, pack-stack, rca, status, task-brief, task-recall-bridge, test-plan, test-report)"
        );
    }
}
