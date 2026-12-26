///|
/// `harness-moon lint [FILE|-] [--for AUDIENCE]`: what `harness report lint` says with no task in hand.
fn main {
  if @env.args() is [_, "root", ..] {
    return root()
  }
  if @env.args() is [_, "patterns", file, command] {
    return patterns(file, command)
  }
  if @env.args() is [_, "policy", command] {
    let start = @bench.monotonic_clock_start()
    let hits = @slice.policy_hits(command)
    let took = @bench.monotonic_clock_end(start).to_int()
    println("compiled with the program, \{hits} match, \{took} us")
    return
  }
  if @env.args() is [_, "twice", file, reader] {
    return twice(file, reader)
  }
  let (file, asked) = for args = @env.args()[2:], file = "-", asked = "" {
    match args {
      [] => break (file, asked)
      ["--for", name, .. rest] => continue rest, file, name
      [name, .. rest] => continue rest, name, asked
    }
  }
  let asked = @slice.readers(asked) catch { Refused(why) => refuse(why) }
  if asked.length() > 1 {
    refuse(
      "--for names \{asked.length()} readers for 1 file(s): name one for each file, in the same order",
    )
  }
  let raw = if file == "-" {
    @stdio.stdin.read_all()
  } else {
    @fs.read_binary(file) catch {
      _ => refuse("\{file}: No such file or directory (os error 2)")
    }
  }
  let text = @utf8.decode(raw) catch {
    _ =>
      refuse(
        "\{if file == "-" { "" } else { "\{file}: " }}stream did not contain valid UTF-8",
      )
  }
  let problems = check(text, asked)
  if problems.is_empty() {
    println(
      "A pyramid: conclusion first, key points marked, inside the budget.",
    )
  } else {
    for problem in problems {
      println("- \{problem}")
    }
    @env.exit(2)
  }
}

///|
fn check(text : StringView, asked : Array[String]) -> Array[String] {
  let (named, text) = match @slice.addressed(text) {
    Some((reader, rest)) => (Some(reader), rest)
    None => (None, text)
  }
  let problems = match
    (if asked is [reader, ..] { Some(reader) } else { named }) {
    Some(reader) => @slice.lint_for(text, reader)
    None => @slice.lint(text)
  }
  if @slice.cause_problem(text) is Some(problem) {
    problems.push(problem)
  }
  problems
}

///|
/// `harness-moon twice FILE READER`: microseconds of the first check in a process, and of the median of the
/// 200 after it.
async fn twice(file : String, reader : String) -> Unit {
  let text = @utf8.decode(@fs.read_binary(file))
  let asked = @slice.readers(reader)
  let took = []
  for _ in 0..<201 {
    let start = @bench.monotonic_clock_start()
    let problems = check(text, asked)
    took.push(@bench.monotonic_clock_end(start))
    ignore(problems.length())
  }
  let first = took.remove(0)
  took.sort()
  println("first \{first.to_int()} then \{took[100].to_int()}")
}

///|
/// `harness-moon patterns FILE COMMAND`: compile every pattern in the file, one a line, as a program that reads
/// its policy has to, and try each on the command.
async fn patterns(file : String, command : String) -> Unit {
  let text = @utf8.decode(@fs.read_binary(file))
  let start = @bench.monotonic_clock_start()
  let mut taken = 0
  let mut hits = 0
  let mut all = 0
  let refused = []
  for line in text.split("\n") {
    if line.is_empty() {
      continue
    }
    all += 1
    let known = @string.Regex(line) catch {
      error => {
        refused.push(error.to_string())
        continue
      }
    }
    taken += 1
    if known.execute(command) is Some(_) {
      hits += 1
    }
  }
  let took = @bench.monotonic_clock_end(start).to_int()
  println("\{taken} of \{all} compiled, \{hits} match, \{took} us")
  for why in refused {
    eprintln(why)
  }
}

///|
/// `harness-moon root`: what almost every harness command does first, ask git where the repository is.
async fn root() -> Unit {
  let git = @process.run(
    "git",
    ["rev-parse", "--show-toplevel"],
    stdout=Collect,
    stderr=Collect,
  )
  @stdio.stdout.write(@utf8.encode(git.stdout_text()))
  if git.exit_code != 0 {
    @env.exit(git.exit_code)
  }
}

///|
fn[T] refuse(why : String) -> T {
  eprintln("harness: \{why}")
  @env.exit(1)
}
