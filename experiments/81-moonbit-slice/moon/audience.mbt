///|
/// One audience of a report: who reads it, the total budget in display units, and what they cannot do without:
/// the name of a section and what it is to say.
priv struct Audience {
  name : String
  budget : Int32
  needs : Array[(String, String)]
}

///|
let audiences : Array[Audience] = [
  {
    name: "programmer",
    budget: 2400,
    needs: [
      ("Proof", "the checks run and their evidence ids; what was *not* tested"),
    ],
  },
  {
    name: "architect",
    budget: 2400,
    needs: [
      ("Trade-offs", "the alternatives rejected and what this choice costs"),
    ],
  },
  {
    name: "quality",
    budget: 2000,
    needs: [
      (
        "Coverage", "unit, integration, API, end to end: what each proved, with evidence ids",
      ),
      (
        "Failure and rollback", "how it fails, how it is noticed, how it is undone",
      ),
    ],
  },
  {
    name: "lead",
    budget: 600,
    needs: [
      (
        "Ask", "the decision or support needed, with your recommended default; `none` if none",
      ),
    ],
  },
  {
    name: "product-logic",
    budget: 1800,
    needs: [
      (
        "Open decisions", "product questions you answered by default; say the default",
      ),
    ],
  },
  {
    name: "product-design",
    budget: 1800,
    needs: [("Deviations", "where the build differs from the design, and why")],
  },
  {
    name: "visual",
    budget: 1200,
    needs: [
      (
        "Differences", "spacing, type, colour, motion that differ from the reference",
      ),
    ],
  },
  {
    name: "business",
    budget: 900,
    needs: [
      ("Impact", "who (customers, operations, revenue), how much, for how long"),
      ("Next", "what happens next and what you need from them, if anything"),
    ],
  },
]

///|
pub(all) suberror Refused {
  Refused(String)
}

///|
/// The audience a name or an alias stands for.
pub fn audience(name : StringView) -> String raise Refused {
  let key = match fold(trim(name)) {
    "dev" | "engineer" | "coder" => "programmer"
    "arch" => "architect"
    "qa" | "sre" | "stability" => "quality"
    "manager" | "leader" | "boss" | "tl" => "lead"
    "pm" | "product" | "logic" => "product-logic"
    "design" | "ux" => "product-design"
    "ui" | "visuals" => "visual"
    "biz" | "owner" => "business"
    other => other
  }
  if audiences.iter().any(known => known.name == key) {
    return key
  }
  let quoted = if name.contains("'") && !name.contains("\"") {
    "\"\{name}\""
  } else {
    "'\{name}'"
  }
  let known = join(audiences.map(known => known.name[:]), ", ")
  raise Refused("unknown audience \{quoted} (one of: \{known})")
}

///|
/// The readers in `--for lead,quality`.
pub fn readers(raw : StringView) -> Array[String] raise Refused {
  let known = []
  for name in raw.replace_all(old="，", new=",").split(",") {
    if trim(name).is_empty() {
      continue
    }
    let reader = audience(trim(name))
    if known.contains(reader) {
      raise Refused("`\{reader}` is named twice in --for")
    }
    known.push(reader)
  }
  known
}

///|
/// A message that names its own reader on its first line, `For: quality` or `读者：quality`: the reader, the rest.
pub fn addressed(text : StringView) -> (String, StringView)? {
  lexmatch fold(text) {
    (
      re"^[[:space:]\u{4}]*[*_]*(?:for|reader|读者)[*_]*[[:space:]\u{4}]*[:：][[:space:]\u{4}]*[*_`]*" +
      (re"[a-z\-]+" as name) +
      re"[*_`]*[ \t]*(?:\r?\n|$)",
      after=rest,
    ) => {
      let known = audience(name) catch { _ => return None }
      Some((known, text[text.length() - rest.length():]))
    }
    _ => None
  }
}

///|
/// Whether a line speaks to a need: the words that show it, in English and in Chinese.
fn speaks_to(need : String, line : StringView) -> Bool {
  let english = words_only(line, offsets=false)
  match need {
    "Proof" =>
      english =~ (
        re"proof|proven|evidence|verified|\btest(?:s|ed)?\b|\bchecks?\b|\bpass(?:es|ed)?\b",
        after=_,
      ) ||
      line =~ (re"证明|验证|证据|测试|检查|通过", after=_)
    "Trade-offs" =>
      english =~ (
        re"trade-?offs?|alternatives?|rejected|instead of|\bcosts?\b",
        after=_,
      ) ||
      line =~ (re"取舍|权衡|备选|代价|放弃|没有选", after=_)
    "Coverage" =>
      english =~ (
        re"coverage|covered|integration|end.to.end|\be2e\b|\btest(?:s|ed)?\b",
        after=_,
      ) ||
      line =~ (re"覆盖|测试|端到端", after=_)
    "Failure and rollback" =>
      english =~ (
        re"roll(?:ed|s)?[ \-]?back|\bundo(?:ne)?\b|\brevert|\bfail(?:s|ed|ure)?\b",
        after=_,
      ) ||
      line =~ (re"回滚|回退|撤回|失败|故障", after=_)
    "Ask" =>
      english =~ (
        re"\bask\b|\bdeci(?:de|sions?)\b|\bapprov(?:e|al)\b|your call|\bneed(?:s|ed)?\b[^.\n]{0,20}\byou\b|(?:nothing|no action)[^.\n]{0,12}\bneeded\b",
        after=_,
      ) ||
      line =~ (
        re"决定|决策|批准|拍板|需要你|请你|无需|不需要",
        after=_,
      )
    "Open decisions" =>
      english =~ (
        re"open (?:decisions?|questions?)|\bdefaults?\b|\bassum|\bdeci(?:de|sions?)\b",
        after=_,
      ) ||
      line =~ (re"待定|待决|默认|假设|决定", after=_)
    "Deviations" =>
      english =~ (
        re"deviat|\bdiffer|match(?:es)? the design|as designed",
        after=_,
      ) ||
      line =~ (re"偏差|偏离|差异|不一致|不同|与设计", after=_)
    "Differences" =>
      english =~ (
        re"\bdiffer|\bgaps?\b|match(?:es)? the (?:design|reference)",
        after=_,
      ) ||
      line =~ (re"差异|差别|不一致|不同|与设计", after=_)
    "Impact" =>
      english =~ (
        re"\bimpact|\baffect|\bcustomers?\b|\busers?\b|\brevenue\b|\borders?\b",
        after=_,
      ) ||
      line =~ (re"影响|客户|用户|收入|订单", after=_)
    _ =>
      english =~ (re"\bnext\b|\bneed(?:s|ed)?\b[^.\n]{0,20}\byou\b", after=_) ||
      line =~ (re"接下来|下一步|后续|需要", after=_)
  }
}

///|
/// A heading or a label alone is a promise: something has to follow it before the next one.
fn is_label(line : StringView) -> Bool {
  fold(line) =~ re"^(?:#+[[:space:]\u{4}].*|[\-*+]?[[:space:]\u{4}]*(?:\*\*|__)[^*_]+(?:\*\*|__)[[:space:]\u{4}]*[:：—\-]*|[^:：.。]{1,40}[:：])$"
}

///|
/// Problems with a report for `reader`: the shape within their budget, and what they need that is not there.
pub fn lint_for(text : StringView, reader : String) -> Array[String] {
  guard audiences.iter().find_first(known => known.name == reader)
    is Some(known) else {
    lint(text)
  }
  let problems = lint(text, budget=known.budget)
  if trim(text).is_empty() {
    return problems
  }
  let prose = strip_fences(text)
  let kept = lines(prose).map(trim).filter(line => !line.is_empty())
  for need in known.needs {
    let (name, asks) = need
    let mut said = false
    for i, line in kept {
      if speaks_to(name, line) &&
        (!is_label(line) || (i + 1 < kept.length() && !is_label(kept[i + 1]))) {
        said = true
        break
      }
    }
    if !said {
      problems.push(
        "nothing for what the \{reader} needs under \"\{name}\" — \{asks}. If there is nothing, say so in a line",
      )
    }
  }
  problems
}
