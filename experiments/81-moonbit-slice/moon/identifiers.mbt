///|
/// The shapes of an identifier, over `ascii_only` text. A `Regex` and not `lexmatch`: the search goes on from
/// the middle of a text, where `\b` has to see the character before.
let ids : Regex = re"\b(?:[TERM]-[a-zA-Z0-9_\-]+|[a-fA-F0-9]{8}-(?:[a-fA-F0-9]{4}-){3}[a-fA-F0-9]{12}|[a-fA-F0-9]{7,64}|(?:[Pp][Rr]|[Ii][Ss\u{3}][Ss\u{3}][Uu][Ee])[[:space:]\u{4}]*#?[0-9\u{2}]+|[Hh][Tt][Tt][Pp][[:space:]\u{4}]+[45][0-9\u{2}][0-9\u{2}]|(?:[Ss\u{3}][Tt][Aa][Tt][Uu][Ss\u{3}]|[Cc][Oo][Dd][Ee])[[:space:]\u{4}]*=[[:space:]\u{4}]*[0-9\u{2}]+|[A-Z]{2,12}-[0-9\u{2}]+|[a-zA-Z]{1,16}[_\-][A-Za-z0-9_\-]{3,}|[0-9]+|[A-Za-z0-9]{12,})\b|#[0-9\u{2}]+"

///|
/// Where a generic field name at the end of a folded text starts.
fn field_at(folded : StringView) -> Int32? {
  lexmatch folded {
    (
      re"(?:^|[[:space:]\u{4}])(?:api|endpoint|id|uuid|sha|pr|issue|commit|task|evidence|approval|request|order|ticket|error|status)(?:[[:space:]\u{4}]*(?:id|number|code))?$|(?:接口|订单|任务|证据|审批|工单|错误|状态|用户|请求|提交|记录)(?:号|编号|码|id)?$",
      before~,
    ) => Some(before.length())
    _ => None
  }
}

///|
fn is_field(text : StringView) -> Bool {
  field_at(fold(text)) is Some(_)
}

///|
/// The value of an explicit ID field, `ID: 123`.
fn labeled(cell : StringView) -> StringView? {
  lexmatch fold(cell) {
    re"^(?:[a-z]+[ _\-]?)?(?:id|uuid|编号|标识符)[[:space:]\u{4}]*[:：=][[:space:]\u{4}]*" +
    (re"[a-z0-9][a-z0-9_.\-]*" as value) +
    re"$" => Some(cell[cell.length() - value.length():])
    _ => None
  }
}

///|
fn is_ascii_digit(c : Char) -> Bool {
  c is ('0'..<='9')
}

///|
fn is_hex(c : Char) -> Bool {
  c is ('0'..<='9' | 'a'..<='f' | 'A'..<='F')
}

///|
fn is_generic(label : StringView) -> Bool {
  match label.to_owned().to_lower() {
    ""
    | "see"
    | "use"
    | "the"
    | "check"
    | "run"
    | "please"
    | "passed"
    | "failed"
    | "done"
    | "is"
    | "the task is"
    | "task id"
    | "see task"
    | "本次"
    | "当前"
    | "这是"
    | "已提交"
    | "已创建"
    | "等待"
    | "已通过测试"
    | "测试通过"
    | "任务编号为"
    | "审批编号为"
    | "证据编号为"
    | "请看"
    | "见"
    | "参见"
    | "查看"
    | "调用"
    | "使用"
    | "请求"
    | "供应商"
    | "编号"
    | "已完成"
    | "结果"
    | "通过"
    | "请批准"
    | "call" => true
    _ => false
  }
}

///|
/// Whether what matched the shape of an identifier is one: not an amount, a word or a part of a path.
fn is_identifier(
  id : StringView,
  before : StringView,
  after : StringView,
  explicit : Bool,
) -> Bool {
  if before is [.., '/' | '.'] || after is ['/', ..] {
    return false
  }
  if trim_end_by(before, c => !is_space(c)) is start &&
    before[start.length():].contains("://") {
    return false
  }
  if id.iter().all(is_ascii_digit) {
    return explicit &&
      !(trim_start_by(after, is_space)
      is ['.' | '%' | '元' | '个' | '次' | '天' | '条' | '年', ..])
  }
  let hex = id.iter().all(is_hex)
  let digits = id.iter().filter(is_ascii_digit).count()
  if id.length() >= 12 &&
    !hex &&
    digits < 3 &&
    id.iter().all(c => c is ('a'..<='z' | 'A'..<='Z' | '0'..<='9')) {
    return false
  }
  digits > 0 || (explicit && hex && id.length() is (7..<=64))
}

///|
/// Whether the text before an identifier says what it is. A previous identifier cannot.
fn is_named(before : StringView, prefix : StringView, from : Int32) -> Bool {
  let context = if from > prefix.length() { ""[:] } else { prefix[from:] }
  let clause = trim_end_by(context, c => {
    !(c is ('。' | '，' | '；' | ',' | ';' | '!' | '?' | '！' | '？'))
  })
  let context = trim(context[clause.length():])
  let label = match field_at(fold(context)) {
    Some(at) => context[:at]
    None => context
  }
  let edge = c => !is_alphanumeric(c)
  if !is_generic(trim_end_by(trim_start_by(label, edge), edge)) {
    return true
  }
  // A path and the ID may share one parenthesis after a name.
  let name = trim_end_by(before, c => !(c is ('(' | '（')))
  guard name is [.. name, _] else { false }
  let rest = before[name.length() + 1:]
  !rest.contains(")") &&
  !rest.contains("）") &&
  rest.contains("/") &&
  !trim(name).is_empty()
}

///|
/// Check each reference independently: an identifier needs a name beside it. At most four are reported.
fn identifier_problems(text : StringView) -> Array[String] {
  let problems = []
  let columns = []
  let mut in_table = false
  let bar = c => c == '|'
  for line in lines(strip_fences(text)) {
    let row = trim_end_by(trim_start_by(trim(line), bar), bar)
    let header = !in_table
    in_table = row.contains("|")
    if !in_table {
      columns.clear()
    }
    for i, raw in row.split("|").collect() {
      let raw = re"(?:^|`)(?:harness |approve |deny |git (?:show|checkout|revert) )[^`]*".replace_by(
        trim(raw),
        _ => " ",
      )
      let cell = trim(
        String::from_iter(raw.iter().filter(c => !(c is ('*' | '`')))),
      ).to_owned()
      if header && in_table && is_field(cell) {
        columns.push(i)
      }
      if labeled(cell) is Some(id) {
        problems.push(hint(id))
        if problems.length() == 4 {
          return problems
        }
        continue
      }
      let mut previous_end = 0
      for found in ids.find(ascii_only(cell)) {
        let start = found.before().length()
        let end = start + found.content().length()
        let (before, id, after) = (cell[:start], cell[start:end], cell[end:])
        let prefix = trim_end_by(before, c => {
          c is (' ' | ':' | '：' | '#' | '=' | '(' | '（' | '[' | '【')
        })
        let explicit = is_field(prefix) ||
          columns.contains(i) ||
          after.has_prefix("接口") ||
          after.has_prefix(" API")
        if !is_identifier(id, before, after, explicit) {
          continue
        }
        let from = previous_end
        previous_end = end
        if !is_named(before, prefix, from) {
          problems.push(hint(id))
          if problems.length() == 4 {
            return problems
          }
        }
      }
    }
  }
  problems
}

///|
fn hint(id : StringView) -> String {
  "Explain what \{truncate(id, 80)} refers to first, then put it in parentheses. If unknown, say so. Never guess."
}
