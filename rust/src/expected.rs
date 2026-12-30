//! A task can require a delivery before any producer tool has run.
//! Inference is limited to direct requests. Evaluation uses recorded facts only.
use crate::{
    bail, paths, remote,
    tasks::{self, Task},
    util::Result,
};
use regex::Regex;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub fn validate(spec: &str, policies: &remote::Policies) -> Result<()> {
    let (kind, url) = spec
        .split_once('=')
        .map_or((spec, None), |(kind, target)| (kind, Some(target)));
    if spec == "feishu:create" {
        return Ok(());
    }
    if kind == "file" {
        if !url.is_some_and(|path| {
            Path::new(path).is_absolute()
                && Path::new(path).file_name().is_some()
                && !path.contains(['\n', '\r', '\0'])
        }) {
            bail!("Expected file=/absolute/path to the deliverable");
        }
    } else {
        if !matches!(kind, "feishu" | "mail" | "ui") && !policies.contains_key(kind) {
            bail!("Unknown delivery provider: {kind}");
        }
        if let Some(url) = url {
            if remote::permalink(kind, url, policies).as_deref() != Some(url) {
                bail!("Expected a canonical HTTPS entry on an allowed host for {kind}");
            }
        }
    }
    Ok(())
}

pub fn infer(text: &str) -> Vec<String> {
    // Most turns have no delivery noun, URL or path. Skip all regex setup for those.
    if !text.contains('/')
        && !["飞书", "邮件", "前端", "页面", "网站", "站点"]
            .iter()
            .any(|n| text.contains(n))
    {
        let lower = text.to_ascii_lowercase();
        if !["feishu", "lark", "mail", "ui", "frontend", "site"]
            .iter()
            .any(|n| lower.contains(n))
        {
            return Vec::new();
        }
    }
    // Anchor on an action to distinguish a request from discussion of a workflow.
    static ACTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)^(?:请|麻烦|帮我|给我|直接|务必|尽快|再|并|然后|同时|please\s+|and\s+|then\s+|\s)*(?:把.{1,20}?)?(?P<verb>开一个|开一份|建一个|建一份|创建|新建|生成|更新|修改|写入|同步到|发布到|发送|发出|寄出|发一封|上线|发布|部署|交付|导出|保存|另存为|输出|(?:create|write|update|publish|send|deploy|deliver|save|export)\b)"
    ).unwrap()
    });
    static DOC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)飞书(?:云)?文档|\b(?:lark|feishu) docs?\b|\b(?:lark|feishu) document\b")
            .unwrap()
    });
    static MAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)邮件|\be-?mail\b").unwrap());
    static UI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^\s*(?:(?:the|a|an|our|new|updated|preview|production|staging)\s+|这个|新版|新的|线上|预览|该)*(?:前端|页面|网站|站点|ui(?:$|[^a-z])|(?:frontend|site|website)\b)",
        )
        .unwrap()
    });
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"https://[a-zA-Z0-9.-]+(?:/[a-zA-Z0-9._~/#%-]*)?").unwrap());
    static FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:^|[\s到为至：:\x60"'])(~?/[^\s\x60"'<>，。；、)）]+)"#).unwrap()
    });
    let mut out = Vec::new();
    for part in text.split(['\n', '。', '，', ',', '；', ';', '！', '!', '、']) {
        let part = part.trim_start_matches([' ', '-', '*']);
        let Some(action) = ACTION.captures(part) else {
            continue;
        };
        if part.trim_end().ends_with(['?', '？'])
            || [
                "如何",
                "流程",
                "示例",
                "教程",
                "功能",
                "逻辑",
                "测试用例",
                "不要",
                "无需",
                "不需要",
                "草稿",
                "draft",
                "example ",
                "workflow",
            ]
            .iter()
            .any(|w| part.contains(w))
        {
            continue;
        }
        let verb = action["verb"].to_ascii_lowercase();
        let targets: Vec<_> = LINK
            .find_iter(part)
            .map(|m| m.as_str().trim_end_matches('.'))
            .collect();
        if matches!(
            verb.as_str(),
            "开一个" | "开一份" | "建一个" | "建一份" | "创建" | "新建" | "create"
        ) && DOC.is_match(part)
        {
            out.push("feishu:create".to_string());
            continue;
        }
        let kind = match verb.as_str() {
            "发送" | "发出" | "寄出" | "发一封" | "send" if MAIL.is_match(part) => {
                Some("mail")
            }
            "上线" | "发布" | "部署" | "deploy" | "publish"
                if UI.is_match(&part[action.get(0).unwrap().end()..]) =>
            {
                Some("ui")
            }
            "创建" | "新建" | "生成" | "更新" | "修改" | "写入" | "同步到" | "发布到"
            | "create" | "update" | "write" | "publish"
                if DOC.is_match(part)
                    || targets.iter().any(|url| {
                        remote::permalink("feishu", url, &Default::default()).is_some()
                    }) =>
            {
                Some("feishu")
            }
            _ => None,
        };
        if let Some(kind) = kind {
            let mut exact = false;
            if kind != "mail" {
                for url in &targets {
                    if let Some(url) = remote::permalink(kind, url, &Default::default()) {
                        out.push(format!("{kind}={url}"));
                        exact = true;
                    }
                }
            }
            if !exact {
                out.push(kind.into());
            }
        }
        if matches!(
            verb.as_str(),
            "生成"
                | "创建"
                | "交付"
                | "导出"
                | "保存"
                | "另存为"
                | "输出"
                | "写入"
                | "deliver"
                | "export"
                | "save"
                | "write"
                | "create"
        ) {
            for path in FILE.captures_iter(part) {
                if path[1].starts_with("//") {
                    continue;
                }
                let path = paths::expand_user(path[1].trim_end_matches('.'));
                if path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "pdf"
                            | "docx"
                            | "xlsx"
                            | "pptx"
                            | "odt"
                            | "ods"
                            | "odp"
                            | "md"
                            | "txt"
                            | "csv"
                            | "html"
                            | "png"
                            | "jpeg"
                            | "jpg"
                            | "webp"
                            | "mp4"
                            | "zip"
                    )
                }) {
                    out.push(format!("file={}", path.display()));
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn file(spec: &str) -> Option<PathBuf> {
    let path = Path::new(spec.strip_prefix("file=")?);
    if !path.is_absolute() {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    path.canonicalize().ok()
}

pub fn baseline(spec: &str) -> Option<String> {
    let path = file(spec)?;
    tasks::snapshot(Path::new(""), path.to_str()?).ok()
}

pub fn files(task: &Task) -> Vec<PathBuf> {
    task.expected.iter().filter_map(|spec| file(spec)).collect()
}

fn gap(task: &Task, spec: &str) -> Option<String> {
    if spec.starts_with("file=") {
        let Some(path) = file(spec) else {
            return Some(format!("Missing or empty output: {spec}"));
        };
        if let Some(before) = task.expected_baselines.get(spec) {
            if baseline(spec).is_none_or(|current| current == *before) {
                return Some(format!("Output has not changed since the request: {spec}"));
            }
        }
        if let Some(verdict) = crate::file_check::delivery(task, &path) {
            return verdict.err();
        }
        let signed = task.dod.iter().filter_map(|i| i.review.as_ref()).any(|r| {
            !r.producer.is_empty()
                && Path::new(&r.file) == path
                && tasks::signed_output(task, &path, &r.producer)
        });
        return (!signed).then(|| format!("Current file needs independent review: {spec}"));
    }
    let (provider, target) = spec
        .split_once('=')
        .map_or((spec, None), |(p, url)| (p, Some(url)));
    let create = provider == "feishu:create";
    let provider = if create { "feishu" } else { provider };
    let written = task.outputs.values().any(|item| {
        (!create || item.created_here)
            && item.source == "tool"
            && item.provider == provider
            && !item.url.is_empty()
            && target.is_none_or(|url| item.url == url)
    });
    (!written).then(|| format!(
        "Missing successful write receipt for {spec}. A link or read alone cannot prove a write. Check the operation before retrying."
    ))
}

pub fn gaps(task: &Task) -> Vec<String> {
    task.expected
        .iter()
        .filter_map(|spec| gap(task, spec))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::fs;

    #[test]
    fn expected_direct_requests_only() {
        assert_eq!(infer("开一个飞书文档，把报告贴进去。"), ["feishu:create"]);
        for ordinary in [
            "你到飞书文档看一下",
            "如何更新飞书文档？",
            "不要更新飞书文档",
            "修复发送邮件的问题",
            "更新飞书文档的测试用例",
            "发布流程优化",
            "Publish release notes with the site gate green",
            "Publish notes on the website",
            "发布文章到网站",
            "Create a draft email",
            "Review the deployment workflow",
            "Do not deploy the site",
            "Write tests for https://app.example.org/guide.pdf",
            "普通问答",
            "Read /tmp/report.pdf",
        ] {
            assert!(infer(ordinary).is_empty(), "{ordinary}");
        }
        assert_eq!(
            infer("请更新飞书文档，发送邮件，然后上线页面"),
            ["feishu", "mail", "ui"]
        );
        assert_eq!(
            infer("Update the Lark doc https://tenant.feishu.cn/docx/Test?token=secret"),
            ["feishu=https://tenant.feishu.cn/docx/Test"]
        );
        assert_eq!(
            infer("Deploy the site to https://preview.example.org/app"),
            ["ui=https://preview.example.org/app"]
        );
        assert_eq!(
            infer("生成报告，保存到 /tmp/report.pdf"),
            ["file=/tmp/report.pdf"]
        );
    }

    #[test]
    fn expected_rejects_unknown_providers_and_unsafe_targets() {
        let policies = remote::Policies::new();
        for bad in [
            "file",
            "file=report.pdf",
            "foo",
            "ui=",
            "feishu=https://feishu.cn.evil/docx/x",
            "feishu=https://tenant.feishu.cn/docx/x?secret",
        ] {
            assert!(validate(bad, &policies).is_err(), "{bad}");
        }
        for good in [
            "file=/tmp/final report.pdf",
            "feishu",
            "mail",
            "ui=https://app.example.org/live",
        ] {
            validate(good, &policies).unwrap();
        }
    }

    #[test]
    fn expected_write_is_target_specific() {
        let policies = remote::Policies::new();
        let mut task = Task::default();
        let doc = "https://tenant.feishu.cn/docx/A";
        task.expected.push(format!("feishu={doc}"));
        assert_eq!(gaps(&task).len(), 1);
        for (source, url, read, missing) in [
            ("manual", doc, false, 1),
            ("tool", doc, true, 1),
            ("tool", "https://tenant.feishu.cn/docx/AB", false, 1),
            ("tool", doc, false, 0),
        ] {
            remote::register(
                &mut task.outputs,
                &policies,
                "feishu",
                url,
                source,
                Some("7".into()),
                read,
            )
            .unwrap();
            assert_eq!(gaps(&task).len(), missing);
        }
        task.expected = vec!["feishu:create".into()];
        assert_eq!(gaps(&task).len(), 1);
        for source in ["create", "tool"] {
            remote::register(
                &mut task.outputs,
                &policies,
                "feishu",
                doc,
                source,
                None,
                false,
            )
            .unwrap();
            assert!(gaps(&task).is_empty());
        }
    }

    #[test]
    fn expected_local_requires_changed_nonempty_content_and_current_independent_review() {
        let home = Home::new("expected-");
        let root = home.dir.path().canonicalize().unwrap();
        let path = root.join("report.pdf");
        let spec = format!("file={}", path.display());
        let mut task = Task::default();
        task.root = root.display().to_string();
        task.expected.push(spec.clone());
        assert_eq!(gaps(&task).len(), 1);
        fs::write(&path, "").unwrap();
        assert!(files(&task).is_empty());
        assert_eq!(gaps(&task).len(), 1);
        fs::write(&path, "old").unwrap();
        task.expected_baselines
            .insert(spec.clone(), baseline(&spec).unwrap());
        let sign = |task: &mut Task, reviewer: &str| {
            tasks::require_output(task, &path, "writer").unwrap();
            let item = task.dod.last_mut().unwrap();
            item.status = "attested".into();
            item.review.as_mut().unwrap().reviewer = reviewer.into();
        };
        sign(&mut task, "reader");
        assert_eq!(gaps(&task).len(), 1);
        fs::write(&path, "new").unwrap();
        sign(&mut task, "writer");
        assert_eq!(gaps(&task).len(), 1);
        sign(&mut task, "reader");
        assert!(gaps(&task).is_empty());
        fs::write(&path, "changed again").unwrap();
        assert_eq!(gaps(&task).len(), 1);
    }
}
