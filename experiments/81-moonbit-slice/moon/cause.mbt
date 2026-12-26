///|
/// The section on the root cause in a report. `None` when it is absent or holds nothing.
fn cause_in(text : StringView) -> String? {
  let mut inside = false
  let held = []
  let printed = lines(template).map(trim)
  for line in lines(text) {
    let line = trim(line)
    if line is ['#', ..] && trim_start_by(line, c => c == '#') is [' ', ..] {
      inside = fold(line) =~ re"^#{1,4}[[:space:]\u{4}]*(?:root cause|根因|根本原因)[[:space:]\u{4}]*$"
    } else if inside &&
      !line.is_empty() &&
      !(line is ['_', ..]) &&
      !printed.contains(line) {
      held.push(line)
    }
  }
  if held.is_empty() {
    None
  } else {
    Some(join(held, " "))
  }
}

///|
/// The hypotheses a text cites, `H1`, each once, in the order of their characters.
fn cited(text : StringView) -> Array[StringView] {
  let found = []
  for rest = text {
    let word = trim_start_by(rest, c => !is_word(c))
    if word.is_empty() {
      break
    }
    let after = trim_start_by(word, is_word)
    let whole = word[:word.length() - after.length()]
    if whole is ['H', _, ..] && whole[1:].iter().all(is_digit) {
      found.push(whole)
    }
    continue after
  }
  found.sort_by((a, b) => a.lexical_compare(b))
  found.dedup()
  found
}

///|
/// What is wrong with the root cause a text states, with no task in hand: nothing it cites is on record.
pub fn cause_problem(text : StringView) -> String? {
  guard cause_in(text) is Some(cause) else { None }
  if fold(trim_start_by(cause, c => !is_word(c))) =~ (
      re"^(?:unknown|not known|not found|none found|未知|未查清|没查清|尚未|还没)",
      after=_,
    ) {
    return None
  }
  let ids = cited(cause)
  if ids.is_empty() {
    return Some(
      "the root cause cites no hypothesis. Cite the confirmed one (`H1`), or write `Unknown:` and what is still open",
    )
  }
  let wrong = ids.map(id => {
    "\{id} is not on record (no task in hand: `-t <task>`)"
  })
  Some(
    "the root cause rests on what is not confirmed: \{wrong.join("; ")}. Confirm it with two runs (`harness hypothesis confirm`), or move it to what stays open",
  )
}
