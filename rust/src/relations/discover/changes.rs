//! Changed lines are leads for the agent. Merely editing a field cannot establish
//! that a consumer broke, and finding nothing here cannot establish compatibility.
use super::*;

const LIMIT: usize = 2 * 1024 * 1024;
const FILES: usize = 64;

fn eligible(path: &str) -> bool {
    if !relative(path) {
        return false;
    }
    let extension = path.rsplit('.').next().unwrap_or_default();
    matches!(
        extension,
        "md" | "rst"
            | "txt"
            | "go"
            | "rs"
            | "py"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "java"
            | "kt"
            | "swift"
            | "json"
            | "yaml"
            | "yml"
            | "proto"
            | "thrift"
            | "graphql"
            | "graphqls"
            | "avsc"
            | "idl"
            | "toml"
            | "mod"
    )
}

fn local_git(root: &Path, args: &[&str]) -> Option<String> {
    let (code, out, _) = util::git_timed(
        root,
        args,
        Duration::from_secs(3),
        &[("GIT_NO_LAZY_FETCH".into(), "1".into())],
    );
    (code == 0 && out.len() <= LIMIT).then_some(out)
}

fn changes(root: &Path, task: &Task) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    let base = match task.base.as_str() {
        "" | "HEAD" => "HEAD",
        s if (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()) => s,
        _ => return result,
    };
    let mut args = vec![
        "-c",
        "core.fsmonitor=false",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--ignore-submodules=all",
        "--relative",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ];
    let mut stat = args.clone();
    stat.extend(["--numstat", "-z", base, "--", "."]);
    let Some(stats) = local_git(root, &stat) else {
        return result;
    };
    let mut lines = 0;
    let mut files = Vec::new();
    for record in stats.split('\0') {
        let mut cols = record.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (cols.next(), cols.next(), cols.next())
        else {
            continue;
        };
        let (Ok(a), Ok(d)) = (added.parse::<usize>(), deleted.parse::<usize>()) else {
            continue;
        };
        if files.len() >= FILES {
            break;
        }
        if !eligible(path) || a + d > 4096 || lines + a + d > 8192 {
            continue;
        }
        if fs::symlink_metadata(root.join(path))
            .is_ok_and(|m| !m.is_file() || m.len() > FILE_LIMIT as u64)
        {
            continue;
        }
        lines += a + d;
        files.push(path);
    }
    if files.is_empty() {
        return result;
    }
    args.extend(["-U0", base, "--"]);
    args.extend(files.iter().copied());
    let Some(diff) = local_git(root, &args) else {
        return result;
    };
    let mut current = None;
    let mut body = false;
    for line in diff.lines() {
        if let Some(header) = line.strip_prefix("diff --git a/") {
            current = header
                .split_once(" b/")
                .map(|p| p.0)
                .filter(|path| files.contains(path));
            body = false;
        } else if line.starts_with("@@ ") {
            body = true;
        } else if body && line.starts_with(['+', '-']) && line.len() <= 4096 {
            if let Some(path) = current {
                let entry = result.entry(path.to_owned()).or_insert_with(String::new);
                entry.push_str(line);
                entry.push('\n');
            }
        }
    }
    result
}

pub(super) fn links(scan: &mut Scan, task: &Task) {
    for (path, text) in changes(&scan.root, task) {
        let evidence = format!("{path}@{}", util::digest(&text, 24));
        let component = path.rsplit_once('/').map_or("", |p| p.0);
        for line in text.lines().filter_map(|s| s.strip_prefix('+')) {
            scan.links(line, &evidence, component);
        }
    }
}

pub(super) fn fields(line: &str) -> impl Iterator<Item = &str> {
    static RESOURCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?-u)(?:^|[\s{,(])(?:["']?([A-Za-z_][\w.-]{0,99})["']?\??\s*:|[\w.<>]+\s+([A-Za-z_][\w]{0,99})\s*=\s*\d+\s*;)|(?:json|xml|yaml):"([A-Za-z_][\w.-]{0,99})[",]|(?:^|["'\s])(/[a-zA-Z0-9_/:{}.-]{1,180})["'\s:]"#).unwrap()
    });
    RESOURCE
        .captures_iter(line)
        .filter_map(|m| m.iter().skip(1).flatten().next().map(|s| s.as_str()))
}

/// Only resource names leave this function. Ignore documentation, tests and lines
/// moved verbatim. Keep changes to a field's type even when its name is unchanged.
pub(crate) fn changed_contracts(project: &Project, task: &Task) -> Vec<(String, String)> {
    let mut out = BTreeSet::new();
    for (path, text) in changes(&project.root, task) {
        if matches!(
            path.rsplit('.').next(),
            Some("md" | "rst" | "txt" | "toml" | "mod")
        ) || crate::loosened::is_test(&path)
        {
            continue;
        }
        let mut counts = BTreeMap::<&str, i32>::new();
        for line in text.lines() {
            let raw = line[1..].trim();
            if raw.starts_with("//") || raw.starts_with('#') || raw.starts_with("/*") {
                continue;
            }
            *counts.entry(raw).or_default() += if line.starts_with('+') { 1 } else { -1 };
        }
        for (raw, count) in counts {
            if count == 0 {
                continue;
            }
            for name in fields(raw) {
                out.insert((path.clone(), name.to_owned()));
                if out.len() >= 512 {
                    return out.into_iter().collect();
                }
            }
        }
    }
    out.into_iter().collect()
}
