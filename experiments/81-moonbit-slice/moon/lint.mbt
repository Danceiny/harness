///|
const LEAD_MAX = 200

///|
const TOTAL_MAX = 6000

///|
const HIGHLIGHTS_MAX = 5

///|
/// The text without its fenced code. A fence closes at its own marker, or at the end of the text, where a
/// last newline is kept.
fn strip_fences(text : StringView) -> String {
  let out = StringBuilder()
  for rest = text {
    lexmatch rest {
      (re"```|~~~" as marker, before~, after=inside) => {
        out.write_view(before)
        match inside.find(marker) {
          Some(at) => continue inside[at + 3:]
          None => {
            if inside is [.., '\n'] {
              out.write_char('\n')
            }
            break
          }
        }
      }
      _ => {
        out.write_view(rest)
        break
      }
    }
  }
  out.to_string()
}

///|
/// The blocks of a text, cut where a line is blank.
fn paragraphs(text : StringView) -> Array[StringView] {
  let blocks = []
  for rest = text, from = 0 {
    match rest[from:].find("\n") {
      None => {
        blocks.push(rest)
        break
      }
      Some(found) => {
        let at = from + found
        let blank = rest[at:].length() -
          trim_start_by(rest[at:], is_space).length()
        match rest[at:at + blank].rev_find("\n") {
          Some(last) if last > 0 => {
            blocks.push(rest[:at])
            continue rest[at + last + 1:], 0
          }
          _ => continue rest, at + 1
        }
      }
    }
  }
  blocks
}

///|
/// The lines of a block that are prose: headings and rules are structure, not sentences.
fn prose_lines(block : StringView) -> Array[StringView] {
  lines(block).filter(line => {
    let bare = trim(line)
    !bare.is_empty() &&
    !bare.has_prefix("#") &&
    !(bare.length() >= 3 && bare.iter().all(c => c is ('-' | '*' | '_' | '=')))
  })
}

///|
/// Whether a block opens with a list item, a table row or a quotation: rows, each short by construction.
fn is_structured(line : StringView) -> Bool {
  match trim_start_by(line, is_space) {
    ['>' | '|', ..] => true
    ['-' | '*' | '+', c, ..] => is_space(c)
    rest =>
      match trim_start_by(rest, is_digit) {
        ['.' | ')', c, ..] as after =>
          after.length() < rest.length() && is_space(c)
        _ => false
      }
  }
}

///|
/// The first vague phrase of an opening conclusion.
fn hedge(lead : StringView) -> StringView? {
  let english = lexmatch words_only(lead, offsets=true) {
    (
      re"\b(?:probably|mostly[[:space:]\u{4}]+(?:done|works?|working|fixed|passing)|should[[:space:]\u{4}]+(?:work|be[[:space:]\u{4}]+fine|pass)|seems?[[:space:]\u{4}]+(?:to[[:space:]\u{4}]+work|fine|good|ok)|looks?[[:space:]\u{4}]+(?:fine|good|ok)[[:space:]\u{4}]+to[[:space:]\u{4}]+me|might[[:space:]\u{4}]+work|roughly[[:space:]\u{4}]+done)\b" as found,
      before~,
      after=_,
    ) => Some((before.length(), found.length()))
    _ => None
  }
  let chinese = lexmatch lead {
    (
      re"基本(?:完成|没问题|正常|可用|搞定|好了)|大致(?:完成|正常|没问题|可用)|应该(?:没问题|可以|能跑|正常|好了)|好像(?:好了|没问题|正常)|差不多(?:完成|好了|行了)" as found,
      before~,
      after=_,
    ) => Some((before.length(), found.length()))
    _ => None
  }
  let (at, length) = match (english, chinese) {
    (Some(a), Some(b)) => if a.0 < b.0 { a } else { b }
    (Some(a), None) | (None, Some(a)) => a
    (None, None) => return None
  }
  Some(lead[at:at + length])
}

///|
fn highlights(prose : StringView) -> Int32 {
  let mut count = 0
  for rest = prose {
    lexmatch rest {
      (re"\*\*[^*\n]+\*\*|__[^_\n]+__", before=_, after~) => {
        count += 1
        continue after
      }
      _ => break count
    }
  }
}

///|
/// Problems with the shape of a report; empty when it is a pyramid.
pub fn lint(text : StringView, budget~ : Int32 = TOTAL_MAX) -> Array[String] {
  let body = trim(text)
  if body.is_empty() {
    return ["the report is empty"]
  }
  let problems = identifier_problems(body)
  let prose = strip_fences(body)
  let lead = match
    paragraphs(trim(prose))
    .iter()
    .map(prose_lines)
    .find_first(kept => !kept.is_empty()) {
    Some(kept) => trim(join(kept, "\n")).to_owned()
    None => ""
  }
  if lead.is_empty() {
    problems.push("there is no opening paragraph: start with the conclusion")
  } else {
    let units = width(lead)
    if units > LEAD_MAX {
      problems.push(
        "the opening paragraph is \{units} characters; the conclusion must fit in \{LEAD_MAX} — say the outcome first, move the detail below",
      )
    }
    if lead is [.., ':' | '：'] {
      problems.push(
        "the opening paragraph introduces instead of concluding (it ends with a colon): state the outcome",
      )
    }
    if hedge(lead) is Some(found) {
      problems.push(
        "the opening conclusion hedges (\"\{found}\"): state verified facts directly and list anything unverified separately",
      )
    }
  }
  // Below the conclusion each layer is a paragraph of its own: a wall of text is not a pyramid.
  let mut past_lead = false
  for block in paragraphs(prose) {
    let kept = prose_lines(block)
    guard kept is [first, ..] else { continue }
    if !past_lead {
      past_lead = true // the conclusion has its own, tighter limit
      continue
    }
    if is_structured(first) {
      continue
    }
    let units = width(join(kept, "\n"))
    if units > LEAD_MAX * 3 {
      problems.push(
        "a paragraph runs \{units} characters; a layer is at most \{LEAD_MAX * 3} — split it, one idea per paragraph",
      )
    }
  }
  let units = width(prose)
  if units > budget {
    problems.push(
      "the report is \{units} characters; the budget is \{budget} — cut narration, keep conclusions and evidence",
    )
  }
  match highlights(prose) {
    0 =>
      problems.push(
        "no key point is marked: put the 1–\{HIGHLIGHTS_MAX} things the reader must not miss in **bold**",
      )
    count if count > HIGHLIGHTS_MAX =>
      problems.push(
        "\{count} things are in bold; when everything is a key point nothing is — keep at most \{HIGHLIGHTS_MAX}",
      )
    _ => ()
  }
  problems
}
