//! The delivery boundary is a concrete output path, never a guess based on the task title.
//! No directory walks, no model calls. Plain conversation and source links stay cheap.
use crate::{
    paths,
    tasks::{self, Task},
    util::Result,
};
use regex::Regex;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

fn decode(raw: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b)
        }
    }
    String::from_utf8(out).ok()
}

pub fn candidate(root: &Path, raw: &str) -> Option<PathBuf> {
    let raw = raw.strip_prefix("file://").unwrap_or(raw);
    let path = root.join(paths::expand_user(raw));
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let office = matches!(
        ext.as_str(),
        "pdf" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp"
    );
    if !office
        && !matches!(
            ext.as_str(),
            "md" | "txt" | "csv" | "html" | "png" | "jpeg" | "jpg" | "webp" | "mp4" | "zip"
        )
    {
        return None;
    }
    let downloads = paths::user_home().join("Downloads");
    if !path.starts_with(&downloads) && !(office && path.starts_with(root)) {
        return None;
    }
    // Never follow a link outside the output roots to fingerprint unrelated data.
    let real = std::fs::canonicalize(&path).ok()?;
    if !(real.starts_with(crate::util::realpath(&downloads))
        || office && real.starts_with(crate::util::realpath(root)))
        || !real.is_file()
    {
        return None;
    }
    Some(real)
}

pub fn links(root: &Path, text: &str) -> Vec<PathBuf> {
    if !text.contains('.') || !(text.contains('/') || text.contains("](")) {
        return vec![];
    }
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\]\(<?([^>\n]+?)>?\)(?:\s|$|[.,，。；、*|\]])|(?:^|[\s`<（：(*])((?:file://|~/|/)[^\s`<>）)]+)"#).unwrap()
    });
    let mut files = Vec::new();
    for cap in LINK.captures_iter(text) {
        let raw = cap
            .get(1)
            .or_else(|| cap.get(2))
            .unwrap()
            .as_str()
            .trim_end_matches(['.', ',', '。', '，', '；', '*']);
        let raw = raw.split('#').next().unwrap_or(raw);
        if raw.contains("://") && !raw.starts_with("file://") {
            continue;
        }
        let file = candidate(root, raw).or_else(|| {
            if !raw.contains('%') {
                return None;
            }
            candidate(root, &decode(raw)?)
        });
        if let Some(file) = file {
            if !files.contains(&file) {
                files.push(file);
            }
        }
    }
    files
}

pub fn producer(session: &str) -> String {
    let key = tasks::normalize_session(session);
    if key.is_empty() {
        "unidentified".into()
    } else {
        key
    }
}

/// Batch a reply into one write. A retry does not reset an already signed file.
pub fn require(task: &mut Task, files: &[PathBuf], session: &str) -> Result<Option<String>> {
    let session = producer(session);
    let mut gaps = Vec::new();
    let mut changed = false;
    for file in files {
        match crate::file_check::delivery(task, file) {
            Some(Ok(_)) => continue,
            Some(Err(reason)) => {
                return Ok(Some(format!(
                    "File check failed for {}: {reason}",
                    file.display()
                )))
            }
            None => {}
        }
        let (item, dirty) = tasks::require_output(task, file, &session)?;
        changed |= dirty;
        if item.status != "attested" {
            if let Some(r) = &item.review {
                gaps.push(format!(
                    "{} {} (digest {})",
                    item.id,
                    file.display(),
                    r.digest
                ));
            }
        }
    }
    if changed {
        tasks::save(task)?;
    }
    if gaps.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "Output review pending for {id}:\n{files}\nGive a separate reviewer session the original request, files and this brief.\n{brief}\nOnly after inspection the reviewer runs harness dod attest <item> --task {id} --review <digest> --evidence <observation>. Fix mismatches first. A blocker can be reported without sending files.",
        id=task.id,files=gaps.join("\n"),brief=include_str!("../data/review.txt").trim()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_concrete_outputs_in_scope_trigger() {
        let home = crate::testutil::Home::new("delivery-");
        let root = home.dir.path();
        let report = root.join("report.pdf");
        std::fs::write(&report, "report").unwrap();
        let real = std::fs::canonicalize(&report).unwrap();
        let body = format!("**[draft](report.pdf)** and `{}`", report.display());
        assert_eq!(links(root, &body), [real]);
        for message in [
            "No changes.",
            "[external](https://example.com/report.pdf)",
            "[source](rust/src/lib.rs)",
            "See [guide](README.md)",
        ] {
            assert!(links(root, message).is_empty());
        }
    }
}
