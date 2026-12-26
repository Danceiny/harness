// What Rust's strings and its `regex` crate take for granted: Unicode classes, trimming, lines, width.
// MoonBit's regex classes, `\b` and `(?i:)` know ASCII only, so a text is projected before it is matched:
// each character that Unicode treats specially becomes an ASCII one that the pattern can name.

///|
fn holds(ranges : FixedArray[Int32], c : Char) -> Bool {
  let at = c.to_int()
  for lo = 0, hi = ranges.length() / 2 {
    if lo >= hi {
      break false
    }
    let mid = (lo + hi) / 2
    if at < ranges[2 * mid] {
      continue lo, mid
    } else if at > ranges[2 * mid + 1] {
      continue mid + 1, hi
    } else {
      break true
    }
  }
}

///|
fn is_word(c : Char) -> Bool {
  match c {
    'a'..<='z' | 'A'..<='Z' | '0'..<='9' | '_' => true
    _ => c >= '\u{80}' && holds(word_ranges, c)
  }
}

///|
fn is_digit(c : Char) -> Bool {
  c is ('0'..<='9') || (c >= '\u{80}' && holds(digit_ranges, c))
}

///|
fn is_alphanumeric(c : Char) -> Bool {
  match c {
    'a'..<='z' | 'A'..<='Z' | '0'..<='9' => true
    _ => c >= '\u{80}' && holds(alphanumeric_ranges, c)
  }
}

///|
/// Display units: two for a wide character, one for any other, a newline included.
pub fn width(text : StringView) -> Int32 {
  let mut total = 0
  for c in text {
    total += if c >= '\u{1100}' && holds(wide_ranges, c) { 2 } else { 1 }
  }
  total
}

///|
fn trim_start_by(text : StringView, cut : (Char) -> Bool) -> StringView {
  for rest = text {
    match rest {
      [c, .. after] if cut(c) => continue after
      _ => break rest
    }
  }
}

///|
fn trim_end_by(text : StringView, cut : (Char) -> Bool) -> StringView {
  for rest = text {
    match rest {
      [.. before, c] if cut(c) => continue before
      _ => break rest
    }
  }
}

///|
fn is_space(c : Char) -> Bool {
  c.is_whitespace()
}

///|
fn trim(text : StringView) -> StringView {
  trim_end_by(trim_start_by(text, is_space), is_space)
}

///|
/// The lines of a text as Rust's `str::lines` cuts them: `\n` or `\r\n` ends one, and none follows the last.
fn lines(text : StringView) -> Array[StringView] {
  let found = []
  for rest = text {
    match rest.find("\n") {
      None => {
        if !rest.is_empty() {
          found.push(rest)
        }
        break
      }
      Some(at) => {
        let line = rest[:at]
        found.push(
          match line {
            [.. before, '\r'] => before
            _ => line
          },
        )
        continue rest[at + 1:]
      }
    }
  }
  found
}

///|
fn join(parts : Array[StringView], with_ : String) -> String {
  let out = StringBuilder()
  for i, part in parts {
    if i > 0 {
      out.write_string(with_)
    }
    out.write_view(part)
  }
  out.to_string()
}

///|
/// A space of Unicode's in a projected text. Patterns write `[[:space:]\u{4}]` for `\s`.
const SPACE = '\u{4}'

///|
/// A character no pattern asks for.
const OTHER = '\u{1}'

///|
/// Lower case for `(?i)`, with the two characters outside ASCII that fold into it. Every offset stays.
fn fold(text : StringView) -> String {
  let out = StringBuilder()
  for c in text {
    out.write_char(
      match c {
        'A'..<='Z' => c.to_ascii_lowercase()
        '\u{17f}' => 's'
        '\u{212a}' => 'k'
        '\u{1}'..<='\u{4}' => OTHER
        _ => if c >= '\u{80}' && is_space(c) { SPACE } else { c }
      },
    )
  }
  out.to_string()
}

///|
/// Folded, and what is not ASCII says only whether it is part of a word, so that `\b` means what it means in
/// Rust. With `offsets`, each character keeps its length and offsets stay; without, each is one character.
fn words_only(text : StringView, offsets~ : Bool) -> String {
  let out = StringBuilder()
  for c in fold(text) {
    let plain = if c < '\u{80}' { c } else if is_word(c) { '_' } else { OTHER }
    out.write_char(plain)
    if offsets && c > '\u{ffff}' {
      out.write_char(plain)
    }
  }
  out.to_string()
}

///|
/// For `(?-u:\b)`: nothing outside ASCII is part of a word. `\d` is `[0-9\u{2}]`, and an `s` that folds `[s\u{3}]`.
fn ascii_only(text : StringView) -> String {
  let out = StringBuilder()
  for c in text {
    let plain = match c {
      '\u{1}'..<='\u{4}' => OTHER
      '\u{17f}' => '\u{3}'
      _ =>
        if c < '\u{80}' {
          c
        } else if is_space(c) {
          SPACE
        } else if is_digit(c) {
          '\u{2}'
        } else {
          OTHER
        }
    }
    out.write_char(plain)
    if c > '\u{ffff}' {
      out.write_char(plain)
    }
  }
  out.to_string()
}

///|
/// At most `limit` characters, the last one an ellipsis when something was cut.
fn truncate(text : StringView, limit : Int32) -> String {
  let chars = text.iter().collect()
  if chars.length() <= limit {
    return text.to_owned()
  }
  let head = String::from_iter(chars[:limit - 1].iter())
  "\{trim_end_by(head, is_space)}…"
}
