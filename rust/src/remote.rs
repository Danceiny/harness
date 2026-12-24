//! Remote delivery is passive. Hosts report successful operations. No network,
//! shell execution, body, recipient, or credentials are needed at Stop.
use crate::{
    bail,
    util::{self, Result},
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Provider {
    pub hosts: Vec<String>,
    pub writes: Vec<String>,
    pub reads: Vec<String>,
    pub require_readback: bool,
}
pub type Policies = BTreeMap<String, Provider>;
pub type Catalog = BTreeMap<String, Output>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub provider: String,
    pub url: String,
    pub source: String,
    #[serde(default)]
    pub created_here: bool,
    pub recorded: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub read_back: bool,
}

impl Output {
    pub fn required(&self, policies: &Policies) -> bool {
        policies
            .get(&self.provider)
            .is_some_and(|p| p.require_readback)
    }
    pub fn line(&self) -> String {
        if self.url.is_empty() {
            return format!("{} entry missing. Register a stable link with harness task output or report the missing entry as blocked. Do not repeat the write.",self.provider);
        }
        let status = if self.read_back {
            "read back"
        } else {
            "not read back"
        };
        format!("[{}]({}) ({})", self.provider, self.url, status)
    }
}

pub fn validate(policies: &Policies) -> Result<()> {
    let mut tools = std::collections::HashSet::new();
    for (name, p) in policies {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || (p.hosts.is_empty() && !matches!(name.as_str(), "feishu" | "mail" | "ui"))
        {
            bail!("delivery provider needs a simple name and allowed hosts: {name}");
        }
        for tool in p.writes.iter().chain(&p.reads) {
            if tool.trim().is_empty() || !tools.insert(tool) {
                bail!("empty or ambiguous delivery tool: {tool}");
            }
        }
    }
    Ok(())
}

fn domain(host: &str, base: &str) -> bool {
    host == base || host.strip_suffix(base).is_some_and(|s| s.ends_with('.'))
}

// Only stable HTTPS permalinks. Never save signed query strings or userinfo.
// Gmail and hash routers use the fragment as the actual route.
pub(crate) fn permalink(provider: &str, raw: &str, policies: &Policies) -> Option<String> {
    let raw = raw.strip_prefix("https://")?;
    let (host, path) = raw.split_once('/').unwrap_or((raw, ""));
    let host = host.to_ascii_lowercase();
    if host.len() > 253
        || !host.contains('.')
        || !host.split('.').all(|s| {
            !s.is_empty()
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    let hosts = policies
        .get(provider)
        .map(|p| p.hosts.as_slice())
        .unwrap_or_default();
    if !hosts.is_empty() && !hosts.contains(&host) {
        return None;
    }
    if provider != "feishu" && path.contains('?') {
        return None;
    }
    let path = path.split('?').next()?.trim_end_matches('/');
    if path.len() > 1024
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_.~#%".contains(&b))
        || path.split('/').any(|p| matches!(p, "." | ".."))
    {
        return None;
    }
    let lark = ["feishu.cn", "larksuite.com", "larkoffice.com"]
        .iter()
        .any(|base| domain(&host, base));
    let path = match provider {
        "feishu" if lark => {
            let path = path.split('#').next()?;
            let (kind, id) = path.split_once('/')?;
            if !matches!(kind, "docx" | "docs" | "wiki" | "sheets" | "base" | "doc")
                || id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            {
                return None;
            }
            path
        }
        "feishu" => return None,
        "mail" => {
            if hosts.is_empty()
                && !matches!(
                    host.as_str(),
                    "mail.google.com"
                        | "outlook.office.com"
                        | "outlook.office365.com"
                        | "outlook.live.com"
                )
            {
                return None;
            }
            if path.is_empty() {
                return None;
            }
            if host == "mail.google.com" {
                let (_, route) = path.split_once('#')?;
                let (_, id) = route.rsplit_once('/')?;
                if id.is_empty() {
                    return None;
                }
            } else if hosts.is_empty() && !path.contains("/id/") {
                return None;
            }
            path
        }
        "ui" => {
            if hosts.is_empty()
                && (lark
                    || matches!(
                        host.as_str(),
                        "github.com" | "mail.google.com" | "figma.com" | "www.figma.com"
                    ))
            {
                return None;
            }
            path
        }
        _ if !hosts.is_empty() => path,
        _ => return None,
    };
    Some(format!("https://{host}/{path}"))
}

pub fn register(
    catalog: &mut Catalog,
    policies: &Policies,
    kind: &str,
    url: &str,
    source: &str,
    revision: Option<String>,
    read: bool,
) -> Result<bool> {
    let url=match permalink(kind,url,policies){
        Some(url)=>url,
        None if matches!(source,"tool"|"create") && !read=>String::new(),
        None=>bail!("Supply a stable HTTPS entry for {kind} on an allowed host. Do not use a temporary access link."),
    };
    let key = util::digest(&format!("{kind}\n{url}"), 64);
    if read {
        let Some(item) = catalog.get_mut(&key) else {
            return Ok(false);
        };
        if item.revision.is_none() || item.revision != revision {
            item.read_back = false;
            return Ok(true);
        }
        item.read_back = true;
    } else {
        if source == "manual" {
            catalog.retain(|_, o| o.provider != kind || !o.url.is_empty());
            if let Some(old) = catalog.get(&key) {
                if old.source != "manual" || revision.is_none() || old.revision == revision {
                    return Ok(true);
                }
            }
        }
        let created_here =
            source == "create" || catalog.get(&key).is_some_and(|old| old.created_here);
        catalog.insert(
            key,
            Output {
                provider: kind.into(),
                url,
                created_here,
                source: if source == "create" { "tool" } else { source }.into(),
                recorded: util::iso(util::now()),
                revision,
                read_back: false,
            },
        );
    }
    Ok(true)
}

pub fn revision(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > 128 {
        return None;
    }
    Some(
        raw.parse::<u64>()
            .map(|n| n.to_string())
            .unwrap_or_else(|_| util::digest(raw, 64)),
    )
}

pub struct Event {
    pub create: bool,
    pub provider: String,
    pub read: bool,
    pub url: String,
    pub revision: Option<String>,
}

fn payload(value: &Value) -> Option<Value> {
    if let Some(stdout) = value
        .get("stdout")
        .and_then(Value::as_str)
        .or_else(|| value.as_str())
    {
        if stdout.len() > 1_048_576 {
            return None;
        }
        // Some CLI pipelines append human-readable diagnostics after the receipt.
        let mut stream = serde_json::Deserializer::from_str(stdout).into_iter::<Value>();
        let first = stream.next()?.ok()?;
        if stream.next().is_some_and(|v| v.is_ok()) {
            return None;
        }
        return Some(first);
    }
    if let Some(v) = value.get("structuredContent") {
        return Some(v.clone());
    }
    if let Some(t) = value.pointer("/content/0/text").and_then(Value::as_str) {
        return serde_json::from_str(t).ok();
    }
    Some(value.clone())
}

// Only the named operation and structured result count. Text in a retrieved
// document, arbitrary stdout containing a URL and --help are never receipts.
pub fn observe(policies: &Policies, tool: &str, input: &Value, response: &Value) -> Option<Event> {
    if response["isError"] == true
        || response["is_error"] == true
        || ["exit_code", "exitCode"]
            .iter()
            .any(|k| response.get(*k).is_some_and(|v| v != 0))
    {
        return None;
    }
    if matches!(
        tool,
        "mcp__codex_apps__gmail_send_email"
            | "mcp__codex_apps__gmail_send_draft"
            | "mcp__codex_apps__gmail_read_email"
    ) {
        let body = payload(response)?;
        if !body["error"].is_null() || body["ok"] == false {
            return None;
        }
        let id = body["id"].as_str().filter(|s| !s.is_empty())?;
        let thread = body["thread_id"]
            .as_str()
            .or_else(|| body["threadId"].as_str())
            .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric()));
        return Some(Event {
            create: false,
            provider: "mail".into(),
            read: tool.ends_with("read_email"),
            url: thread
                .map(|t| format!("https://mail.google.com/mail/#all/{t}"))
                .unwrap_or_default(),
            revision: revision(id),
        });
    }
    let mut create = false;
    let (provider, read) = if let Some(pair) = policies.iter().find_map(|(name, p)| {
        if p.writes.iter().any(|t| t == tool) {
            Some((name.as_str(), false))
        } else if p.reads.iter().any(|t| t == tool) {
            Some((name.as_str(), true))
        } else {
            None
        }
    }) {
        pair
    } else if matches!(tool, "Bash" | "shell" | "exec_command") {
        let cmd = input
            .get("command")
            .or_else(|| input.get("cmd"))?
            .as_str()?;
        if !cmd.contains("lark-cli") || cmd.contains("--help") || cmd.contains("--dry-run") {
            return None;
        }
        static OP: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:^|[;&|\n])\s*lark-cli\s+docs\s+\+(create|update|fetch)\b").unwrap()
        });
        let mut ops = OP.captures_iter(cmd);
        let action = ops.next()?;
        if ops.next().is_some() {
            return None;
        }
        create = &action[1] == "create";
        ("feishu", &action[1] == "fetch")
    } else {
        return None;
    };
    let body = payload(response)?;
    if body["ok"] != true || !body["error"].is_null() {
        return None;
    }
    let target = body.pointer("/data/document").unwrap_or(&body);
    let url = target["url"].as_str().unwrap_or_default();
    let revision = target["revision_id"]
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| target["revision_id"].as_str().and_then(revision));
    Some(Event {
        create,
        provider: provider.into(),
        url: url.into(),
        revision,
        read,
    })
}

fn claims(message: &str) -> Vec<&'static str> {
    if !message.contains('已')
        && !message.contains('了')
        && !message
            .bytes()
            .any(|b| matches!(b, b'd' | b'D' | b't' | b'T'))
    {
        return vec![];
    }
    static RULES: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
        [
        ("feishu",r"(?i)(?:飞书(?:云)?文档.{0,10}(?:已(?:经)?(?:创建|更新|修改|写入|补充)|更新了)|已(?:经)?.{0,5}(?:创建|更新|修改|写入|补充|同步).{0,12}飞书(?:云)?文档|(?:created|updated) (?:the )?(?:feishu|lark) doc|(?:feishu|lark) doc(?:ument)? (?:was |has been )?(?:created|updated))"),
        ("mail",r"(?i)(?:邮件.{0,5}已(?:经)?(?:发送|发出|寄出)|已(?:经)?(?:发送|发出|寄出).{0,8}邮件|sent (?:the |an )?email|email (?:was |has been )?sent)"),
        ("ui",r"(?i)(?:(?:页面|前端|站点|网站|UI).{0,6}已(?:经)?(?:上线|部署|发布)|已(?:经)?(?:上线|部署|发布).{0,6}(?:页面|前端|站点|网站|UI)|(?:deployed|published) (?:the )?(?:frontend|site|UI)\b)"),
    ].into_iter().map(|(k,r)|(k,Regex::new(r).unwrap())).collect()
    });
    RULES
        .iter()
        .filter_map(|(kind, rule)| {
            message
                .split(['。', '\n', '！', '；'])
                .any(|s| {
                    rule.is_match(s)
                        && ![
                            "未更新",
                            "未发送",
                            "未部署",
                            "没说",
                            "并非",
                            "没有",
                            "不要说",
                            "not sent",
                            "not updated",
                            "not deployed",
                        ]
                        .iter()
                        .any(|word| s.contains(word))
                })
                .then_some(*kind)
        })
        .collect()
}

pub fn gap(catalog: &Catalog, policies: &Policies, message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    if catalog.is_empty()
        && ![
            "飞书", "邮件", "页面", "前端", "站点", "网站", "ui", "mail", "lark", "feishu",
        ]
        .iter()
        .any(|w| lower.contains(w))
    {
        return None;
    }
    let visible = message.split('`').step_by(2).collect::<Vec<_>>().join(" ");
    let kinds = claims(&visible);
    if kinds.is_empty() && catalog.is_empty() {
        return None;
    }
    static URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"https://[A-Za-z0-9.-]+(?:/[A-Za-z0-9._~/#%-]*)?"#).unwrap());
    let has = |kind: &str, target: Option<&str>| {
        URL.find_iter(&visible).any(|m| {
            if visible[..m.start()].ends_with(['=', '/', '?', '&'])
                || visible[m.end()..].starts_with(['?', '=', '&', '@', ':'])
            {
                return false;
            }
            let raw = m.as_str().trim_end_matches('.');
            permalink(kind, raw, policies).is_some_and(|url| target.is_none_or(|want| url == want))
        })
    };
    let mut problems = Vec::new();
    // An unresolved output may be reported as blocked, never silently omitted.
    let blocked = [
        "受阻",
        "无法",
        "缺少",
        "未能",
        "未完成",
        "未核验",
        "未验证",
        "未回读",
        "blocked",
        "unverified",
        "unable",
        "missing",
        "cannot",
    ]
    .iter()
    .any(|s| lower.contains(s));
    for item in catalog.values() {
        let claimed = kinds.contains(&item.provider.as_str()) || !blocked;
        if item.url.is_empty() {
            if claimed {
                problems.push(item.line());
            }
            continue;
        }
        if !has(&item.provider, Some(&item.url)) {
            problems.push(format!("Include this entry in the reply: {}", item.line()));
        }
        if item.required(policies) && !item.read_back && claimed {
            problems.push(format!("{} requires matching readback after the latest write. Say blocked or 未核验 without claiming completion.",item.provider));
        }
    }
    for kind in kinds {
        if !catalog.values().any(|r| r.provider == kind) {
            if !has(kind, None) {
                problems.push(format!("Missing {kind} entry. Include the direct HTTPS link. If unavailable, report that limitation without claiming success."));
            } else if policies.get(kind).is_some_and(|p| p.require_readback) {
                problems.push(format!("No {kind} readback receipt. Say blocked or 未核验 without claiming completion."));
            }
        }
    }
    (!problems.is_empty()).then(|| problems.join("\n"))
}

/// Keep entries from earlier closures in this turn. A manual binding
/// replaces the same provider's unresolved placeholder in the session too.
pub fn merge(view: &mut Catalog, outputs: &Catalog) {
    view.retain(|_, o| !o.url.is_empty() || !outputs.values().any(|t| t.provider == o.provider));
    view.extend(outputs.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const DOC: &str = "https://tenant.feishu.cn/docx/A";

    #[test]
    fn remote_stop_checks_every_visible_target() {
        let mut items = Catalog::new();
        let policies = Policies::new();
        for id in ["A", "B"] {
            register(
                &mut items,
                &policies,
                "feishu",
                &format!("https://tenant.feishu.cn/docx/{id}?token=secret"),
                "tool",
                Some("7".into()),
                false,
            )
            .unwrap();
        }
        assert!(!serde_json::to_string(&items).unwrap().contains("secret"));
        let second = "https://tenant.feishu.cn/docx/B";
        for bad in [
            "改好了。",
            "飞书文档已更新",
            second,
            &format!("`{DOC}` {second}"),
            &format!("{DOC}x {second}"),
            &format!("https://evil.example/?next={DOC} {second}"),
        ] {
            assert!(gap(&items, &policies, bad).is_some(), "{bad}");
        }
        assert!(gap(&items, &policies, &format!("[一]({DOC}) [二]({second})")).is_none());
    }

    #[test]
    fn remote_claim_controls() {
        let check = |msg| gap(&Catalog::new(), &Policies::new(), msg);
        for ok in [
            "请更新飞书文档",
            "分析 UI 部署失败",
            "邮件未发送",
            "普通回答",
            "飞书文档已更新 https://tenant.feishu.cn/docx/A",
        ] {
            assert!(check(ok).is_none(), "{ok}");
        }
        for bad in [
            "飞书文档已更新 https://feishu.cn.example/docx/A",
            "已更新飞书文档",
            "邮件已发送 https://mail.google.com/mail/u/0/",
            "前端已上线",
        ] {
            assert!(check(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn remote_receipt_boundaries() {
        let policies = Policies::new();
        let cli = |cmd: &str, r: Value| observe(&policies, "Bash", &json!({"command":cmd}), &r);
        let cmd = "set -e; lark-cli docs +update --as user";
        let response = json!({"stdout":format!("{}\nother diagnostics",json!({"ok":true,"data":{"document":{"url":DOC,"revision_id":"7"}}}))});
        let event = cli(cmd, response.clone()).unwrap();
        assert_eq!(event.revision.as_deref(), Some("7"));
        for bad in [
            "echo lark-cli docs +update",
            "lark-cli docs +update --help",
            "lark-cli docs +update; lark-cli docs +fetch",
        ] {
            assert!(cli(bad, response.clone()).is_none());
        }
        for bad in [
            json!({"ok":false}),
            json!({"ok":true,"exit_code":1}),
            json!({"stdout":"unstructured"}),
        ] {
            assert!(cli(cmd, bad).is_none());
        }
        let mail = observe(
            &policies,
            "mcp__codex_apps__gmail_send_email",
            &Value::Null,
            &json!({"id":"msg","threadId":"abc"}),
        )
        .unwrap();
        assert_eq!(mail.url, "https://mail.google.com/mail/#all/abc");
        assert_ne!(mail.revision.as_deref(), Some("msg"));
    }

    #[test]
    fn remote_unresolved_write_blocks_vague_handoff() {
        let p = Policies::new();
        let mut items = Catalog::new();
        register(&mut items, &p, "feishu", "", "tool", None, false).unwrap();
        let mut view = items.clone();
        assert!(gap(&view, &p, "改好了").is_some());
        assert!(gap(&view, &p, "缺少入口，交付受阻").is_none());
        register(&mut items, &p, "feishu", DOC, "manual", None, false).unwrap();
        merge(&mut view, &items);
        assert_eq!(view.len(), 1);
        assert!(gap(&view, &p, DOC).is_none());
    }
}
