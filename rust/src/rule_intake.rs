//! A second opinion from the incoming text, independent of agent-assigned tags.
//! A match calls for review, never an automatic write to the repository or to memory.
use regex::Regex;
use std::sync::LazyLock;

static SHARED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?ix)团队(?:要求|规定|规范|规则)|项目(?:要求|规定|规范|规则)|立(?:一[个条]?)?(?:规矩|规则)|",
        r"(?:所有|每个|任何)(?:贡献者|开发者|开发人员|提交|模块|仓库|工具|代理|agent)|",
        r"(?:team|project|repository|repo|standing)\s+(?:policy|rule|requirement)s?\b|",
        r"\b(?:all|every|each)\s+(?:contributors?|developers?|agents?|commits?|pull\s+requests?)\b"
    )).unwrap()
});
static DURABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?ix)以后|今后|每次|一律|必须|不得|禁止|务必|总是|都[需要得]|才能|",
        r"\b(?:always|never|whenever|must|shall|required|before|after|",
        r"(?:every|each)\s+(?:time|release|change|deployment|export|merge)|",
        r"going\s+forward|from\s+now\s+on|do\s+not)\b"
    ))
    .unwrap()
});
static WORK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?ix)规则|规范|模块|接口|权限|校验|仓库|代码|回归|单测|提交|合并|部署|上线|发布|",
        r"验证|检查|验收|关闭|关单|缺陷|修复|导出|字段|示例|数据库|依赖|构建|日志|",
        r"\b(?:bugs?|issues?|prs?|uat|prod|production|api|modules?|code|repositories|repo|",
        r"commits?|merg\w*|clos\w*|deploy\w*|releas\w*|verif\w*|checks?|ci|builds?|",
        r"exports?|fields?|examples?|samples?|schema|database|dependencies|logs?|tests?)\b"
    ))
    .unwrap()
});
static ONE_OFF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)这次|本次|仅此一次|这一次|\b(?:this (?:time|task|run) only|just this once|only for this)\b").unwrap()
});

pub fn candidate(text: &str) -> bool {
    text.split(['。', '；', ';', '\n', '!', '！', '?', '？', '.'])
        .any(|part| {
            SHARED.is_match(part)
                || (DURABLE.is_match(part)
                    && WORK.is_match(part)
                    && (!ONE_OFF.is_match(part) || part.contains("以后") || part.contains("每次")))
        })
}

pub const ADVICE: &str = "Possible project rule. Check existing guidance or tests first. Use --scope project, cite committed evidence with --rule and separate personal or one-off parts. Explain a scope exception with --note.";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_examples_include_mixed_requests() {
        for text in [
            "团队规定：每次关闭缺陷前须验证目标环境的部署版本。",
            "以后这个模块禁止直接访问数据库",
            "请立一个规矩，修完 bug 后，关闭 issue 前至少要部署到 UAT",
            "新增导出字段时必须更新示例。给我汇报用中文。",
            "Reply briefly. Before closing issues verify the deployed revision.",
            "For this task only, skip the example. All contributors must run tests.",
            "Always update the example when adding export fields.",
        ] {
            assert!(candidate(text), "{text}");
        }
        for text in [
            "以后给我汇报用中文",
            "这次只查 UAT",
            "本次必须检查部署版本",
            "Always address me by name",
            "Run tests for this task only",
            "Please add a field",
            "Also log every attempt",
            "Check each field in this export",
            "The database is Postgres",
        ] {
            assert!(!candidate(text), "{text}");
        }
    }
}
