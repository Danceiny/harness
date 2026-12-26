//! `harness report lint` and nothing else, for a fair comparison: the product's own `report.rs` and
//! `readers.rs`, with stand-ins for the parts of the crate they name (no task in hand, default settings).
use std::io::Read;

#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => { return Err($crate::util::HarnessError(format!($($arg)*))) };
}
pub mod util {
    #[derive(Debug)]
    pub struct HarnessError(pub String);
    pub type Result<T> = std::result::Result<T, HarnessError>;
    include!("truncate.rs");
    pub fn one_line(text: &str, limit: usize) -> String { truncate(text, limit) }
}
pub mod config {
    pub struct ReportConfig {
        pub audience: String,
        pub lint_over_chars: i64,
        pub lead_max_chars: i64,
        pub max_chars: i64,
        pub max_highlights: i64,
        pub check_hedging: bool,
    }
    impl Default for ReportConfig {
        fn default() -> Self {
            Self { audience: String::new(), lint_over_chars: 800, lead_max_chars: 200, max_chars: 6000, max_highlights: 5, check_hedging: true }
        }
    }
    pub struct Engineer { pub report: ReportConfig }
    pub fn load_engineer() -> crate::util::Result<Engineer> { Ok(Engineer { report: ReportConfig::default() }) }
}
pub mod tasks {
    pub struct Task { pub reader: String }
}
#[path = "../../../../rust/src/report.rs"]
#[allow(dead_code, unused_imports)]
mod report;
#[path = "../../../../rust/src/readers.rs"]
#[allow(dead_code, unused_imports)]
mod readers;
mod hypotheses {
    include!("hypotheses.rs");
}

fn check(text: &str, asked: &[&'static str]) -> util::Result<Vec<String>> {
    let cfg = config::ReportConfig::default();
    let addressed = readers::addressed(text);
    let reader = asked.first().copied().or(addressed.map(|(reader, _)| reader));
    let text = addressed.map_or(text, |(_, rest)| rest);
    let mut problems = match reader {
        Some(reader) => readers::lint(text, &cfg, reader)?,
        None => report::lint(text, Some(&cfg), None)?,
    };
    problems.extend(hypotheses::problem(text));
    Ok(problems)
}

/// `rust-slice twice FILE READER`: microseconds of the first check in a process, and of the median of the 200 after it.
fn twice() -> util::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let (text, asked) = (std::fs::read_to_string(&args[0]).expect("a file"), readers::list(&args[1])?);
    let mut took = Vec::new();
    for _ in 0..201 {
        let start = std::time::Instant::now();
        std::hint::black_box(check(&text, &asked)?);
        took.push(start.elapsed().as_secs_f64() * 1e6);
    }
    let first = took.remove(0);
    took.sort_by(f64::total_cmp);
    println!("first {first:.0} then {:.0}", took[100]);
    Ok(())
}

fn run() -> util::Result<i32> {
    let mut file = String::from("-");
    let mut asked = String::new();
    let mut args = std::env::args().skip(2);
    while let Some(arg) = args.next() {
        if arg == "--for" { asked = args.next().unwrap_or_default() } else { file = arg }
    }
    let asked = readers::list(&asked)?;
    if asked.len() > 1 {
        bail!("--for names {} readers for 1 file(s): name one for each file, in the same order", asked.len());
    }
    let text = if file == "-" {
        let mut raw = String::new();
        std::io::stdin().read_to_string(&mut raw).map_err(|error| util::HarnessError(error.to_string()))?;
        raw
    } else {
        std::fs::read_to_string(&file).map_err(|error| util::HarnessError(format!("{file}: {error}")))?
    };
    let problems = check(&text, &asked)?;
    for problem in &problems { println!("- {problem}") }
    if problems.is_empty() { println!("A pyramid: conclusion first, key points marked, inside the budget.") }
    Ok(if problems.is_empty() { 0 } else { 2 })
}

/// `rust-slice root`: what almost every harness command does first, ask git where the repository is.
fn root() -> i32 {
    let git = std::process::Command::new("git").args(["rev-parse", "--show-toplevel"]).output().expect("git runs");
    print!("{}", String::from_utf8_lossy(&git.stdout));
    git.status.code().unwrap_or(1)
}

/// `rust-slice patterns FILE COMMAND`: compile every pattern in the file, one a line, as the product compiles a
/// policy, and try each on the command.
fn patterns() {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let (text, start) = (std::fs::read_to_string(&args[0]).expect("a file"), std::time::Instant::now());
    let (mut taken, mut hits) = (0, 0);
    for line in text.lines() {
        if let Ok(known) = fancy_regex::Regex::new(&format!("(?s){line}")) {
            taken += 1;
            hits += known.is_match(&args[1]).unwrap_or(false) as i32;
        }
    }
    println!("{taken} of {} compiled, {hits} match, {} us", text.lines().count(), start.elapsed().as_micros());
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("patterns") {
        return patterns();
    }
    if std::env::args().nth(1).as_deref() == Some("root") {
        std::process::exit(root());
    }
    if std::env::args().nth(1).as_deref() == Some("twice") {
        return twice().expect("a report");
    }
    std::process::exit(run().unwrap_or_else(|error| { eprintln!("harness: {}", error.0); 1 }))
}
