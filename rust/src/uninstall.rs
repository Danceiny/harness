//! Machine-wide removal. Preflight before writing and remove the binary last.
mod install;
mod projects;
mod runtime;

use crate::util::Result;
use crate::{auth, bail, cli::Args, integrations, leases, machine, paths, util};
use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::Path,
};

fn wiring(dry: bool) -> Result<()> {
    // Include tools no longer on PATH.
    let names: Vec<_> = integrations::TOOLS.iter().map(|tool| tool.name).collect();
    for row in integrations::plan(&names, "user", None)? {
        for action in row.actions {
            if !action.removable()? {
                continue;
            }
            action.state()?;
            let why = action.obstacle();
            if !why.is_empty() {
                bail!("{}: {}", action.title(), why)
            }
            if dry {
                println!("Restore {}", action.title());
            } else {
                println!("{}", action.remove()?);
                if action.removable()? {
                    bail!("still installed: {}", action.title())
                }
            }
        }
    }
    Ok(())
}

fn check_tree(path: &Path) -> Result<()> {
    if path.join(".git").try_exists()? {
        bail!("protected checkout: {}", path.display())
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            check_tree(&entry.path())?;
        }
    }
    Ok(())
}

// Never recursively remove a user-supplied HARNESS_HOME.
fn data(home: &Path, keep: bool, dry: bool) -> Result<()> {
    if home.is_symlink()
        || !home.is_absolute()
        || home
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("unsafe HARNESS_HOME: {}", home.display())
    }
    if !home.try_exists()? {
        return Ok(());
    }
    let root = home.canonicalize()?;
    if root.parent().is_none()
        || util::realpath(&paths::user_home()).starts_with(&root)
        || root.join(".git").try_exists()?
    {
        bail!("refusing to remove data from {}", home.display())
    }
    let engineers = home.join(machine::ENGINEERS);
    let roster = home.join(machine::ROSTER);
    if engineers.is_symlink() || roster.is_symlink() {
        bail!("linked machine data in {}", home.display())
    }
    let mut targets = Vec::new();
    if engineers.try_exists()? {
        for item in fs::read_dir(&engineers)? {
            let item = item?;
            let dir = item.path();
            let identity = dir.join("engineer.toml");
            if !item.file_type()?.is_dir() || identity.is_symlink() || !identity.is_file() {
                bail!("unrecognized engineer directory: {}", dir.display())
            }
            machine::check_name(&item.file_name().to_string_lossy())?;
            if keep {
                println!("Keep {}", dir.display());
                continue;
            }
            if crate::config::identity_in(&dir)?.id.is_empty()
                || std::env::current_exe()?.starts_with(dir.canonicalize()?)
            {
                bail!("cannot safely remove {}", dir.display())
            }
            check_tree(&dir)?;
            println!("Remove engineer data {}", dir.display());
            targets.push(dir);
        }
    }
    runtime::clean(home, dry)?;
    if keep {
        return Ok(());
    }
    for entry in fs::read_dir(home)? {
        let path = entry?.path();
        if path != engineers
            && path != roster
            && !path.ends_with("resources-v1")
            && !path.ends_with("drive-owners")
        {
            println!("Keep unrecognized path {}", path.display());
        }
    }
    if roster.try_exists()? && !roster.is_file() {
        bail!("invalid roster {}", roster.display())
    }
    if roster.try_exists()? {
        let config = machine::load_roster()?;
        if config.default.is_none() && config.route.is_empty() {
            bail!("unrecognized roster {}", roster.display())
        }
        println!("Remove roster {}", roster.display());
    }
    if dry {
        return Ok(());
    }
    for dir in targets {
        fs::remove_dir_all(&dir)?;
    }
    if engineers.try_exists()? {
        fs::remove_dir(&engineers)?;
    }
    if roster.try_exists()? {
        fs::remove_file(roster)?;
    }
    if fs::read_dir(home)?.next().is_none() {
        fs::remove_dir(home)?;
    }
    Ok(())
}

pub(crate) fn run(args: &Args) -> Result<i32> {
    let dry = args.flag("dry_run");
    let keep = args.flag("keep_data");
    let clean = args.flag("projects");
    let legacy = std::env::var_os("HARNESS_LEGACY_UNINSTALL").is_some();
    if !dry {
        crate::commands::not_an_agent("Uninstalling harness")?;
    }
    if !dry && legacy && auth::human_channel().is_empty() {
        eprintln!("nothing was removed: run this from your own terminal");
        return Ok(util::EXIT_DENY);
    }
    let home = machine::machine_home();
    install::run(true, keep)?;
    data(&home, keep, true)?;
    leases::uninstall_services(true)?;
    if !keep {
        leases::uninstall_resources(true)?;
    }
    projects::run(clean, true)?;
    wiring(true)?;
    if dry {
        return Ok(0);
    }
    if !args.flag("yes") {
        if !io::stdin().is_terminal() {
            bail!("uninstall requires confirmation or --yes")
        }
        print!("Proceed with uninstall? [y/N] ");
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            bail!("cancelled, nothing removed")
        }
    }
    leases::uninstall_services(false)?;
    if !keep {
        leases::uninstall_resources(false)?;
    }
    wiring(false)?;
    if clean {
        projects::run(true, false)?;
    }
    data(&home, keep, false)?;
    install::run(false, keep)?;
    println!("Uninstalled harness.");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    #[test]
    fn uninstall_preserves_unrelated_files_and_blocks_unresolved_runtime_state() {
        let home = Home::new("uninstall-data-");
        let root = home.machine();
        machine::create("default", &crate::config::Identity::default(), false).unwrap();
        let foreign = root.join("notes");
        fs::write(&foreign, "personal").unwrap();
        let queue = root.join("resources-v1");
        fs::create_dir_all(queue.join("0")).unwrap();
        fs::write(queue.join("0/lock"), "").unwrap();
        fs::write(queue.join("queue.json"), r#"{"holders":{},"waiters":[1]}"#).unwrap();
        assert!(data(&root, false, true).is_err());
        fs::write(queue.join("queue.json"), r#"{"holders":{},"waiters":[]}"#).unwrap();
        data(&root, false, true).unwrap();
        assert!(queue.is_dir());
        data(&root, true, false).unwrap();
        assert!(!queue.exists());
        assert!(home.engineer().is_dir());
        let git = home.engineer().join("scratch/.git");
        fs::create_dir_all(&git).unwrap();
        assert!(data(&root, false, false).is_err());
        fs::remove_dir(git).unwrap();
        data(&root, false, false).unwrap();
        assert_eq!(fs::read_to_string(&foreign).unwrap(), "personal");
        assert!(!home.engineer().exists());
    }
}
