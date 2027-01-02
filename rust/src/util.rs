//! Small shared helpers: time, ids, atomic files, locks, git.
//!
//! Every module stands on this one, so it stays free of harness concepts: a
//! function here either answers a question about the clock or the file system, or
//! it is a wrapper an engineer would otherwise write five times.
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::marker::PhantomData;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, Local, NaiveDate, TimeZone, Timelike, Utc};
use regex::Regex;
use serde_json::{Map, Value};
use sha2::Digest;
use unicode_width::UnicodeWidthChar;

pub const EXIT_OK: i32 = 0;
pub const EXIT_ERROR: i32 = 1;
/// A hook refused: the agent tool takes exit 2 as "do not run it", with stderr as the reason.
pub const EXIT_REFUSED: i32 = 2;
/// An action needs the human's yes.
pub const EXIT_ASK: i32 = 3;
/// Denied — and the only code for "only the human may do this".
pub const EXIT_DENY: i32 = 4;
pub const EXIT_USAGE: i32 = 64;

/// A moment in time, always UTC; the seconds are whole, as they are everywhere harness writes a time.
pub type Moment = DateTime<Utc>;

/// A user-facing error: the CLI prints the message and exits with `exit_code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessError {
    pub message: String,
    pub exit_code: i32,
}

impl HarnessError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            exit_code: EXIT_ERROR,
        }
    }

    /// Only the human may do this. Exit 4, like a denied authorization: refused, not failed.
    pub fn refused(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            exit_code: EXIT_DENY,
        }
    }

    pub fn with_exit(exit_code: i32, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            exit_code,
        }
    }

    /// The same error with another exit code.
    pub fn at(self, exit_code: i32) -> Self {
        Self { exit_code, ..self }
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for HarnessError {}

impl From<io::Error> for HarnessError {
    fn from(error: io::Error) -> Self {
        Self::new(error.to_string())
    }
}

pub type Result<T, E = HarnessError> = std::result::Result<T, E>;

/// Return a [`HarnessError`] built from a format string.
#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => { return Err($crate::util::HarnessError::new(format!($($arg)*))) };
}

// --- time ---------------------------------------------------------------------------------------------

/// The whole seconds of a moment, as harness records them.
pub fn truncate_seconds<Tz: TimeZone>(moment: DateTime<Tz>) -> DateTime<Tz> {
    moment.with_nanosecond(0).unwrap_or(moment)
}

/// Current UTC time. `HARNESS_NOW` (ISO 8601) pins it, for tests and replays.
///
/// An invalid `HARNESS_NOW` is a broken environment rather than a condition a caller can handle: it is
/// reported and ends the process, as it was when harness was written in Python.
pub fn now() -> Moment {
    match try_now() {
        Ok(moment) => moment,
        Err(error) => {
            eprintln!("harness: {}", error);
            std::process::exit(EXIT_ERROR);
        }
    }
}

pub fn try_now() -> Result<Moment> {
    match std::env::var("HARNESS_NOW") {
        Ok(fake) if !fake.is_empty() => parse_iso(&fake),
        _ => Ok(truncate_seconds(Utc::now())),
    }
}

/// How long to wait for git, for another program or for a lock. `limit` is for a machine on which they answer in
/// milliseconds: `HARNESS_PATIENCE` makes every such wait at least so many seconds long. On a clock that `HARNESS_NOW`
/// pins no time passes, and no unit test is about how fast this machine is: there a limit ends only what hangs.
/// Who has no time left waits for nothing.
pub fn patience(limit: Duration) -> Duration {
    if limit.is_zero() {
        return limit;
    }
    #[cfg(test)]
    let least = crate::testutil::patience();
    #[cfg(not(test))]
    let least = {
        let asked = |name: &str| std::env::var(name).unwrap_or_default();
        least_wait(&asked("HARNESS_PATIENCE"), &asked("HARNESS_NOW"))
    };
    limit.max(least)
}

/// What takes longer than this hangs, on any machine.
pub const HANGS: Duration = Duration::from_secs(600);

/// The shortest wait that these values of `HARNESS_PATIENCE` and `HARNESS_NOW` allow.
fn least_wait(patience: &str, now: &str) -> Duration {
    match patience.trim().parse() {
        Ok(seconds) => Duration::from_secs(seconds),
        Err(_) if now.is_empty() => Duration::ZERO,
        Err(_) => HANGS,
    }
}

/// ``2026-12-17T13:40:00Z`` — the one form harness writes.
pub fn iso(moment: Moment) -> String {
    moment.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

struct Split {
    naive: chrono::NaiveDateTime,
    /// Seconds east of UTC; `None` when the text names no offset (a wall-clock reading).
    offset: Option<i32>,
}

fn split_iso(raw: &str) -> Option<Split> {
    let (date, rest) = raw.split_once(['T', 't', ' ']).unwrap_or((raw, ""));
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    if rest.is_empty() {
        return Some(Split {
            naive: date.and_hms_opt(0, 0, 0)?,
            offset: None,
        });
    }
    let (clock, offset) = match rest.find(['Z', 'z', '+', '-']) {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    let fields: Vec<&str> = clock.split(':').collect();
    let (hours, minutes, seconds) = match fields[..] {
        [h] => (h, "0", "0"),
        [h, m] => (h, m, "0"),
        [h, m, s] => (h, m, s),
        _ => return None,
    };
    let (whole, fraction) = match seconds.split_once(['.', ',']) {
        Some((w, f)) => (w, f),
        None => (seconds, ""),
    };
    let hour: u32 = hours.parse().ok()?;
    let minute: u32 = minutes.parse().ok()?;
    let second: u32 = whole.parse().ok()?;
    let mut nanos = 0u32;
    for (index, digit) in fraction.chars().take(9).enumerate() {
        nanos += digit.to_digit(10)? * 10u32.pow(8 - index as u32);
    }
    let naive = date.and_hms_nano_opt(hour, minute, second, nanos)?;
    let offset = match offset.trim_start_matches(['Z', 'z']) {
        "" if !offset.is_empty() => Some(0),
        "" => None,
        signed => {
            let sign = if signed.starts_with('-') { -1 } else { 1 };
            let digits: String = signed
                .trim_start_matches(['+', '-'])
                .chars()
                .filter(|c| *c != ':')
                .collect();
            let (hours, rest) = digits.split_at(2.min(digits.len()));
            let hours: i32 = hours.parse().ok()?;
            let minutes: i32 = rest.get(..2).and_then(|m| m.parse().ok()).unwrap_or(0);
            let secs: i32 = rest
                .get(2..)
                .and_then(|s| s.split('.').next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            Some(sign * (hours * 3600 + minutes * 60 + secs))
        }
    };
    Some(Split { naive, offset })
}

/// An ISO 8601 time as UTC. A reading without an offset is a wall clock on this machine.
pub fn parse_iso(text: &str) -> Result<Moment> {
    let message = || HarnessError::new(format!("not an ISO 8601 time: {:?}", text));
    let split = split_iso(text.trim()).ok_or_else(message)?;
    let moment = match split.offset {
        Some(seconds) => FixedOffset::east_opt(seconds)
            .and_then(|zone| zone.from_local_datetime(&split.naive).single())
            .map(|m| m.with_timezone(&Utc)),
        None => Local
            .from_local_datetime(&split.naive)
            .earliest()
            .map(|m| m.with_timezone(&Utc)),
    }
    .ok_or_else(message)?;
    Ok(truncate_seconds(moment))
}

/// A wall-clock reading on this machine, as UTC — with the offset in force on that day, not today's.
pub fn from_wall_clock(naive: chrono::NaiveDateTime) -> Option<Moment> {
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|m| truncate_seconds(m.with_timezone(&Utc)))
}

/// The wall clock of this machine for a moment.
pub fn to_wall_clock(moment: Moment) -> chrono::NaiveDateTime {
    moment.with_timezone(&Local).naive_local()
}

/// ``2026-12-17 21:40 +08 Thu`` — what a person reads off a wall clock.
pub fn local_stamp(moment: Moment) -> String {
    let local = moment.with_timezone(&Local);
    let offset = local.format("%z").to_string();
    let short = if offset.ends_with("00") {
        offset[..3].to_string()
    } else {
        format!("{}:{}", &offset[..3], &offset[3..])
    };
    format!(
        "{} {} {}",
        local.format("%Y-%m-%d %H:%M"),
        short,
        local.format("%a")
    )
}

fn duration_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(w|d|h|m|s)").expect("duration pattern"))
}

fn unit_seconds(unit: &str) -> f64 {
    match unit.to_ascii_lowercase().as_str() {
        "w" => 604800.0,
        "d" => 86400.0,
        "h" => 3600.0,
        "m" => 60.0,
        _ => 1.0,
    }
}

/// ``90m``, ``1h30m``, ``2d``, ``1.5h``.
pub fn parse_duration(text: &str) -> Result<chrono::TimeDelta> {
    let raw = text.trim().to_lowercase();
    let (mut position, mut seconds) = (0usize, 0f64);
    for found in duration_pattern().captures_iter(&raw) {
        let whole = found.get(0).expect("group 0 always matches");
        if !raw[position..whole.start()].trim().is_empty() {
            break;
        }
        let (_, [amount, unit]) = found.extract();
        seconds += amount.parse::<f64>().unwrap_or(0.0) * unit_seconds(unit);
        position = whole.end();
    }
    if position == 0 || !raw[position..].trim().is_empty() {
        bail!("not a duration: {:?} (try 90m, 1h30m, 2d)", text);
    }
    time_delta(seconds as i64)
}

/// Whole seconds as a delta that can be added to a moment; more than time itself holds is an error.
pub fn time_delta(seconds: i64) -> Result<chrono::TimeDelta> {
    chrono::TimeDelta::try_seconds(seconds)
        .ok_or_else(|| HarnessError::new("that is more time than there is"))
}

fn time_of_day(raw: &str) -> Option<(u32, u32)> {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    let found = PATTERN
        .get_or_init(|| Regex::new(r"^\d{1,2}:\d{2}$").expect("time of day"))
        .captures(raw)?;
    let mut parts = found[0].split(':');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// A deadline: a duration from now, ``HH:MM`` local (today, else tomorrow), or ISO.
pub fn parse_when(text: &str, base: Option<Moment>) -> Result<Moment> {
    let base = base.unwrap_or_else(now);
    let raw = text.trim();
    if let Some((hour, minute)) = time_of_day(raw) {
        let bad = || HarnessError::new(format!("not a time of day: {:?}", text));
        if hour > 23 || minute > 59 {
            return Err(bad());
        }
        // Wall-clock arithmetic: "09:00" tomorrow is 09:00 on the clock even when the clocks change tonight.
        let today = to_wall_clock(base).date();
        let mut target = today.and_hms_opt(hour, minute, 0).ok_or_else(bad)?;
        if target <= to_wall_clock(base) {
            target = today
                .succ_opt()
                .and_then(|d| d.and_hms_opt(hour, minute, 0))
                .ok_or_else(bad)?;
        }
        return from_wall_clock(target).ok_or_else(bad);
    }
    static SEQUENCE: OnceLock<Regex> = OnceLock::new();
    if SEQUENCE
        .get_or_init(|| {
            Regex::new(r"^(\d+(?:\.\d+)?\s*[wdhmsWDHMS]\s*)+$").expect("duration sequence")
        })
        .is_match(raw)
    {
        return base
            .checked_add_signed(parse_duration(raw)?)
            .ok_or_else(|| HarnessError::new("that is more time than there is"));
    }
    parse_iso(raw)
}

/// ``42m``, ``3h10m``, ``2d4h``; negative deltas get a leading minus.
pub fn human_delta(delta: chrono::TimeDelta) -> String {
    let mut seconds = delta.num_seconds();
    let sign = if seconds < 0 { "-" } else { "" };
    seconds = seconds.abs();
    if seconds < 60 {
        return format!("{}{}s", sign, seconds);
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{}{}m", sign, minutes);
    }
    let (hours, minutes) = (minutes / 60, minutes % 60);
    if hours < 24 {
        return format!(
            "{}{}h{}",
            sign,
            hours,
            if minutes != 0 {
                format!("{}m", minutes)
            } else {
                String::new()
            }
        );
    }
    let (days, hours) = (hours / 24, hours % 24);
    format!(
        "{}{}d{}",
        sign,
        days,
        if hours != 0 {
            format!("{}h", hours)
        } else {
            String::new()
        }
    )
}

// --- text and ids --------------------------------------------------------------------------------------

pub const DEFAULT_DIGEST_LENGTH: usize = 12;

/// ``add-retry-to-the-payment-client``: lower case, runs of other characters as one dash.
pub fn slugify(text: &str, limit: usize) -> String {
    // By hand: every hook asks, and compiling an expression for it costs more than the rest of the call.
    let lower = text.to_lowercase();
    let words = lower
        .split(|c: char| !matches!(c, 'a'..='z' | '0'..='9'))
        .filter(|word| !word.is_empty());
    let mut slug: String = words
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .take(limit)
        .collect();
    while slug.ends_with('-') {
        slug.pop();
    }
    // e.g. a title written entirely in CJK
    if slug.chars().count() < 3 {
        return hex(&sha1::Sha1::digest(text.as_bytes()))[..6].to_string();
    }
    slug
}

/// The first ``length`` characters of the SHA-256 of ``text``.
pub fn digest(text: &str, length: usize) -> String {
    hex(&sha2::Sha256::digest(text.as_bytes()))[..length].to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Random bytes from the kernel itself. `/dev/urandom` is a file to open for each id, and where security software
/// looks at every file that is opened, it waits in one line with all the others.
fn random_bytes(count: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; count];
    // SAFETY: the kernel is told how long the buffer is that it writes to.
    #[cfg(target_os = "linux")]
    let given = unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), count, 0) } == count as isize;
    // SAFETY: as above.
    #[cfg(not(target_os = "linux"))]
    let given = unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), count) } == 0;
    if !given {
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    }
    Ok(bytes)
}

/// Random bytes as hex: twice `count` characters.
pub fn random_hex(count: usize) -> Result<String> {
    Ok(hex(&random_bytes(count)?))
}

/// ``E-20261217-ab12cd``: sortable by day, unique without a shared counter.
pub fn new_id(prefix: &str) -> Result<String> {
    Ok(format!(
        "{}-{}-{}",
        prefix,
        now().format("%Y%m%d"),
        hex(&random_bytes(3)?)
    ))
}

/// At most ``limit`` characters, the last one an ellipsis when something was cut.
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

pub const DEFAULT_LINE: usize = 200;

/// Whitespace collapsed, then truncated. Much of what goes through here was written by somebody else, so what a
/// terminal would obey (escape codes, a change of reading direction) counts as whitespace too.
pub fn one_line(text: &str, limit: usize) -> String {
    let obeyed =
        |c: char| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || obeyed(c))
        .filter(|word| !word.is_empty())
        .collect();
    truncate(&words.join(" "), limit)
}

/// Display units: a CJK character counts two, so a budget means the same in any language.
pub fn display_width(text: &str) -> usize {
    text.chars().map(|c| c.width().unwrap_or(0)).sum()
}

/// Path glob where ``**`` spans directories and ``*`` stays inside one.
pub fn glob_match(path: &str, pattern: &str) -> bool {
    fn compile(pattern: &str) -> Regex {
        let chars: Vec<char> = pattern.chars().collect();
        let starts = |i: usize, want: &str| chars[i..].iter().collect::<String>().starts_with(want);
        let mut out = String::from("^");
        let mut i = 0;
        while i < chars.len() {
            if starts(i, "**/") {
                out.push_str("(?:.*/)?");
                i += 3;
            } else if starts(i, "**") {
                out.push_str(".*");
                i += 2;
            } else if chars[i] == '*' {
                out.push_str("[^/]*");
                i += 1;
            } else if chars[i] == '?' {
                out.push_str("[^/]");
                i += 1;
            } else {
                out.push_str(&regex::escape(&chars[i].to_string()));
                i += 1;
            }
        }
        out.push('$');
        Regex::new(&out).expect("glob pattern")
    }
    static CACHE: OnceLock<Mutex<HashMap<String, Regex>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache
        .entry(pattern.to_string())
        .or_insert_with(|| compile(pattern))
        .is_match(path)
}

// --- files ---------------------------------------------------------------------------------------------

pub const DEFAULT_MODE: u32 = 0o644;
pub const PRIVATE_MODE: u32 = 0o600;

thread_local! {
    /// Whether this process has written a record under the engineer home (`paths::home()`) since
    /// [`forget_writes`] was last called. A command that only reads leaves it false, so it can
    /// point the stop gate at the home it used only when it actually wrote there (issue #454,
    /// `crate::gate_home`).
    static WROTE_ENGINEER_HOME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this process wrote a file under the engineer home since the last [`forget_writes`].
pub fn wrote_engineer_home() -> bool {
    WROTE_ENGINEER_HOME.with(|flag| flag.get())
}

/// Start counting the writes under the engineer home from zero.
pub fn forget_writes() {
    WROTE_ENGINEER_HOME.with(|flag| flag.set(false));
}

/// Note a successful write at `path`, for [`wrote_engineer_home`].
fn note_write(path: &Path) {
    if WROTE_ENGINEER_HOME.with(|flag| flag.get()) {
        return; // already known: no more questions asked of the environment
    }
    let home = crate::paths::home();
    let inside = path.starts_with(&home) || {
        let real = realpath(&home);
        path.starts_with(&real)
            || path
                .parent()
                .is_some_and(|parent| parent.exists() && realpath(parent).starts_with(&real))
    };
    if inside {
        WROTE_ENGINEER_HOME.with(|flag| flag.set(true));
    }
}

/// Write ``text`` so that ``path`` is either the old content or the new one, whatever happens in between.
pub fn atomic_write(path: &Path, text: &str, mode: u32) -> Result<()> {
    atomic_replace(path, text, mode)?;
    note_write(path);
    Ok(())
}

/// For machine diagnostics outside engineer homes. Does not resolve an engineer
/// or mark a business write when a hook merely contributes statistics.
pub(crate) fn atomic_replace(path: &Path, text: &str, mode: u32) -> Result<()> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = parent.join(format!(
        ".{}.{}.{}.tmp",
        name,
        hex(&random_bytes(4)?),
        std::process::id()
    ));
    let _unbroken = Unbroken::begin();
    let outcome = (|| -> io::Result<()> {
        let mut handle = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        handle.write_all(text.as_bytes())?;
        drop(handle);
        // chmod, not the creation mode: the umask must not decide what a person can read.
        fs::set_permissions(&temp, fs::Permissions::from_mode(mode))?;
        fs::rename(&temp, path)
    })();
    if let Err(error) = outcome {
        let _ = fs::remove_file(&temp);
        return Err(HarnessError::new(format!("{}: {}", path.display(), error)));
    }
    Ok(())
}

/// While this lives, the signals that ask a process to end wait on this thread: SIGTERM, SIGINT and SIGHUP.
///
/// Claude Code sends a hook that is over its time limit SIGTERM, and SIGKILL a second later. Creating and renaming
/// a file take nearly all the time of a write, so that is where the signal found harness: the new content stayed
/// behind under its temporary name, and what it held was never recorded. What has begun is finished now, and the
/// signal takes its course right after. SIGKILL waits for nobody: what it leaves is for `harness gc`.
///
/// Start no program while this lives. It would inherit the wait, and nobody could ask it to end.
pub struct Unbroken {
    before: libc::sigset_t,
    /// The mask belongs to this thread, so the value stays on it.
    _here: std::marker::PhantomData<*const ()>,
}

impl Unbroken {
    pub fn begin() -> Self {
        // SAFETY: both sets are initialised before use, and only this thread's own mask changes.
        unsafe {
            let mut ending: libc::sigset_t = std::mem::zeroed();
            let mut before: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut ending);
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                libc::sigaddset(&mut ending, signal);
            }
            libc::pthread_sigmask(libc::SIG_BLOCK, &ending, &mut before);
            Self {
                before,
                _here: std::marker::PhantomData,
            }
        }
    }
}

impl Drop for Unbroken {
    fn drop(&mut self) {
        // SAFETY: puts back the mask `begin` found on this thread.
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.before, std::ptr::null_mut());
        }
    }
}

/// The process that wrote a temporary file of [`atomic_write`], from the file's name; `None` for any other name.
pub fn writer_of(name: &str) -> Option<u32> {
    let (rest, pid) = name
        .strip_prefix('.')?
        .strip_suffix(".tmp")?
        .rsplit_once('.')?;
    let (target, random) = rest.rsplit_once('.')?;
    let made_here = !target.is_empty()
        && random.len() == 8
        && random
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        && !pid.starts_with('0');
    pid.parse()
        .ok()
        .filter(|_| made_here && pid.bytes().all(|byte| byte.is_ascii_digit()))
}

/// A JSON file; missing is ``None``, unreadable or malformed is an error that names the file.
pub fn read_json(path: &Path) -> Result<Option<Value>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(HarnessError::new(format!("{}: {}", path.display(), error))),
    };
    Ok(Some(parse_json(&text, &path.display().to_string())?))
}

/// A JSON file, or ``fallback`` when it does not exist.
pub fn read_json_or(path: &Path, fallback: Value) -> Result<Value> {
    Ok(read_json(path)?.unwrap_or(fallback))
}

pub fn parse_json(text: &str, what: &str) -> Result<Value> {
    serde_json::from_str(text)
        .map_err(|error| HarnessError::new(format!("{} is not valid JSON ({})", what, error)))
}

/// Pretty JSON, keys in the order they were given, a newline at the end — the way every harness file reads.
pub fn json_text(value: &Value) -> Result<String> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    text.push('\n');
    Ok(text)
}

pub fn write_json(path: &Path, value: &Value, mode: u32) -> Result<()> {
    atomic_write(path, &json_text(value)?, mode)
}

/// One record as one JSON line.
pub fn json_line(value: &Value) -> Result<String> {
    let mut line =
        serde_json::to_string(value).map_err(|error| HarnessError::new(error.to_string()))?;
    line.push('\n');
    Ok(line)
}

/// An exclusive advisory lock on ``<path>.lock``; many agents share one home.
pub struct LockGuard {
    file: File,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        // SAFETY: `file` is an open descriptor that outlives the call.
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

/// As long as it takes, short of a hang. A caller with a limit of its own has something better to do than wait.
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(15);

pub fn locked(path: &Path, timeout: Duration) -> Result<LockGuard> {
    match locked_within(path, timeout)? {
        Some(guard) => Ok(guard),
        None => bail!("another harness process holds {}.lock", path.display()),
    }
}

/// [`locked`] for a caller that has something better to do than fail: nothing when somebody else still has the
/// lock after ``timeout``.
pub fn locked_within(path: &Path, timeout: Duration) -> Result<Option<LockGuard>> {
    let lock = PathBuf::from(format!("{}.lock", path.display()));
    if let Some(parent) = lock.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o644)
        .open(&lock)?;
    // A hook that has to answer in time waits for a lock no longer than it has ([`crate::deadline`]).
    let asked = if timeout == LOCK_TIMEOUT {
        patience(timeout)
    } else {
        timeout
    };
    let limit = crate::deadline::within(asked);
    let shortened = limit < asked;
    let deadline = Instant::now() + limit;
    loop {
        // SAFETY: `file` is an open descriptor that outlives the call.
        let taken = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        if taken {
            return Ok(Some(LockGuard { file }));
        }
        let error = io::Error::last_os_error();
        if error.kind() != ErrorKind::WouldBlock {
            return Err(HarnessError::new(format!("{}: {}", lock.display(), error)));
        }
        if Instant::now() > deadline {
            if shortened {
                crate::deadline::passed();
            }
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Lock, load, let ``edit`` change it, save.
pub fn update_json(
    path: &Path,
    fallback: Value,
    mode: u32,
    edit: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<()> {
    let _guard = locked(path, LOCK_TIMEOUT)?;
    let mut value = read_json_or(path, fallback)?;
    edit(&mut value)?;
    write_json(path, &value, mode)
}

/// Append one record. One write of an append-only file is atomic for these sizes on local filesystems.
pub fn append_jsonl(path: &Path, record: &Value) -> Result<()> {
    append_text(path, &json_line(record)?)
}

/// Append ``text`` to a file without reading it first.
pub fn append_text(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)?
        .write_all(text.as_bytes())?;
    note_write(path);
    Ok(())
}

/// Every record of a JSON Lines file. A torn line does not take the whole log down.
pub fn read_jsonl(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|line| serde_json::from_str(line.trim()).ok())
        .collect()
}

#[cfg(test)]
thread_local! {
    /// How often this thread added up a folder. It reads every file, so what runs all the time is tested not to.
    pub static SIZED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Bytes held by the files under ``path``, symbolic links counted by themselves.
pub fn dir_size(path: &Path) -> u64 {
    #[cfg(test)]
    SIZED.set(SIZED.get() + 1);
    fn walk(path: &Path, total: &mut u64) {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_dir() => {
                for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                    walk(&entry.path(), total);
                }
            }
            Ok(meta) => *total += meta.len(),
            Err(_) => {}
        }
    }
    let mut total = 0;
    walk(path, &mut total);
    total
}

/// ``12 B``, ``1.5 KB``, ``230.0 MB``.
pub fn human_size(size: u64) -> String {
    let mut size = size as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if size < 1024.0 || unit == "GB" {
            return if unit == "B" {
                format!("{} {}", size as u64, unit)
            } else {
                format!("{:.1} {}", size, unit)
            };
        }
        size /= 1024.0;
    }
    unreachable!("GB is the last unit")
}

/// The path with every symbolic link resolved, as far as it exists.
pub fn realpath(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A directory nobody else is using, under the system temp directory, removed when this value drops.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(prefix: &str) -> Result<Self> {
        let base = std::env::temp_dir();
        for _ in 0..100 {
            let candidate = base.join(format!(
                "{}{}-{}",
                prefix,
                hex(&random_bytes(6)?),
                std::process::id()
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => return Ok(Self(candidate)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        bail!(
            "no free name for a temporary directory under {}",
            base.display()
        )
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

// --- running commands ----------------------------------------------------------------------------------

/// The outcome of one command: exit code, standard output, standard error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// Negative when a signal ended it; `127` when it could not start or ran out of time.
    pub code: i32,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
}

impl Captured {
    /// Both streams decoded and stripped at the ends, the way the shell shows them.
    pub fn text(self) -> (i32, String, String) {
        let decode = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
        (self.code, decode(&self.out), decode(&self.err))
    }
}

pub fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| part.to_string()).collect()
}

/// The code of a command that did not start, or did not end in time.
const NOT_RUN: i32 = 127;

/// Run a command to the end, capturing both streams.
pub fn capture_raw(
    argv: &[String],
    cwd: &Path,
    timeout: Duration,
    extra_env: &[(String, String)],
) -> Captured {
    forget_said();
    capture_reading(argv, cwd, timeout, extra_env, null())
}

/// `/dev/null` as a stream of a child: opened once in the life of this process, and duplicated for each child.
/// `Stdio::null()` opens it for every stream of every child, and where security software looks at every file that is
/// opened, that was a sixth of the time a command took.
pub fn null() -> Stdio {
    static NULL: OnceLock<Option<File>> = OnceLock::new();
    NULL.get_or_init(|| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/null")
            .ok()
    })
    .as_ref()
    .and_then(|null| null.try_clone().ok())
    .map_or_else(Stdio::null, Stdio::from)
}

/// [`capture_raw`] of a command that reads ``stdin``.
pub(crate) fn capture_reading(
    argv: &[String],
    cwd: &Path,
    timeout: Duration,
    extra_env: &[(String, String)],
    stdin: Stdio,
) -> Captured {
    capture_with(argv, stdin, "", cwd, timeout, extra_env, &[])
}

/// [`capture`] for a child that is told what to do on its standard input, and nothing of `without`, which this
/// process has in its environment.
pub fn capture_fed(
    argv: &[String],
    input: &str,
    cwd: &Path,
    timeout: Duration,
    extra_env: &[(String, String)],
    without: &[&str],
) -> (i32, String, String) {
    capture_with(
        argv,
        Stdio::piped(),
        input,
        cwd,
        timeout,
        extra_env,
        without,
    )
    .text()
}

/// The child reads `stdin`; where that is a pipe, `input` is what comes through it.
fn capture_with(
    argv: &[String],
    stdin: Stdio,
    input: &str,
    cwd: &Path,
    timeout: Duration,
    extra_env: &[(String, String)],
    without: &[&str],
) -> Captured {
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]).current_dir(cwd).stdin(stdin);
    // A shell line somebody configured does not speak for the human who started harness.
    if matches!(argv[0].as_str(), "sh" | "/bin/sh") {
        command
            .env_remove("HARNESS_HUMAN_CHANNEL")
            .env_remove(crate::snapshot::accept::SHOWN);
    }
    for key in without {
        command.env_remove(key);
    }
    for (key, value) in extra_env {
        command.env(key, value);
    }
    match run_timed(&mut command, input.as_bytes().to_vec(), timeout) {
        Ok(captured) => captured,
        Err(why) => Captured {
            code: NOT_RUN,
            out: Vec::new(),
            err: why.into_bytes(),
        },
    }
}

/// The text form of [`capture_raw`]: ``(exit code, stdout, stderr)``, never failing on the command's own failure.
pub fn capture(
    argv: &[String],
    cwd: &Path,
    timeout: Duration,
    extra_env: &[(String, String)],
) -> (i32, String, String) {
    capture_raw(argv, cwd, timeout, extra_env).text()
}

/// How long a budget was, in a unit that still says something about it: ``300ms``, ``1.5s``, ``60s``.
/// Every reader that decides a child was cut off looks for the opening, so the opening does not change.
fn timed_out(timeout: Duration) -> String {
    let ms = timeout.as_millis();
    if ms < 1000 {
        format!("timed out after {}ms", ms)
    } else if ms % 1000 == 0 {
        format!("timed out after {}s", ms / 1000)
    } else {
        format!("timed out after {}s", timeout.as_secs_f64())
    }
}

/// How long the parent sleeps between looks at a running child: `FIRST_LOOK`, then what [`next_step`] says, up
/// to `POLL_STEP`. Most children are a `git` that ends in under 2 ms, and every hook waits
/// for two or three of them: a flat 5 ms was most of what they cost. It never sleeps past the deadline, so
/// this is a ceiling on the gap between looks, not a floor under the budget.
const FIRST_LOOK: Duration = Duration::from_micros(200);
const POLL_STEP: Duration = Duration::from_millis(5);

/// The sleep after one of `step`: half as long again.
fn next_step(step: Duration) -> Duration {
    (step * 3 / 2).min(POLL_STEP)
}

/// Run `command` to the end, capturing both streams, or give up on it after `timeout`: [`run_timed_napping`]
/// with the sleep it takes between looks.
fn run_timed(
    command: &mut Command,
    input: Vec<u8>,
    timeout: Duration,
) -> std::result::Result<Captured, String> {
    run_timed_napping(command, input, timeout, std::thread::sleep)
}

/// [`run_timed`] with the sleep between two looks handed to the caller. The loop naps in no other way, so a
/// test that passes one which notes what it was given reads the poll itself: what a clock says a hung child
/// cost is mostly what the machine was doing meanwhile, and on a saturated one it is all of that (#478).
///
/// `stdout` and `stderr` have no timeout of their own: the streams are drained on helper threads while the
/// parent waits, so waiting for a hung child costs no more than the timeout. Starting it, killing it and
/// reaping it are outside that cap: it is a cap on the wait, not on the whole call.
///
/// The drain threads are joined only where what they read is wanted. On the way out of a timeout it is
/// discarded, and joining them there waited for whatever still held the pipe open — a grandchild that
/// outlives the killed child made a 200 ms budget cost 5 s, and one that never ends never returned. That
/// join was two thirds of the cost of a hung child on a busy machine; the threads are left to end on their
/// own, which they do as soon as the dead child's ends of the pipes are closed (#406).
///
/// A hook that has to answer in time waits for no longer than it has ([`crate::deadline`]): what is cut
/// off by that is remembered, so the gate it belongs to knows that it did not hear everything.
///
/// `input` is for a child whose standard input is a pipe; it reads at its own pace, so that is a thread's
/// work too.
fn run_timed_napping(
    command: &mut Command,
    input: Vec<u8>,
    timeout: Duration,
    mut nap: impl FnMut(Duration),
) -> std::result::Result<Captured, String> {
    // Nothing is started that there is no time left to wait for.
    if crate::deadline::left().is_some_and(|left| left.is_zero()) {
        crate::deadline::passed();
        return Err(timed_out(Duration::ZERO));
    }
    let asked = timeout;
    let timeout = crate::deadline::within(timeout);
    let shortened = timeout < asked;
    let spawn = crate::review_timing::stage("spawn");
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    drop(spawn);
    let _wait = crate::review_timing::stage("child_wait");
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    if let Some(mut stdin) = child.stdin.take() {
        // One that ends without reading it all has its reasons: its exit code tells.
        std::thread::spawn(move || feed(&mut stdin, &input));
    }
    let out = std::thread::spawn(move || drain(stdout));
    let err = std::thread::spawn(move || drain(stderr));
    let deadline = Instant::now() + timeout;
    let mut step = FIRST_LOOK; // not a flat POLL_STEP: see there
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                // A flat step reads the deadline only on waking, so it overshoots every budget that is not
                // a multiple of it — and honours no budget shorter than itself at all.
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    let _ = child.kill();
                    let _ = child.wait();
                    if shortened {
                        crate::deadline::passed();
                    }
                    return Err(timed_out(timeout));
                }
                nap(left.min(step));
                step = next_step(step);
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.to_string());
            }
        }
    };
    Ok(Captured {
        code: exit_code(&status),
        out: out.join().unwrap_or_default(),
        err: err.join().unwrap_or_default(),
    })
}

/// Write `bytes` to a child's stdin. A child that ended without reading it is an error here, not our
/// end: `main` leaves SIGPIPE deadly for `harness … | head`, so it is held back for this write alone.
#[cfg(target_vendor = "apple")]
pub fn feed(pipe: &mut std::process::ChildStdin, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    // Here the signal goes to the process, and any thread that does not hold it back dies of it: the
    // mask below is one thread's. So this pipe raises none.
    // SAFETY: the descriptor is open for as long as `pipe` is borrowed.
    if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETNOSIGPIPE, 1) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    pipe.write_all(bytes)
}

/// The same where the signal goes to the thread that wrote.
#[cfg(not(target_vendor = "apple"))]
pub fn feed(pipe: &mut std::process::ChildStdin, bytes: &[u8]) -> std::io::Result<()> {
    // SAFETY: the sets are initialised before use, and this thread's own mask is put back.
    unsafe {
        let mut broken: libc::sigset_t = std::mem::zeroed();
        let mut before: libc::sigset_t = std::mem::zeroed();
        let mut waiting: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut broken);
        libc::sigaddset(&mut broken, libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, &broken, &mut before);
        let written = pipe.write_all(bytes);
        // Take the signal this write raised, or it would arrive when the mask is lifted.
        libc::sigpending(&mut waiting);
        if written.is_err() && libc::sigismember(&waiting, libc::SIGPIPE) == 1 {
            let mut taken = 0;
            libc::sigwait(&broken, &mut taken);
        }
        libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut());
        written
    }
}

fn drain(mut stream: Option<impl Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(stream) = stream.as_mut() {
        let _ = stream.read_to_end(&mut bytes);
    }
    bytes
}

pub(crate) fn exit_code(status: &std::process::ExitStatus) -> i32 {
    match (status.code(), signal_of(status)) {
        (Some(code), _) => code,
        (None, Some(signal)) => -signal,
        (None, None) => 1,
    }
}

#[cfg(unix)]
fn signal_of(status: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

// --- git -------------------------------------------------------------------------------------------------

pub const GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// What to start for `git`.
///
/// On a Mac `/usr/bin/git` is not git but Apple's forwarder: it looks up which developer tools are in use and starts
/// the git in there. That is a second program start in every call, and every hook waits for two or three calls. So
/// where `PATH` leads to the forwarder, harness starts the git behind it, here and wherever else it starts git.
pub(crate) fn git_program() -> PathBuf {
    let path = cfg!(target_os = "macos")
        .then(|| std::env::var_os("PATH"))
        .flatten();
    let chosen = std::env::var_os("DEVELOPER_DIR");
    path.and_then(|path| behind_forwarder(&path, chosen.as_deref(), Path::new("/")))
        .unwrap_or_else(|| PathBuf::from("git"))
}

/// The git that Apple's forwarder would start, if the first git in ``path`` is the forwarder under ``root``. It is
/// in the developer directory that `DEVELOPER_DIR` names (``chosen``), that `xcode-select` was set to, or else in
/// Xcode's or the command line tools'. Nothing when that directory has none: the forwarder says what is wrong then.
fn behind_forwarder(path: &OsStr, chosen: Option<&OsStr>, root: &Path) -> Option<PathBuf> {
    let is_program = |file: &PathBuf| {
        fs::metadata(file)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    let first = std::env::split_paths(path)
        .map(|dir| dir.join("git"))
        .find(is_program)?;
    if first != root.join("usr/bin/git") {
        return None;
    }
    let tools = match chosen.filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => fs::read_link(root.join("var/db/xcode_select_link"))
            .ok()
            .or_else(|| {
                let usual = [
                    "Applications/Xcode.app/Contents/Developer",
                    "Library/Developer/CommandLineTools",
                ];
                usual
                    .iter()
                    .map(|dir| root.join(dir))
                    .find(|dir| dir.is_dir())
            })?,
    };
    // `DEVELOPER_DIR` may name the application alone.
    [
        tools.join("usr/bin/git"),
        tools.join("Contents/Developer/usr/bin/git"),
    ]
    .into_iter()
    .find(is_program)
}

/// The command that runs git with ``args`` in ``root``.
///
/// `-c submodule.recurse=false` on every call: a `submodule.recurse=true` in somebody's git config
/// would otherwise make each `status`, `diff` or `add` recurse into every initialised submodule on
/// its own (and `add` write to the submodule's index), multiplying the work of one command (#746).
/// The user's configuration is not touched.
pub(crate) fn git_argv(root: &Path, args: &[&str]) -> Vec<String> {
    let mut argv = strings(&[
        &git_program().to_string_lossy(),
        "-C",
        &root.to_string_lossy(),
        "-c",
        "submodule.recurse=false",
    ]);
    argv.extend(strings(args));
    argv
}

fn git_raw(
    root: &Path,
    args: &[&str],
    timeout: Duration,
    extra_env: &[(String, String)],
) -> Captured {
    git_reading(root, args, timeout, extra_env, null())
}

fn git_reading(
    root: &Path,
    args: &[&str],
    timeout: Duration,
    extra_env: &[(String, String)],
    stdin: Stdio,
) -> Captured {
    let _timer = crate::review_timing::stage("git");
    let argv = git_argv(root, args);
    // What harness reads must not lock what others write: `git status` would otherwise take `index.lock`
    // to write a refreshed index, and an agent's or a lane worker's `git add` or `git commit` that meets
    // it fails. Writes take their own locks all the same.
    let mut env = vec![("GIT_OPTIONAL_LOCKS".to_string(), "0".to_string())];
    env.extend_from_slice(extra_env);
    capture_reading(&argv, root, patience(timeout), &env, stdin)
}

/// Read-only query with its own environment. Do not cache by argv alone and
/// do not invalidate unrelated reads. Never use this for a command that writes.
pub(crate) fn git_query_with_env(
    root: &Path,
    args: &[&str],
    timeout: Duration,
    extra_env: &[(String, String)],
) -> (i32, String, String) {
    git_raw(root, args, timeout, extra_env).text()
}

/// Run git in ``root``; returns (exit code, stdout, stderr), never fails on git's own failure.
pub fn git(root: &Path, args: &[&str]) -> (i32, String, String) {
    git_timed(root, args, GIT_TIMEOUT, &[])
}

pub fn git_timed(
    root: &Path,
    args: &[&str],
    timeout: Duration,
    extra_env: &[(String, String)],
) -> (i32, String, String) {
    forget_said();
    git_raw(root, args, timeout, extra_env).text()
}

/// A stretch of work that only reads repositories. While one lives, a question ([`git_ask`]) is put to git once: a
/// verdict asks for the same change a dozen times, and starting git is most of what it waits for.
///
/// `HEAD`, the index and the files change. So nothing is remembered outside one, and inside one everything is
/// forgotten as soon as this thread runs a check, or anything else through [`capture_raw`] or [`git`]. What harness
/// writes or starts in another way is not noticed: end the reading before that.
#[must_use = "it lasts for as long as it is held"]
pub struct Reading {
    outermost: bool,
    /// It is of the thread that began it.
    here: PhantomData<*const ()>,
}

thread_local! {
    /// What git said in the reading this thread is in, by the directory and the words.
    static SAID: RefCell<Option<HashMap<(PathBuf, Vec<String>), Captured>>> = const { RefCell::new(None) };
}

impl Reading {
    pub fn begin() -> Self {
        let outermost = SAID.with_borrow_mut(|said| {
            let outermost = said.is_none();
            said.get_or_insert_default();
            outermost
        });
        Self {
            outermost,
            here: PhantomData,
        }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        if self.outermost {
            SAID.set(None);
        }
    }
}

/// A command ran that may have written to a repository: what git said before it holds no longer.
pub(crate) fn forget_said() {
    SAID.with_borrow_mut(|said| {
        if let Some(said) = said {
            said.clear();
        }
    });
}

/// [`git`] for a question: words that change nothing in any repository. In a [`Reading`] it is asked once.
pub fn git_ask(root: &Path, args: &[&str]) -> (i32, String, String) {
    git_ask_raw(root, args).text()
}

/// [`git_ask`] with the answer as git wrote it.
pub fn git_ask_raw(root: &Path, args: &[&str]) -> Captured {
    git_ask_within(root, args, GIT_TIMEOUT)
}

/// [`git_ask_raw`] with a time limit of its own.
pub fn git_ask_within(root: &Path, args: &[&str], timeout: Duration) -> Captured {
    said(root, args).unwrap_or_else(|| {
        let answer = git_raw(root, args, timeout, &[]);
        // A git that did not start, or did not end in time, has not answered.
        if answer.code != NOT_RUN {
            remember(root, args, &answer);
        }
        answer
    })
}

/// What git said to this in the reading this thread is in.
fn said(root: &Path, args: &[&str]) -> Option<Captured> {
    SAID.with_borrow(|said| {
        said.as_ref()?
            .get(&(realpath(root), strings(args)))
            .cloned()
    })
}

fn remember(root: &Path, args: &[&str], answer: &Captured) {
    SAID.with_borrow_mut(|said| {
        said.as_mut()
            .map(|said| said.insert((realpath(root), strings(args)), answer.clone()))
    });
}

/// Each of ``files`` as ``commit`` holds it, read through one git: with a process for each file, starting processes
/// is most of what a long change costs. The paths are relative to ``root``, and the text is as [`git`] gives it.
/// A file that was not there is not in the answer. Nothing at all when they cannot be read in this way.
pub fn git_files_at(root: &Path, commit: &str, files: &[&str]) -> Option<HashMap<String, String>> {
    // It is given one name a line; `-z` is not known to every git in use.
    if files.iter().any(|file| file.contains('\n')) {
        return None;
    }
    let name = |file: &str| format!("{commit}:./{file}");
    // For one file this is [`git_file_at`], so what either has read the other need not.
    let mut read: HashMap<&str, Captured> = files
        .iter()
        .filter_map(|file| Some((*file, said(root, &["show", &name(file)])?)))
        .collect();
    let unread: Vec<&str> = files
        .iter()
        .copied()
        .filter(|file| !read.contains_key(file))
        .collect();
    if !unread.is_empty() {
        let names: Vec<String> = unread.iter().map(|file| name(file)).collect();
        for (file, answer) in unread.into_iter().zip(read_through_one(root, &names)?) {
            remember(root, &["show", &name(file)], &answer);
            read.insert(file, answer);
        }
    }
    let text = |(file, answer): (&str, Captured)| {
        (answer.code == 0).then(|| (file.to_string(), answer.text().1))
    };
    Some(read.into_iter().filter_map(text).collect())
}

/// ``file`` as ``commit`` holds it, the path relative to ``root``. None when it was not there.
pub fn git_file_at(root: &Path, commit: &str, file: &str) -> Option<String> {
    let (code, out, _) = git_ask(root, &["show", &format!("{commit}:./{file}")]);
    (code == 0).then_some(out)
}

/// What `git show` says to each of ``names``, from one `git cat-file --batch`.
fn read_through_one(root: &Path, names: &[String]) -> Option<Vec<Captured>> {
    // The names come from a file: through a pipe, git could wait for us to read while we wait for it to.
    let scratch = TempDir::new("harness-git-").ok()?;
    let list = scratch.path().join("names");
    fs::write(
        &list,
        names
            .iter()
            .map(|name| format!("{name}\n"))
            .collect::<String>(),
    )
    .ok()?;
    let read = git_reading(
        root,
        &["cat-file", "--batch"],
        GIT_TIMEOUT,
        &[],
        File::open(&list).ok()?.into(),
    );
    if read.code != 0 {
        return None;
    }
    let answer = |code, out: &[u8]| Captured {
        code,
        out: out.to_vec(),
        err: Vec::new(),
    };
    // For each name a line `<object> <kind> <size>`, that many bytes and a newline; or `<name> missing`.
    let mut rest = read.out.as_slice();
    let mut next = || {
        let end = rest.iter().position(|byte| *byte == b'\n')?;
        let line = String::from_utf8_lossy(&rest[..end]);
        rest = &rest[end + 1..];
        if line.ends_with(" missing") {
            return Some(answer(128, b""));
        }
        let (object, size) = line.rsplit_once(' ')?;
        let size: usize = size.parse().ok()?;
        let bytes = rest.get(..size)?;
        rest = rest.get(size + 1..)?;
        // What was a directory or a repository of its own was no file.
        Some(if object.ends_with(" blob") {
            answer(0, bytes)
        } else {
            answer(128, b"")
        })
    };
    names.iter().map(|_| next()).collect()
}

/// The top of the working tree ``cwd`` is in. None outside a repository, in one that has no working tree, and when
/// it cannot be told: whoever must know the difference asks [`crate::paths::settled`] first.
pub fn git_toplevel(cwd: &Path) -> Option<PathBuf> {
    crate::gitdir::of(cwd).ok().flatten()?.top
}

pub fn git_head(root: &Path) -> String {
    let (code, out, _) = git_ask(root, &["rev-parse", "HEAD"]);
    if code == 0 {
        out
    } else {
        String::new()
    }
}

pub fn git_branch(root: &Path) -> String {
    let (code, out, _) = git_ask(root, &["rev-parse", "--abbrev-ref", "HEAD"]);
    if code == 0 {
        out
    } else {
        String::new()
    }
}

/// One changed path: the two status letters, and the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub code: String,
    pub path: String,
}

/// Every changed or untracked path, or `None` when git could not look (never "clean").
///
/// Read from ``--porcelain -z``: paths arrive unquoted, a rename names its new path, and the leading
/// blank of a status code is not lost to trimming.
pub fn git_status(root: &Path) -> Option<Vec<StatusEntry>> {
    status_with(root, &[])
}

fn status_with(root: &Path, options: &[&str]) -> Option<Vec<StatusEntry>> {
    let mut words = vec!["status", "--porcelain=v1", "-z", "--untracked-files=all"];
    words.extend(options);
    let captured = git_ask_raw(root, &words);
    if captured.code != 0 {
        return None;
    }
    let text = String::from_utf8_lossy(&captured.out).into_owned();
    let parts: Vec<&str> = text.split('\0').collect();
    let mut entries = Vec::new();
    let mut index = 0;
    while index < parts.len() {
        let part = parts[index];
        index += 1;
        let chars: Vec<char> = part.chars().collect();
        if chars.len() < 4 {
            continue;
        }
        entries.push(StatusEntry {
            code: chars[..2].iter().collect(),
            path: chars[3..].iter().collect(),
        });
        if chars[0] == 'R' || chars[0] == 'C' || chars[1] == 'R' || chars[1] == 'C' {
            index += 1; // the next field is the path it was renamed or copied from
        }
    }
    Some(entries)
}

/// One line per changed path (``XY path``), or `None` when git could not look.
pub fn git_status_lines(root: &Path) -> Option<Vec<String>> {
    git_status(root).map(|entries| {
        entries
            .iter()
            .map(|e| format!("{} {}", e.code, e.path))
            .collect()
    })
}

pub fn git_has_remote(root: &Path) -> bool {
    let (code, out, _) = git_ask(root, &["remote"]);
    code == 0 && !out.trim().is_empty()
}

pub fn git_is_pushed(root: &Path) -> bool {
    let (code, out, _) = git_ask(root, &["branch", "-r", "--contains", "HEAD"]);
    code == 0 && !out.trim().is_empty()
}

/// The commit a task's change is measured from: merge-base with the default branch.
pub fn git_base(root: &Path, configured: &str) -> String {
    git_default_branch(root, configured)
        .map(|(_, base)| base)
        .unwrap_or_default()
}

/// The default branch by the first name that is known here, and the commit where `HEAD` and it last agreed.
pub fn git_default_branch(root: &Path, configured: &str) -> Option<(String, String)> {
    git_default_branches(root, configured)
        .into_iter()
        .find_map(|reference| {
            let (code, base, _) = git_ask(root, &["merge-base", "HEAD", &reference]);
            (code == 0 && !base.is_empty()).then_some((reference, base))
        })
}

/// The names the default branch may have here, the likeliest first. Not every one need exist.
pub fn git_default_branches(root: &Path, configured: &str) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    if !configured.is_empty() {
        candidates.push(configured.to_string());
    }
    let (code, out, _) = git_ask(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    );
    if code == 0 && !out.is_empty() {
        candidates.push(out.replacen("refs/remotes/", "", 1));
    }
    candidates.extend(
        ["origin/main", "origin/master", "main", "master"]
            .iter()
            .map(|s| s.to_string()),
    );
    candidates
}

/// Paths that differ from ``base`` including uncommitted and untracked ones.
pub fn git_changed_files(root: &Path, base: &str) -> Option<Vec<String>> {
    let mut files = git_files_between(root, base, "HEAD")?;
    // Share the verdict's status reading. Only a rename or copy can hide the other
    // path, in which case ask Git for both sides exactly as in the committed diff.
    let mut entries = git_status(root)?;
    if entries.iter().any(|entry| entry.code.contains(['R', 'C'])) {
        entries = status_with(root, &["--no-renames"])?;
    }
    files.extend(entries.into_iter().map(|entry| entry.path));
    files.sort();
    files.dedup();
    Some(files)
}

/// Paths that ``to`` changed since it left ``from``.
pub fn git_files_between(root: &Path, from: &str, to: &str) -> Option<Vec<String>> {
    if from.is_empty() {
        return None;
    }
    // A file that moved changed both places.
    let captured = git_ask_raw(
        root,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &format!("{from}...{to}"),
        ],
    );
    if captured.code != 0 {
        return None;
    }
    let paths = String::from_utf8_lossy(&captured.out).into_owned();
    Some(
        paths
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(String::from)
            .collect(),
    )
}

/// A tree id for the working tree as it stands (committed or not).
///
/// The same content yields the same id before and after it is committed, so a check that passed on it need
/// not run again. ``exclude`` keeps harness's own bookkeeping from invalidating that.
pub fn git_content_id(root: &Path, exclude: &str) -> String {
    content_id(root, exclude, false)
}

/// Every file of a tree by its path, with git's own line for it (mode, kind, id, path): the same line is
/// the same file. None when git cannot list it.
pub fn git_tree_files(root: &Path, tree: &str) -> Option<Vec<(String, String)>> {
    if tree.is_empty() {
        return None;
    }
    let listed = git_ask_raw(root, &["ls-tree", "-r", "-z", "--full-tree", tree]);
    if listed.code != 0 {
        return None;
    }
    String::from_utf8_lossy(&listed.out)
        .split('\0')
        .filter(|line| !line.is_empty())
        .map(|line| Some((line.split_once('\t')?.1.to_string(), line.to_string())))
        .collect()
}

/// [`git_content_id`] for a reader: the same id, and nothing written to the repository. Naming a
/// tree makes git store its objects; here they go to a scratch directory that is removed.
pub fn git_content_id_unwritten(root: &Path, exclude: &str) -> String {
    content_id(root, exclude, true)
}

fn content_id(root: &Path, exclude: &str, unwritten: bool) -> String {
    let _timing = crate::review_timing::stage("temp_index");
    let (code, index_path, _) = git_ask(root, &["rev-parse", "--git-path", "index"]);
    if code != 0 {
        return String::new();
    }
    let source = PathBuf::from(&index_path);
    let source = if source.is_absolute() {
        source
    } else {
        root.join(source)
    };
    let Ok(scratch) = TempDir::new("harness-index-") else {
        return String::new();
    };
    let temp_index = scratch.path().join("index");
    if source.is_file() {
        // The copy keeps the index's own time. Git reads a file again when the index is no newer than
        // it; a copy made now looks newer than everything, and an edit of the same length made in the
        // second the index was written would pass for no edit.
        let copied = fs::copy(&source, &temp_index)
            .and_then(|_| fs::metadata(&source)?.modified())
            .and_then(|at| {
                fs::File::options()
                    .write(true)
                    .open(&temp_index)?
                    .set_modified(at)
            });
        if copied.is_err() {
            return String::new();
        }
    }
    let mut env = vec![(
        "GIT_INDEX_FILE".to_string(),
        temp_index.to_string_lossy().into_owned(),
    )];
    if unwritten {
        let (code, objects, _) = git_ask(root, &["rev-parse", "--git-path", "objects"]);
        let scratch_objects = scratch.path().join("objects");
        let Ok(objects) = fs::canonicalize(root.join(objects)) else {
            return String::new();
        };
        if code != 0 || fs::create_dir(&scratch_objects).is_err() {
            return String::new();
        }
        // The list is separated by colons; git reads a quoted entry as one path.
        let quoted = objects
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        env.push((
            "GIT_OBJECT_DIRECTORY".to_string(),
            scratch_objects.to_string_lossy().into_owned(),
        ));
        env.push((
            "GIT_ALTERNATE_OBJECT_DIRECTORIES".to_string(),
            format!("\"{quoted}\""),
        ));
    }
    let mut args = vec!["add", "-A", "--", "."];
    let exclusion;
    if !exclude.is_empty() {
        exclusion = format!(":(exclude){}", exclude);
        args.push(&exclusion);
    }
    // They write to the index above, which no question is about: `git_timed` would forget what git said.
    if git_raw(root, &args, Duration::from_secs(300), &env).code != 0 {
        return String::new();
    }
    if !exclude.is_empty() {
        git_raw(
            root,
            &[
                "rm",
                "-r",
                "-q",
                "--cached",
                "--ignore-unmatch",
                "--",
                exclude,
            ],
            GIT_TIMEOUT,
            &env,
        );
    }
    let (code, out, _) = git_raw(root, &["write-tree"], Duration::from_secs(120), &env).text();
    if code == 0 {
        out
    } else {
        String::new()
    }
}

/// A JSON object, in the order the keys are given.
pub fn object(entries: Vec<(&str, Value)>) -> Value {
    Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect::<Map<String, Value>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Env};

    fn moment(text: &str) -> Moment {
        parse_iso(text).unwrap()
    }

    /// Runs a command a fixture is built out of, and says so at once when it did not succeed. A
    /// thrown-away failure hands back a directory that is not a repository, and the case that uses
    /// it then fails somewhere else entirely, about something else (#638).
    fn run(parts: &[&str], dir: &Path) {
        testutil::serialised("running git in a fixture");
        let (code, _out, err) = capture(&strings(parts), dir, GIT_TIMEOUT, &[]);
        assert_eq!(
            code,
            0,
            "the test fixture's `{}` in {} ended {}: {}",
            parts.join(" "),
            dir.display(),
            code,
            err.trim()
        );
    }

    #[test]
    fn iso_round_trips_and_accepts_the_forms_people_write() {
        let text = "2026-12-17T13:40:59Z";
        assert_eq!(iso(moment(text)), text);
        for variant in [
            "2026-12-17T13:40:59+00:00",
            "2026-12-17 13:40:59z",
            " 2026-12-17T13:40:59.987Z ",
        ] {
            assert_eq!(iso(parse_iso(variant).unwrap()), text, "{}", variant);
        }
        assert_eq!(iso(moment("2026-12-17T21:40:59+08:00")), text);
        assert_eq!(iso(moment("2026-12-17T21:40:59+0800")), text);
        assert_eq!(iso(moment("2026-12-17T13:40:59+00:00:00")), text);
        assert!(parse_iso("yesterday").is_err());
        assert!(parse_iso("2026-13-40").is_err());
    }

    #[test]
    fn durations_add_up_and_refuse_the_rest() {
        assert_eq!(parse_duration("90m").unwrap().num_seconds(), 5400);
        assert_eq!(parse_duration("1h30m").unwrap().num_seconds(), 5400);
        assert_eq!(parse_duration("2D").unwrap().num_seconds(), 172800);
        assert_eq!(parse_duration("1.5h").unwrap().num_seconds(), 5400);
        assert!(parse_duration("1h junk 30m").is_err());
        assert!(parse_duration("soon").is_err());
        assert_eq!(human_delta(chrono::TimeDelta::seconds(3661)), "1h1m");
        assert_eq!(
            human_delta(chrono::TimeDelta::seconds(-(2 * 86400 + 4 * 3600))),
            "-2d4h"
        );
        assert_eq!(human_delta(chrono::TimeDelta::seconds(42)), "42s");
        assert_eq!(human_delta(chrono::TimeDelta::seconds(5 * 60)), "5m");
    }

    #[test]
    fn a_time_of_day_is_today_or_tomorrow_on_the_wall_clock() {
        let base = moment("2026-12-17T10:00:00Z");
        let today = to_wall_clock(base).date();
        let expected = from_wall_clock(today.and_hms_opt(23, 30, 0).unwrap()).unwrap();
        assert_eq!(parse_when("23:30", Some(base)).unwrap(), expected);
        let tomorrow = today.succ_opt().unwrap();
        assert_eq!(
            parse_when("09:00", Some(base)).unwrap(),
            from_wall_clock(tomorrow.and_hms_opt(9, 0, 0).unwrap()).unwrap()
        );
        assert!(parse_when("25:00", Some(base)).is_err());
        assert_eq!(
            parse_when("2h", Some(base)).unwrap(),
            base + chrono::TimeDelta::hours(2)
        );
    }

    #[test]
    fn slugs_names_and_digests() {
        assert_eq!(
            slugify("Add Retry: to the Payment Client!", 40),
            "add-retry-to-the-payment-client"
        );
        assert_eq!(slugify("a", 40).len(), 6);
        assert_eq!(slugify("支付", 40), "9a2dba");
        assert_eq!(slugify("--Ünit  tests -- №5, now__", 40), "nit-tests-5-now");
        assert_eq!(
            slugify("one two three", 8),
            "one-two",
            "no dash is left where it is cut"
        );
        assert_eq!(digest("abc", 12), "ba7816bf8f01");
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        assert_eq!(truncate("ab c ", 4), "ab…");
        assert_eq!(one_line("  a\n b  ", DEFAULT_LINE), "a b");
        assert_eq!(
            one_line("a\u{1b}[31mb\u{202e}c\u{7}", DEFAULT_LINE),
            "a [31mb c",
            "nothing a terminal obeys"
        );
        assert!(new_id("E").unwrap().starts_with("E-"));
        assert_eq!(display_width("ab支付"), 6);
    }

    #[test]
    fn globs_span_directories_only_with_two_stars() {
        assert!(glob_match("api/service/pay.go", "api/**/*.go"));
        assert!(glob_match("api/pay.go", "api/**/*.go"));
        assert!(!glob_match("api/service/pay.go", "api/*.go"));
        assert!(glob_match("api/pay.go", "api/p?y.go"));
    }

    #[test]
    fn a_temporary_file_names_its_writer_and_nothing_else_does() {
        assert_eq!(writer_of(".leases.json.6720227d.61925.tmp"), Some(61925));
        assert_eq!(writer_of(".a.b.0123abcd.1.tmp"), Some(1));
        for other in [
            "leases.json.6720227d.61925.tmp",
            ".leases.json.6720227d.61925.tmp.bak",
            ".leases.json.6720227D.61925.tmp",
            ".leases.json.6720227.61925.tmp",
            ".leases.json.6720227d.+61925.tmp",
            ".leases.json.6720227d.061925.tmp",
            ".leases.json.6720227d..tmp",
            "..6720227d.61925.tmp",
            ".6720227d.61925.tmp",
            ".notes.tmp",
        ] {
            assert_eq!(writer_of(other), None, "{other}");
        }
    }

    #[test]
    fn the_signals_that_end_a_process_wait_only_while_something_is_unbroken() {
        let waiting = || {
            // SAFETY: only reads this thread's mask, into a set that is initialised.
            unsafe {
                let mut mask: libc::sigset_t = std::mem::zeroed();
                libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut mask);
                [libc::SIGTERM, libc::SIGINT, libc::SIGHUP]
                    .map(|signal| libc::sigismember(&mask, signal) == 1)
            }
        };
        let before = waiting();
        let outer = Unbroken::begin();
        drop(Unbroken::begin());
        assert_eq!(waiting(), [true; 3], "one inside another ends nothing");
        drop(outer);
        assert_eq!(waiting(), before);
    }

    #[test]
    fn json_files_round_trip_in_order() {
        let dir = TempDir::new("util-").unwrap();
        let path = dir.path().join("state.json");
        assert_eq!(read_json(&path).unwrap(), None);
        let value = serde_json::json!({"z": 1, "a": [1, 2], "nested": {"k": "v"}});
        write_json(&path, &value, PRIVATE_MODE).unwrap();
        assert_eq!(read_json(&path).unwrap(), Some(value.clone()));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n  \"z\": 1,\n  \"a\": [\n    1,\n    2\n  ],\n  \"nested\": {\n    \"k\": \"v\"\n  }\n}\n"
        );
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(dir_size(dir.path()), fs::metadata(&path).unwrap().len());
        fs::write(&path, "{broken").unwrap();
        assert!(read_json(&path)
            .unwrap_err()
            .message
            .contains("is not valid JSON"));
    }

    #[test]
    fn jsonl_skips_what_is_torn() {
        let dir = TempDir::new("util-").unwrap();
        let path = dir.path().join("log.jsonl");
        append_jsonl(&path, &serde_json::json!({"n": 1})).unwrap();
        append_text(&path, "{\"broken\"\n").unwrap();
        append_jsonl(&path, &serde_json::json!({"n": 2})).unwrap();
        let records = read_jsonl(&path);
        assert_eq!(records.len(), 2);
        assert_eq!(records[1]["n"], 2);
    }

    #[test]
    fn a_wait_is_as_long_as_its_limit_unless_somebody_asked_for_more() {
        assert_eq!(least_wait("", ""), Duration::ZERO);
        assert_eq!(least_wait("soon", ""), Duration::ZERO);
        assert_eq!(
            least_wait("90", "2026-12-17T10:00:00Z"),
            Duration::from_secs(90)
        );
        assert_eq!(least_wait("", "2026-12-17T10:00:00Z"), HANGS);
        assert_eq!(patience(Duration::from_secs(3)), HANGS, "in a unit test");
        assert_eq!(patience(HANGS * 2), HANGS * 2);
        assert_eq!(patience(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn a_lock_is_exclusive_and_released() {
        let dir = TempDir::new("util-").unwrap();
        let path = dir.path().join("ledger.json");
        let held = locked(&path, Duration::from_millis(100)).unwrap();
        assert!(locked(&path, Duration::from_millis(100)).is_err());
        assert!(locked_within(&path, Duration::ZERO).unwrap().is_none());
        drop(held);
        assert!(locked(&path, Duration::from_millis(100)).is_ok());
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(12), "12 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(230 * 1024 * 1024), "230.0 MB");
    }

    /// The program `file`, which says its own path.
    fn program(file: &Path) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "#!/bin/sh\necho \"$0\"\n").unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn the_git_behind_apples_forwarder_is_the_one_the_forwarder_would_start() {
        let mac = TempDir::new("util-mac-").unwrap();
        let root = mac.path();
        let (forwarder, brew) = (root.join("usr/bin"), root.join("opt/homebrew/bin"));
        let path = |dirs: &[&Path]| std::env::join_paths(dirs).unwrap();
        let usual = path(&[&root.join("not/there"), &forwarder]);
        let behind = |path: &OsStr, chosen: Option<&Path>| {
            behind_forwarder(path, chosen.map(Path::as_os_str), root)
        };
        let git = |tools: &str| Some(root.join(tools).join("usr/bin/git"));

        // No forwarder, then one with no developer tools: it is left to say so.
        assert_eq!(behind(&usual, None), None);
        program(&forwarder.join("git"));
        assert_eq!(behind(&usual, None), None);

        // The command line tools, Xcode before them, what `xcode-select` was set to before both, and
        // `DEVELOPER_DIR` before all; an empty one is none.
        let (tools, xcode) = (
            "Library/Developer/CommandLineTools",
            "Applications/Xcode.app/Contents/Developer",
        );
        for (dir, chosen) in [
            (tools, None),
            (xcode, None),
            ("beta", None),
            ("mine", Some(root.join("mine"))),
        ] {
            program(&git(dir).unwrap());
            if dir == "beta" {
                fs::create_dir_all(root.join("var/db")).unwrap();
                std::os::unix::fs::symlink(
                    root.join("beta"),
                    root.join("var/db/xcode_select_link"),
                )
                .unwrap();
            }
            assert_eq!(behind(&usual, chosen.as_deref()), git(dir), "{dir}");
        }
        assert_eq!(behind(&usual, Some(Path::new(""))), git("beta"));
        assert_eq!(
            behind(&usual, Some(&root.join("Applications/Xcode.app"))),
            git(xcode)
        );

        // A directory without a git is not passed over for another: the forwarder knows what to say.
        assert_eq!(behind(&usual, Some(&root.join("gone"))), None);
        fs::remove_file(git("beta").unwrap()).unwrap();
        assert_eq!(behind(&usual, None), None);

        // Somebody's own git, before the forwarder in `PATH`, is the one that runs; one after it is not.
        program(&git("beta").unwrap());
        program(&brew.join("git"));
        assert_eq!(behind(&path(&[&brew, &forwarder]), None), None);
        assert_eq!(behind(&path(&[&forwarder, &brew]), None), git("beta"));
    }

    /// The rule above is Apple's to change, so it is held to what Apple's own program answers.
    #[cfg(target_os = "macos")]
    #[test]
    fn here_harness_starts_the_git_that_xcrun_finds() {
        let _env = Env::set(&[("PATH", "/usr/bin:/bin")]);
        let (code, says, err) = capture(
            &strings(&["/usr/bin/xcrun", "--find", "git"]),
            Path::new("/"),
            GIT_TIMEOUT,
            &[],
        );
        assert_eq!(code, 0, "{err}");
        let argv = git_argv(Path::new("/"), &["status"]);
        assert_eq!(realpath(Path::new(&argv[0])), realpath(Path::new(&says)));
        // The caller's `submodule.recurse` is turned off for every call harness makes (#746).
        assert_eq!(
            argv[1..],
            ["-C", "/", "-c", "submodule.recurse=false", "status"]
        );
        // Git finds its own programs from where it was started.
        let helpers = |git: &str| {
            capture(
                &strings(&[git, "--exec-path"]),
                Path::new("/"),
                GIT_TIMEOUT,
                &[],
            )
        };
        assert_eq!(helpers(&argv[0]), helpers("/usr/bin/git"));
    }

    /// By its bare name git is the forwarder again, and on Linux nobody would notice.
    #[test]
    fn harness_starts_git_by_its_bare_name_nowhere() {
        // `git push` is only ever words here: what the human is asked about.
        let bare = Regex::new(
            r#"Command::new\("git"\)|\[\s*"git",\s*("[^p]|[^"\s])|"git"\.to_string\(\)"#,
        )
        .unwrap();
        let (mut folders, mut read) = (vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")], 0);
        while let Some(folder) = folders.pop() {
            for path in fs::read_dir(folder)
                .unwrap()
                .map(|entry| entry.unwrap().path())
            {
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension() == Some(OsStr::new("rs"))
                    && !path.ends_with("tests.rs")
                    && !path.ends_with("testutil.rs")
                {
                    let text = fs::read_to_string(&path).unwrap();
                    let product = text.split("#[cfg(test)]\nmod ").next().unwrap();
                    assert!(
                        !bare.is_match(product),
                        "{}: start git with util::git_program()",
                        path.display()
                    );
                    read += 1;
                }
            }
        }
        assert!(read > 100, "only {read} files were read");
    }

    #[test]
    fn many_files_are_read_through_one_git_as_one_by_one() {
        // Takes the serial lock: these read `git` off the process-wide `PATH`, which another
        // case replaces with one that never answers (#638).
        let _env = Env::none();
        let dir = TempDir::new("util-files-").unwrap();
        run(&["git", "init", "-q"], dir.path());
        let app = dir.path().join("app");
        fs::create_dir_all(app.join("sub")).unwrap();
        let held: [(&str, &[u8]); 8] = [
            ("plain", b"one\ntwo\n"),
            ("with space.txt", b"\n  kept inside, not at the ends  \n\n"),
            ("\u{4e2d}\u{6587}.md", "\u{4e2d}\n".as_bytes()),
            ("empty", b""),
            ("no newline", b"end"),
            ("crlf", b"a\r\nb\r\n"),
            ("bytes", b"x\0y\xffz\n"),
            ("sub/is missing", b"deep\n"),
        ];
        for (name, bytes) in held {
            fs::write(app.join(name), bytes).unwrap();
        }
        run(&["git", "add", "-A"], dir.path());
        run(
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "c",
            ],
            dir.path(),
        );
        let head = git_head(dir.path());
        fs::remove_file(app.join("plain")).unwrap();
        fs::write(app.join("later"), "new\n").unwrap();

        // From below the top of the repository, which is where a project may sit.
        let names: Vec<&str> = held
            .iter()
            .map(|(name, _)| *name)
            .chain(["later", "never"])
            .collect();
        let read = git_files_at(&app, &head, &names).unwrap();
        for name in &names {
            let (code, alone, _) = git(&app, &["show", &format!("{head}:./{name}")]);
            assert_eq!(read.get(*name), (code == 0).then_some(&alone), "{name}");
        }
        assert_eq!(read.len(), held.len());

        assert!(
            !git_files_at(&app, &head, &["sub"])
                .unwrap()
                .contains_key("sub"),
            "a directory is no file"
        );
        assert!(git_files_at(&app, &head, &[]).unwrap().is_empty());
        assert_eq!(
            git_files_at(&app, &head, &["two\nlines"]),
            None,
            "left to be read alone"
        );
        assert_eq!(
            git_files_at(&dir.path().join("gone"), &head, &["plain"]),
            None
        );
    }

    /// A repository with one commit in a scratch directory, by its real path.
    fn repository() -> (TempDir, PathBuf) {
        testutil::serialised("building a repository");
        let dir = TempDir::new("util-git-").unwrap();
        let place = realpath(dir.path()).join("place");
        testutil::repository(&place);
        (dir, place)
    }

    fn commit(place: &Path) {
        run(
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "c",
            ],
            place,
        );
    }

    #[test]
    fn a_git_that_did_not_run_has_not_answered() {
        // Takes the serial lock: these read `git` off the process-wide `PATH`, which another
        // case replaces with one that never answers (#638).
        let _env = Env::none();
        let (_dir, place) = repository();
        let _reading = Reading::begin();
        // There is no directory yet to run it in.
        let later = place.join("later");
        let inside = || git_ask(&later, &["rev-parse", "--is-inside-work-tree"]).1;
        assert_eq!((git_toplevel(&later), inside().as_str()), (None, ""));
        fs::create_dir(&later).unwrap();
        assert_eq!(
            (git_toplevel(&later), inside().as_str()),
            (Some(place), "true")
        );
    }

    #[test]
    fn a_reading_asks_git_once_and_never_says_what_is_no_longer_so() {
        let env = Env::none();
        let (_dir, place) = repository();
        let heads = |work: &dyn Fn()| {
            let asked = testutil::asked_of_git(&env, &place, work);
            asked
                .iter()
                .filter(|words| *words == "rev-parse HEAD")
                .count()
        };
        // Outside one, git is asked each time: whoever reads twice wants to know what changed.
        assert_eq!(heads(&|| assert_eq!(git_head(&place), git_head(&place))), 2);
        let asked = heads(&|| {
            let _reading = Reading::begin();
            let first = git_head(&place);
            {
                let _within = Reading::begin();
                assert_eq!(git_head(&place.join("")), first);
            }
            // Naming the tree writes to an index of its own.
            assert_eq!(git_content_id(&place, "").len(), 40);
            assert_eq!(
                git_head(&place),
                first,
                "the end of one within is not the end"
            );
            // Nobody told this thread; and another thread is in no reading.
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    commit(&place);
                    assert_ne!(git_head(&place), first);
                });
            });
            assert_eq!(git_head(&place), first);
            // What this thread runs may have written: git, and any other command.
            assert_eq!(git(&place, &["checkout", "-q", "--detach", "HEAD~1"]).0, 0);
            assert_eq!(git_head(&place), first);
            commit(&place);
            assert_ne!(git_head(&place), first);
        });
        assert_eq!(
            asked, 4,
            "at first, by the other thread, after `git checkout`, after a command"
        );
        assert_eq!(
            heads(&|| assert_eq!(git_head(&place), git_head(&place))),
            2,
            "and it is over"
        );
    }

    #[test]
    fn in_a_reading_a_file_of_a_commit_is_read_once_alone_or_with_others() {
        let env = Env::none();
        let (_dir, place) = repository();
        for name in ["a", "b", "c"] {
            fs::write(place.join(name), name).unwrap();
        }
        run(&["git", "add", "-A"], &place);
        commit(&place);
        let head = git_head(&place);
        let asked = testutil::asked_of_git(&env, &place, || {
            let _reading = Reading::begin();
            assert_eq!(git_file_at(&place, &head, "a").as_deref(), Some("a"));
            assert_eq!(
                git_files_at(&place, &head, &["a", "b", "gone"])
                    .unwrap()
                    .len(),
                2
            );
            assert_eq!(git_file_at(&place, &head, "b").as_deref(), Some("b"));
            assert_eq!(git_file_at(&place, &head, "gone"), None);
            assert_eq!(
                git_files_at(&place, &head, &["b", "gone"]).unwrap()["b"],
                "b"
            );
            assert_eq!(git_files_at(&place, &head, &["a", "c"]).unwrap()["c"], "c");
        });
        assert_eq!(
            asked,
            [
                format!("show {head}:./a").as_str(),
                "cat-file --batch",
                "cat-file --batch"
            ]
        );
    }

    #[test]
    fn git_reads_a_repository() {
        // Takes the serial lock: these read `git` off the process-wide `PATH`, which another
        // case replaces with one that never answers (#638).
        let _env = Env::none();
        let dir = TempDir::new("util-").unwrap();
        run(&["git", "init", "-q"], dir.path());
        run(
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "c",
            ],
            dir.path(),
        );
        assert_eq!(git_head(dir.path()).len(), 40);
        assert_eq!(git_status(dir.path()).unwrap().len(), 0);
        fs::write(dir.path().join("new.txt"), "x").unwrap();
        assert_eq!(
            git_status_lines(dir.path()).unwrap(),
            vec!["?? new.txt".to_string()]
        );
        let id = git_content_id(dir.path(), ".harness");
        assert_eq!(id.len(), 40);
        fs::write(dir.path().join(".harness"), "").unwrap();
        assert_eq!(git_content_id(dir.path(), ".harness"), id);
        let (code, out, _) = capture(
            &strings(&["sh", "-c", "echo hi; exit 3"]),
            dir.path(),
            GIT_TIMEOUT,
            &[],
        );
        assert_eq!((code, out.as_str()), (3, "hi"));
        assert_eq!(
            capture(
                &strings(&["no-such-command-xyz"]),
                dir.path(),
                GIT_TIMEOUT,
                &[]
            )
            .0,
            127
        );
    }

    // --- what `run_timed` promises a caller (#406) ------------------------------------------------

    #[test]
    fn a_timeout_says_how_long_the_budget_was_even_when_it_was_under_a_second() {
        // Other tests replace PATH with a directory containing only their own stand-ins.
        let _env = Env::set(&[("PATH", "/usr/bin:/bin")]);
        // `timeout.as_secs()` reported every sub-second budget as "0 seconds", which is exactly the
        // budget whose deadline is tightest. The "timed out after" opening stays: `upkeep::lockfiles`,
        // `leases` and `integrations` all decide a child was cut off by looking for it.
        assert_eq!(
            timed_out(Duration::from_millis(300)),
            "timed out after 300ms"
        );
        assert_eq!(timed_out(Duration::ZERO), "timed out after 0ms");
        assert_eq!(
            timed_out(Duration::from_millis(1500)),
            "timed out after 1.5s"
        );
        assert_eq!(timed_out(GIT_TIMEOUT), "timed out after 60s");
        for budget in [Duration::ZERO, Duration::from_millis(300), GIT_TIMEOUT] {
            assert!(
                timed_out(budget).starts_with("timed out after "),
                "{}",
                timed_out(budget)
            );
        }
        let (code, _, err) = capture(
            &strings(&["sleep", "600"]),
            Path::new("."),
            Duration::from_millis(300),
            &[],
        );
        assert_eq!(code, 127, "{}", err);
        assert_eq!(err, "timed out after 300ms");
    }

    #[test]
    fn a_hung_child_is_not_waited_for_past_the_deadline() {
        // Other tests replace PATH with a directory containing only their own stand-ins.
        let _env = Env::set(&[("PATH", "/usr/bin:/bin")]);
        // The poll slept a flat 5 ms and read the deadline only on waking, so no budget under 5 ms could
        // be honoured at all: a 1 ms budget cost at least one whole sleep. That is read from the naps the
        // poll asks for and not from a clock. A clock cannot say it on a busy machine: starting and ending
        // a child costs milliseconds of its own, 6 on a macOS runner, and one that is ten times
        // oversubscribed can hold the thread off for longer than that between any two looks — so the
        // quickest of twenty runs measured the machine and not the poll, and went red on a product that
        // had not changed (#478). The poll naps in no other way than by handing the sleep to the closure
        // below, so what that closure is given is every sleep the wait takes: never more than the step
        // the poll is on, and never past the deadline. A budget of nothing is given none at all.
        for budget in [Duration::ZERO, Duration::from_millis(1)] {
            let mut naps: Vec<Duration> = Vec::new();
            let mut command = Command::new("sleep");
            command.args(["600"]).stdin(Stdio::null());
            let outcome = run_timed_napping(&mut command, Vec::new(), budget, |nap| {
                naps.push(nap);
                std::thread::sleep(nap);
            });
            assert_eq!(outcome.unwrap_err(), timed_out(budget));
            assert!(
                naps.iter().sum::<Duration>() <= budget,
                "a {budget:?} budget slept {naps:?}, past its deadline"
            );
            let steps = std::iter::successors(Some(FIRST_LOOK), |step| Some(next_step(*step)));
            assert!(
                naps.iter().zip(steps).all(|(nap, step)| *nap <= step),
                "a {budget:?} budget slept {naps:?}, more than the step it was on"
            );
        }
    }

    #[test]
    fn a_quick_child_is_looked_at_early_and_a_slow_one_rarely() {
        // Read from the steps and not from a clock: what starting a child costs on a busy machine is more than
        // the 5 ms this is about. A `git` ends in under 2 ms and is looked at several times by then.
        let steps: Vec<Duration> =
            std::iter::successors(Some(FIRST_LOOK), |step| Some(next_step(*step)))
                .take(40)
                .collect();
        let mut slept = Duration::ZERO;
        let early = steps
            .iter()
            .take_while(|step| {
                slept += **step;
                slept <= Duration::from_millis(2)
            })
            .count();
        assert!(
            early >= 4,
            "only {early} looks in the first 2 ms: {steps:?}"
        );
        assert!(steps.iter().all(|step| *step <= POLL_STEP));
        assert_eq!(
            steps.last(),
            Some(&POLL_STEP),
            "a long child is looked at every 5 ms, not more"
        );
    }

    #[test]
    fn a_hung_child_does_not_cost_what_a_grandchild_costs() {
        // Other tests replace PATH with a directory containing only their own stand-ins.
        let _env = Env::set(&[("PATH", "/usr/bin:/bin")]);
        // The streams are drained on helper threads so that a hung child costs no more than the timeout —
        // and then the timeout path joined those very threads, which is where the guarantee went. A
        // grandchild holds the write end of stdout open after the child is killed, so the join waits for
        // the grandchild: a 200 ms budget cost 5 s here, and a grandchild that never ends never returns.
        // Read from the grandchild and not from a clock: it holds the pipe for as long as this test has its
        // scratch directory, and ten minutes at most. If it is there when the call comes back, nobody waited
        // for it. How long the shell takes to start it is the machine's business: hence more than one budget.
        let scratch = TempDir::new("grandchild-").unwrap();
        let here = scratch.path().display();
        let line = format!(
            "(n=0; while test -d '{here}' && [ $n -lt 600 ]; do sleep 1; n=$((n + 1)); done) & \
             echo $! > '{here}/pid'; exec sleep 600"
        );
        let grandchild = [200, 2_000, 20_000, 200_000]
            .into_iter()
            .find_map(|budget| {
                let (code, _, err) = capture(
                    &strings(&["sh", "-c", &line]),
                    Path::new("."),
                    Duration::from_millis(budget),
                    &[],
                );
                assert_eq!(code, 127, "{}", err);
                assert!(err.starts_with("timed out after "), "{}", err);
                fs::read_to_string(scratch.path().join("pid"))
                    .ok()?
                    .trim()
                    .parse::<libc::pid_t>()
                    .ok()
            });
        let grandchild = grandchild.expect("the shell started nothing in 200 s");
        // SAFETY: asks whether the process is there, and sends nothing.
        let holds = unsafe { libc::kill(grandchild, 0) } == 0;
        assert!(
            holds,
            "the call came back only when the grandchild let go of the pipe"
        );
    }

    #[test]
    fn an_edit_of_the_same_length_in_the_second_of_the_index_is_an_edit() {
        // Takes the serial lock: these read `git` off the process-wide `PATH`, which another
        // case replaces with one that never answers (#638).
        let _env = Env::none();
        let dir = TempDir::new("util-racy-").unwrap();
        run(&["git", "init", "-q"], dir.path());
        let file = dir.path().join("code.txt");
        let at = std::time::SystemTime::now() - Duration::from_secs(60);
        let stamp = |path: &Path| {
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(at)
                .unwrap()
        };
        fs::write(&file, "one\n").unwrap();
        stamp(&file);
        run(&["git", "add", "."], dir.path());
        let before = git_content_id(dir.path(), "");
        fs::write(&file, "two\n").unwrap();
        stamp(&file);
        stamp(&dir.path().join(".git/index"));
        assert_ne!(git_content_id(dir.path(), ""), before);
        assert_eq!(
            git_content_id_unwritten(dir.path(), ""),
            git_content_id(dir.path(), "")
        );
    }

    // --- a hook that has to answer in time (#518) ---------------------------------------------------

    #[test]
    fn a_child_is_not_waited_for_past_the_deadline_and_the_hook_is_told_it_ran_out_of_time() {
        // Other tests replace PATH with a directory containing only their own stand-ins.
        // Take the lock before the clock: waiting for it is not the deadline under test.
        let _env = Env::set(&[("PATH", "/usr/bin:/bin")]);
        let _clock = crate::deadline::start(Duration::from_secs(1));
        let started = std::time::Instant::now();
        let captured = capture_raw(
            &strings(&["sh", "-c", "exec sleep 30"]),
            Path::new("."),
            Duration::from_secs(60),
            &[],
        );
        assert_eq!(captured.code, NOT_RUN);
        assert!(captured.err.starts_with(b"timed out"), "{:?}", captured.err);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
        assert!(crate::deadline::expired());
    }

    #[test]
    fn a_wait_that_ends_by_a_limit_of_its_own_is_not_a_hook_that_ran_out_of_time() {
        // Other tests replace PATH with a directory containing only their own stand-ins.
        let _env = Env::set(&[("PATH", "/usr/bin:/bin")]);
        let _clock = crate::deadline::start(Duration::from_secs(600));
        let captured = capture_raw(
            &strings(&["sh", "-c", "exec sleep 30"]),
            Path::new("."),
            Duration::from_millis(300),
            &[],
        );
        assert_eq!(captured.code, NOT_RUN);
        assert!(!crate::deadline::expired());
    }

    #[test]
    fn nothing_is_started_once_the_deadline_has_passed() {
        // Other tests replace PATH with a directory containing only their own stand-ins.
        // Take the lock before the clock: waiting for it is not the deadline under test.
        let _env = Env::set(&[("PATH", "/usr/bin:/bin")]);
        let _clock = crate::deadline::start(Duration::from_millis(1));
        std::thread::sleep(Duration::from_millis(50));
        let captured = capture_raw(
            &strings(&["sh", "-c", "echo started"]),
            Path::new("."),
            Duration::from_secs(60),
            &[],
        );
        assert_eq!(captured.code, NOT_RUN);
        assert!(captured.out.is_empty(), "{:?}", captured.out);
        assert!(crate::deadline::expired());
    }

    #[test]
    fn a_lock_held_by_somebody_else_is_given_up_on_at_the_deadline() {
        let scratch = TempDir::new("deadline-lock-").unwrap();
        let path = scratch.path().join("state");
        let held = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(format!("{}.lock", path.display()))
            .unwrap();
        // SAFETY: the descriptor is open for as long as the file is.
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);
        let _clock = crate::deadline::start(Duration::from_secs(1));
        let started = std::time::Instant::now();
        assert!(locked_within(&path, LOCK_TIMEOUT).unwrap().is_none());
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
        assert!(crate::deadline::expired());
    }
}
