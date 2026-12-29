//! Only broad topics leave the prompt log. An unmatched question contributes
//! nothing. Neither the task's layer nor any authorization depends on this.
pub(super) fn topic(question: &str) -> Option<&'static str> {
    let q = question.to_lowercase();
    let topics: &[(&str, &[&str])] = &[
        (
            "evidence",
            &[
                "证据",
                "复现",
                "验收",
                "用例",
                "日志",
                "evidence",
                "test result",
                "reproduce",
            ],
        ),
        (
            "risk",
            &[
                "卡在", "阻塞", "依赖", "风险", "负责", "谁来", "block", "at risk", "owner", "who ",
            ],
        ),
        (
            "delivery",
            &[
                "交付",
                "时间",
                "何时",
                "什么时候",
                "下一步",
                "截止",
                "deadline",
                "when ",
                "next step",
            ],
        ),
        (
            "outcome",
            &[
                "目标", "影响", "收益", "结论", "价值", "impact", "outcome", "goal",
            ],
        ),
    ];
    topics
        .iter()
        .find_map(|(name, words)| words.iter().any(|word| q.contains(word)).then_some(*name))
}

#[test]
fn questions_are_hints_only() {
    assert_eq!(topic("失败用例有哪些？"), Some("evidence"));
    assert_eq!(topic("Who owns this?"), Some("risk"));
    assert_eq!(topic("影响本季度目标吗？"), Some("outcome"));
    assert_eq!(topic("现在什么时候能交付？"), Some("delivery"));
    assert_eq!(topic("Is it?"), None);
}
