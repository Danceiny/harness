//! The Markdown and standalone HTML views share the same counts, order and evidence.
use super::{link, Case, Exit, Report, LINKS, STATES};
use std::collections::BTreeMap;
use std::fmt::Write;

struct View {
    html: bool,
    out: String,
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl View {
    fn text(&self, value: &str) -> String {
        let s = escape(value);
        if self.html {
            return s;
        }
        let mut out = String::new();
        for ch in s.chars() {
            if "\\|[]*_~`!".contains(ch) {
                out.push('\\');
            }
            if matches!(ch, '\n' | '\r') {
                out.push_str("<br>");
            } else {
                out.push(ch);
            }
        }
        out
    }

    fn reference(&self, label: &str, url: &str) -> String {
        let label = self.text(label);
        if !link(url) {
            return format!("{label} · invalid URL");
        }
        if self.html {
            format!(
                "<a href=\"{}\" rel=\"noreferrer\">{label} ↗</a>",
                escape(url)
            )
        } else {
            format!(
                "[{label}](<{}>)",
                url.replace('|', "%7C").replace('\\', "%5C")
            )
        }
    }

    fn heading(&mut self, level: usize, title: &str) {
        let t = self.text(title);
        if self.html {
            write!(self.out, "<h{level}>{t}</h{level}>").unwrap();
        } else {
            writeln!(self.out, "\n{} {t}\n", "#".repeat(level)).unwrap();
        }
    }

    // Cells contain escaped text or markup built by this view.
    fn table(&mut self, headers: &[&str], rows: Vec<Vec<String>>) {
        if rows.is_empty() {
            return;
        }
        if self.html {
            write!(
                self.out,
                "<div class=scroll><table><thead><tr><th>{}</th></tr></thead><tbody>",
                headers.join("</th><th>")
            )
            .unwrap();
            for row in rows {
                write!(self.out, "<tr><td>{}</td></tr>", row.join("</td><td>")).unwrap();
            }
            self.out.push_str("</tbody></table></div>");
        } else {
            writeln!(
                self.out,
                "| {} |\n{}|",
                headers.join(" | "),
                "|---".repeat(headers.len())
            )
            .unwrap();
            for row in rows {
                writeln!(self.out, "| {} |", row.join(" | ")).unwrap();
            }
            self.out.push('\n');
        }
    }

    fn distribution(&mut self, cases: &[Case]) {
        let mut rows = Vec::new();
        for (i, status) in STATES.iter().enumerate() {
            let count = cases.iter().filter(|c| c.status == *status).count();
            let share = count as f64 * 100.0 / cases.len().max(1) as f64;
            let bar = if self.html {
                format!("<div class=track><i class=s{i} style=\"width:{share:.4}%\"></i></div>")
            } else {
                let width = (share / 5.0).round() as usize;
                format!("`{}{}`", "█".repeat(width), "░".repeat(20 - width))
            };
            rows.push(vec![
                status.to_string(),
                count.to_string(),
                bar,
                format!("{share:.1}%"),
            ]);
        }
        self.table(&["状态", "数量", "执行分布", "占计划"], rows);
    }

    fn detail(&mut self, c: &Case) {
        let required = if c.required { "必测" } else { "选测" };
        let mut title = format!(
            "{required} · {} · {} · {} · {}",
            c.id,
            c.scope,
            c.status,
            c.scenarios.join(" / ")
        );
        if c.intermittent {
            title.push_str(" · 偶发");
        }
        if self.html {
            let open = if c.status == "PASS" { "" } else { " open" };
            write!(
                self.out,
                "<details{open}><summary>{}</summary>",
                escape(&title)
            )
            .unwrap();
        } else {
            self.heading(3, &title);
        }
        self.table(
            &["预期", "实测或受阻原因"],
            vec![vec![
                self.text(c.field("expected")),
                self.text(c.field("observed")),
            ]],
        );
        let mut paired = Vec::new();
        for (left, right, labels) in [
            ("request", "response", ["请求", "响应"]),
            ("before", "after", ["变更前", "变更后"]),
            ("baseline", "observed", ["同口径基线", "实测"]),
            ("initial", "retries", ["首次发生 / 执行", "重试发生 / 执行"]),
        ] {
            if !c.field(left).is_empty() && !c.field(right).is_empty() {
                self.table(
                    &labels,
                    vec![vec![self.text(c.field(left)), self.text(c.field(right))]],
                );
                paired.extend([left, right]);
            }
        }
        if !c.infra.is_empty() {
            let rows = c
                .infra
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    vec![
                        format!("{} · {}", i + 1, self.text(&row.kind)),
                        self.text(&row.system),
                        self.reference(&row.record, &row.url),
                        self.text(&row.at),
                        self.text(&row.finding),
                    ]
                })
                .collect();
            self.table(
                &[
                    "顺序与来源",
                    "系统 / 服务",
                    "记录直链",
                    "观察时间",
                    "现场证据",
                ],
                rows,
            );
        }
        let rows = c
            .details
            .iter()
            .filter(|(k, _)| {
                !paired.contains(&k.as_str())
                    && ![
                        "observed", "expected", "owner", "action", "review", "retest",
                    ]
                    .contains(&k.as_str())
            })
            .filter(|(_, value)| !value.trim().is_empty())
            .map(|(key, value)| {
                let label = match key.as_str() {
                    "request" => "请求",
                    "response" => "响应",
                    "steps" => "复现步骤",
                    "initial" => "初次发生",
                    "retries" => "重试",
                    "gaps" => "证据缺口",
                    "log" => "请求日志",
                    "capture" => "实测截图或录屏",
                    "execution" => "任务实例",
                    "result" => "执行结果",
                    "trace" => "调用链",
                    "before" => "变更前",
                    "after" => "变更后",
                    "run" => "监控",
                    "load" => "负载",
                    "baseline" => "基线",
                    "tracking" => "外部请求",
                    _ => key,
                };
                let content = if LINKS.contains(&key.as_str()) {
                    self.reference(label, value)
                } else {
                    self.text(value)
                };
                vec![self.text(label), content]
            })
            .collect();
        self.table(&["排查项", "内容与入口"], rows);
        if self.html {
            self.out.push_str("</details>");
        }
    }
}

pub(super) fn render(
    r: &Report,
    html: bool,
    exit: Exit,
    scopes: &BTreeMap<&String, Exit>,
    issues: &[String],
) -> String {
    let mut v = View {
        html,
        out: String::new(),
    };
    if html {
        v.out
            .push_str(include_str!("../../../data/test-report-header.html"));
    }
    v.heading(1, &format!("{} · {} · {}", r.build, r.environment, r.round));
    let advice = match r.advice.as_str() {
        "delay" => "暂缓",
        "stop" => "停止",
        "release" => "发布",
        "limited" => "限制发布",
        _ => "待填写",
    };
    v.table(
        &["测试准出", "发布建议", "报告检查", "计划用例"],
        vec![vec![
            format!(
                "{} · {}",
                match exit {
                    Exit::Met => "达标",
                    Exit::Unknown => "暂无法判定",
                    Exit::Unmet => "未达标",
                },
                exit.label()
            ),
            format!("{advice} · {}", v.text(&r.advice)),
            if issues.is_empty() {
                "结构通过"
            } else {
                "待补齐"
            }
            .into(),
            r.cases.len().to_string(),
        ]],
    );
    let mut context = vec![
        vec!["决策依据".into(), v.text(&r.reason)],
        vec!["较上轮变化".into(), v.text(&r.changes)],
    ];
    for (label, url) in [("上轮快照", &r.previous), ("隔离证据", &r.isolation)] {
        if !url.is_empty() {
            context.push(vec![
                label.into(),
                if link(url) {
                    v.reference(label, url)
                } else {
                    v.text(url)
                },
            ]);
        }
    }
    v.table(&["复评", "事实与影响"], context);
    v.table(
        &["待补齐的报告内容"],
        issues.iter().map(|s| vec![v.text(s)]).collect(),
    );
    let actions: Vec<_> = r
        .cases
        .iter()
        .filter(|c| matches!(c.status.as_str(), "FAIL" | "BLOCKED" | "NOT RUN"))
        .map(|c| {
            vec![
                v.text(&c.id),
                if html {
                    format!("<strong class=state>{}</strong>", v.text(&c.status))
                } else {
                    v.text(&c.status)
                },
                v.text(c.field("observed")),
                v.text(c.field("owner")),
                v.text(c.field("action")),
                v.text(c.field("retest")),
                v.text(c.field("review")),
            ]
        })
        .collect();
    if !actions.is_empty() {
        v.heading(2, "当前问题与解除条件");
        v.table(
            &[
                "用例",
                "状态",
                "卡点",
                "接手方",
                "下一步",
                "解除条件",
                "复评时机",
            ],
            actions,
        );
    }
    v.heading(2, "测试覆盖");
    v.distribution(&r.cases);
    let mut matrix = BTreeMap::new();
    for c in &r.cases {
        let counts = matrix.entry(&c.scope).or_insert([0usize; 5]);
        if let Some(i) = STATES.iter().position(|s| *s == c.status) {
            counts[i] += 1;
        }
    }
    let rows = matrix
        .iter()
        .map(|(scope, counts)| {
            let mut row = vec![
                v.text(scope),
                scopes
                    .get(scope)
                    .map(|e| e.label())
                    .unwrap_or("无必测项")
                    .into(),
            ];
            row.extend(counts.iter().map(ToString::to_string));
            row
        })
        .collect();
    v.table(
        &["范围", "准出", "通过", "失败", "受阻", "未执行", "不适用"],
        rows,
    );
    let paths = r
        .cases
        .iter()
        .filter(|c| !c.infra.is_empty())
        .map(|c| {
            let path = c
                .infra
                .iter()
                .map(|o| v.reference(&o.system, &o.url))
                .collect::<Vec<_>>()
                .join(" → ");
            let route = if html {
                format!("<div class=route>{path}</div>")
            } else {
                path
            };
            vec![v.text(&c.id), route]
        })
        .collect::<Vec<_>>();
    if !paths.is_empty() {
        v.heading(2, "排查路径 · 按证据记录顺序");
        v.table(&["用例", "点击系统名称查看对应记录"], paths);
    } else {
        v.heading(2, "排查路径");
        v.out.push_str("未记录基础设施证据。请在用例中填写 required_infra 与 cases.infra，按实际依赖补充排查入口。\n");
    }
    v.heading(2, "用例与现场证据");
    let mut cases: Vec<_> = r.cases.iter().collect();
    cases.sort_by_key(|c| matches!(c.status.as_str(), "PASS" | "N/A"));
    for c in cases {
        v.detail(c);
    }
    if html {
        v.out.push_str("</main></body></html>");
    }
    v.out
}
