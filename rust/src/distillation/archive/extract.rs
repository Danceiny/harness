//! Deterministic candidates only. Keep the complete original independently of
//! these byte ranges, including when none of the cues below match.
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Span {
    pub start_byte: usize,
    pub end_byte: usize,
    pub kind: String,
}

fn candidate(body: &str, start: usize, end: usize, spans: &mut Vec<Span>) {
    let text = body[start..end].trim();
    if !text.chars().any(char::is_alphanumeric) {
        return;
    }
    let kind = if text.ends_with(['?', '？']) {
        "question"
    } else if crate::correction::challenged(text)
        || text
            .trim_end_matches(['。', '.', '！', '!'])
            .ends_with(['吗', '呢', '么'])
        || [
            "为什么",
            "为何",
            "是不是",
            "能否",
            "怎么",
            "只能说明",
            "有没有",
            "到底",
        ]
        .iter()
        .any(|cue| text.contains(*cue))
        || text.to_ascii_lowercase().starts_with("that only shows")
    {
        "challenge"
    } else {
        return;
    };
    let start_byte = start + (body[start..end].len() - body[start..end].trim_start().len());
    spans.push(Span {
        start_byte,
        end_byte: start_byte + text.len(),
        kind: kind.into(),
    });
}

pub(crate) fn questions(body: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut fence = None;
    let mut offset = 0;
    let mut reminder = false;
    let mut quote = None;
    for line in body.split_inclusive('\n') {
        let base = offset;
        offset += line.len();
        let trimmed = line.trim_start();
        if trimmed.starts_with("<system-reminder>") {
            reminder = true;
        }
        if reminder {
            if trimmed.contains("</system-reminder>") {
                reminder = false;
            }
            continue;
        }
        if let Some(marker) = ["```", "~~~"].into_iter().find(|m| trimmed.starts_with(m)) {
            if fence.is_none() {
                fence = Some(marker);
            } else if fence == Some(marker) {
                fence = None;
            }
            continue;
        }
        if fence.is_some() || trimmed.starts_with('>') {
            continue;
        }
        let mut start = base;
        for (pos, ch) in line.char_indices() {
            let at = base + pos;
            let end = at + ch.len_utf8();
            if let Some(close) = quote {
                if ch == close {
                    quote = None;
                    start = end;
                }
                continue;
            }
            quote = match ch {
                '“' => Some('”'),
                '‘' => Some('’'),
                '「' => Some('」'),
                '『' => Some('』'),
                '"' | '`' => Some(ch),
                _ => None,
            };
            if quote.is_some() {
                candidate(body, start, at, &mut spans);
            } else if matches!(ch, '?' | '？' | '!' | '！' | '。' | '.' | ';' | '；') {
                candidate(body, start, end, &mut spans);
                start = end;
            }
        }
        if quote.is_none() {
            candidate(body, start, offset, &mut spans);
        }
    }
    spans
}
