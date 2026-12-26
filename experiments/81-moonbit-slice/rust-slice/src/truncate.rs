pub fn truncate(text: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return text.to_string();
    }
    let mut head: String = chars[..limit - 1].iter().collect();
    let kept = head.trim_end().len();
    head.truncate(kept);
    head.push('…');
    head
}
