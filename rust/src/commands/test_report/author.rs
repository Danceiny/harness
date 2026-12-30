//! Select evidence from the reader's question before drafting any conclusions.
use super::{Report, EVIDENCE, LINKS};
use crate::bail;
use crate::util::{self, Result};
use serde_json::{json, Value};
use std::path::Path;

struct Route {
    kind: &'static str,
    terms: &'static [&'static str],
    sources: &'static [&'static str],
    view: &'static str,
    question: &'static str,
    example: &'static str,
}

const ROUTES: &[Route] = &[
    Route {
        kind: "ui",
        terms: &[
            "页面", "界面", "截图", "点击", "browser", "screen", "frontend",
        ],
        sources: &["client"],
        view: "操作路径与预期/实测对照",
        question: "从哪个角色、入口和操作开始偏离预期？保留当时的截图或录屏。",
        example: "操作 → 可见结果 → 对应请求",
    },
    Route {
        kind: "api",
        terms: &["接口", "http", "endpoint", "rest"],
        sources: &["gateway", "log"],
        view: "请求与响应对照",
        question: "请求实际路由到了哪个版本？从入口 LogID 关联请求、响应和下游副作用。",
        example: "路由记录 → 请求日志 → 返回值",
    },
    Route {
        kind: "rpc",
        terms: &["远程调用", "服务调用", "grpc", "thrift"],
        sources: &["trace", "log"],
        view: "上下游调用顺序",
        question: "哪个服务的哪个方法首次返回异常？核对同一 Trace 的调用方和被调方。",
        example: "调用方 span → 被调方 span → 业务错误码",
    },
    Route {
        kind: "async",
        terms: &[
            "异步", "消息", "回调", "队列", "重试", "callback", "queue", "kafka", "mq", "job",
            "定时",
        ],
        sources: &["execution"],
        view: "触发、消费与终态时间线",
        question: "消息是否真正消费？追踪重试、死信和最终效果，受理成功不能证明完成。",
        example: "触发 ID → 消费尝试 → 最终记录",
    },
    Route {
        kind: "data",
        terms: &[
            "数据库",
            "一致性",
            "对账",
            "流水",
            "入账",
            "退款",
            "支付",
            "refund",
            "payment",
            "缓存",
            "database",
            "ledger",
            "redis",
            "sql",
        ],
        sources: &["database"],
        view: "同一业务键的前后数据对照",
        question: "同一业务键的记录和金额怎样变化？核对只读快照与业务约束。",
        example: "变更前 → 写入事件 → 变更后",
    },
    Route {
        kind: "performance",
        terms: &["性能", "延迟", "压测", "吞吐", "latency", "load", "p99"],
        sources: &["metrics"],
        view: "同口径基线与实测对照",
        question: "环境、流量、时间窗和分位数可比吗？保留实际指标窗口，不从单点推断趋势。",
        example: "负载与时长 → 基线 → 实测 → 阈值",
    },
    Route {
        kind: "partner",
        terms: &["供应商", "第三方", "外部依赖", "supplier", "vendor"],
        sources: &["partner"],
        view: "内外请求关联表",
        question: "我方请求和对方回执能否通过同一业务键、时间和外部请求号核对？",
        example: "出站请求 → 对方回执 → 本地状态",
    },
];

fn matches(text: &str, term: &str) -> bool {
    if term.is_ascii() {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == term)
    } else {
        text.contains(term)
    }
}

fn routes(goal: &str) -> Vec<&'static Route> {
    let text = goal.to_lowercase();
    ROUTES
        .iter()
        .filter(|r| matches(&text, r.kind) || r.terms.iter().any(|term| matches(&text, term)))
        .collect()
}

fn sources(goal: &str, selected: &[&Route]) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    let text = goal.to_lowercase();
    for (source, terms) in [
        ("deploy", &["发布", "部署", "deploy", "release", "ci"][..]),
        ("config", &["配置", "开关", "灰度", "config", "flag"]),
        ("mq", &["消息", "队列", "mq", "kafka", "queue"]),
        ("scheduler", &["定时", "调度", "scheduler"]),
        ("cache", &["缓存", "redis", "cache"]),
        ("identity", &["权限", "角色", "identity"]),
    ] {
        if terms.iter().any(|t| matches(&text, t)) {
            kinds.push(source);
        }
    }
    for route in selected {
        for &source in route.sources {
            if !kinds.contains(&source) {
                kinds.push(source);
            }
        }
    }
    kinds
}

pub(super) fn guide(goal: &str) -> Value {
    let selected = routes(goal);
    let plan: Vec<_> = selected
        .iter()
        .map(|r| {
            json!({
                "scenario":r.kind,"question":r.question,"view":r.view,"shape_only":r.example,
                "fields":EVIDENCE.iter().find(|(k,_)|*k==r.kind).unwrap().1
            })
        })
        .collect();
    json!({
        "start":"先确认读者要判断的范围、发布选择和必要验收条件。逐条核对实际构建、环境、业务键与时间窗。",
        "routes":plan,
        "clarify":if selected.is_empty(){Some("请给出一条实际用户路径或需要验证的结果，再选择 ui/api/rpc/async/data/performance/partner。")}else{None},
        "suggested_sources":sources(goal,&selected),
        "commands":[["report","test","init",goal],["report","test","validate","candidate.toml"],["report","test","html","candidate.toml"],["report","test","deliver","candidate.toml","review.html","<source_sha256>"]],
        "steps":[
            "核对仓库与现场记录。按真实边界拆分用例，缺失的来源要注明原因，不能凭代码补写实测结果。",
            "用相同场景运行 init。为每个必测项分配稳定 ID。按用例核实建议来源，用真实且脱敏的直链替换空字段。",
            "先写候选 TOML，再运行 validate。只修复对应字段，缺少现场证据时记录受阻与负责人。不能为通过检查删除必测项。",
            "预览 html，复核首屏、异常路径、证据可访问性与快照变化。有充分依据后才设置 reviewed。",
            "重新 validate，使用 deliver 交付同一份输入。核对回执，失败时保留上一版，不把旧文件当成本轮结果。"
        ]
    })
}

pub(super) fn candidate(goal: &str) -> Result<String> {
    let selected = routes(goal);
    if selected.is_empty() {
        bail!("no test scenario matched; run report test guide with a concrete path");
    }
    let base = include_str!("../../../data/test-report.toml");
    let mut text = base.split("# For PASS and FAIL").next().unwrap().replace(
        "scenarios = []",
        &format!(
            "scenarios = {}",
            json!(selected.iter().map(|r| r.kind).collect::<Vec<_>>())
        ),
    );
    let kinds = sources(goal, &selected);
    text.push_str(&format!("required_infra = {}\n", json!(kinds)));
    let mut fields = std::collections::BTreeSet::new();
    for r in selected {
        text.push_str(&format!("# {} · {}\n", r.view, r.question));
        for &field in EVIDENCE.iter().find(|(k, _)| *k == r.kind).unwrap().1 {
            if fields.insert(field) {
                text.push_str(&format!("{field} = \"\"\n"));
            }
        }
    }
    for key in ["steps", "owner", "action", "retest", "review", "gaps"] {
        text.push_str(&format!("{key} = \"\"\n"));
    }
    for source in kinds {
        text.push_str(&format!("\n[[cases.infra]]\nkind = \"{source}\"\nsystem = \"\"\nrecord = \"\"\nat = \"\"\nfinding = \"\"\nurl = \"\"\n"));
    }
    Ok(text)
}

fn repair(issue: &str) -> &'static str {
    if issue.starts_with("source_sha256") {
        "候选文件已改变。重新核对变更并验证，不能沿用旧回执。"
    } else if issue.contains("infra") {
        "核实该用例的实际系统、记录 ID、带时区时间、观察结果与直链。"
    } else if issue.contains("reviewed") {
        "复核覆盖和接手权限后再确认 reviewed。"
    } else if issue.contains("release") {
        "核对必测范围和隔离证据，修正发布建议。"
    } else if issue.contains("example.org") {
        "替换演示链接，无法获取实测记录时保留草稿。"
    } else if issue.starts_with("case ") {
        "按场景补齐缺失证据。失败需复现路径，受阻需接手人、行动、解除条件和复评时机。"
    } else {
        "核对报告元数据、验收范围和变更依据。"
    }
}

pub(super) fn receipt(report: &Report, issues: &[String], exit: &str) -> Value {
    let mut findings = issues.to_vec();
    let demo = |url: &str| url.to_ascii_lowercase().contains("://example.org/");
    if demo(&report.previous)
        || demo(&report.isolation)
        || report.cases.iter().any(|c| {
            c.infra.iter().any(|o| demo(&o.url)) || LINKS.iter().any(|key| demo(c.field(key)))
        })
    {
        findings.push("example.org demonstration evidence".into());
    }
    let diagnostics: Vec<_> = findings
        .iter()
        .map(|issue| {
            let (subject, evidence) = issue.split_once(": ").unwrap_or(("report", issue));
            json!({"subject":subject,"evidence":evidence,"repair":repair(issue)})
        })
        .collect();
    json!({"valid":diagnostics.is_empty(),"exit":exit,"advice":report.advice,"diagnostics":diagnostics})
}

pub(super) fn deliver(
    report: &Report,
    input: &str,
    output: &str,
    receipt: &mut Value,
) -> Result<()> {
    let file = Path::new(output);
    let mode = match file.extension().and_then(|x| x.to_str()) {
        Some("html") => "html",
        Some("md") => "render",
        _ => bail!("deliver expects .html or .md"),
    };
    let (body, ok) = report.evaluate(mode);
    if !ok || body.is_empty() {
        bail!("render rejected");
    }
    let mark = "<!-- generated by harness report test -->";
    let document = format!("{mark}\n{body}");
    if file.is_symlink() {
        bail!("refusing to replace a symlink");
    }
    if file.exists() {
        let old = std::fs::read_to_string(file)?;
        if !old.starts_with(mark) || old == input {
            bail!("refusing to replace an unrelated file");
        }
    }
    util::atomic_write(file, &document, 0o600)?;
    receipt["artifact"] =
        json!({"path":output,"sha256":util::digest(&document,64),"bytes":document.len()});
    Ok(())
}
