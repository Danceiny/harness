//! The calls that leave the process, read from Python source (M6).
//!
//! This reads text, not a program: it follows functions of the repository by name and knows the usual client
//! libraries. Whatever it cannot place is listed as unknown, never left out in silence. A draft for a person
//! or an agent to check, not a proof.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

/// Libraries whose calls leave the process, and what they reach when the call does not say.
const CLIENTS: &[(&str, &str)] = &[
    ("requests", "HTTP"),
    ("httpx", "HTTP"),
    ("aiohttp", "HTTP"),
    ("urllib3", "HTTP"),
    ("urllib.request", "HTTP"),
    ("http.client", "HTTP"),
    ("psycopg2", "PostgreSQL"),
    ("psycopg", "PostgreSQL"),
    ("asyncpg", "PostgreSQL"),
    ("pymysql", "MySQL"),
    ("MySQLdb", "MySQL"),
    ("sqlalchemy", "database"),
    ("sqlite3", "SQLite"),
    ("pymongo", "MongoDB"),
    ("redis", "Redis"),
    ("elasticsearch", "Elasticsearch"),
    ("boto3", "AWS"),
    ("botocore", "AWS"),
    ("grpc", "gRPC"),
    ("pika", "RabbitMQ"),
    ("kafka", "Kafka"),
    ("confluent_kafka", "Kafka"),
    ("smtplib", "SMTP"),
    ("socket", "socket"),
    ("ftplib", "FTP"),
    ("subprocess", "process"),
];

/// Modules of the standard library that stay in the process.
const INSIDE: &str = "abc argparse array ast asyncio base64 bisect calendar cmath codecs collections concurrent configparser contextlib copy csv ctypes dataclasses datetime decimal difflib email enum errno fnmatch fractions functools gc getpass glob gzip hashlib heapq hmac html importlib inspect io ipaddress itertools json keyword linecache locale logging lzma math mimetypes multiprocessing numbers operator os pathlib pickle platform pprint queue random re secrets select shlex shutil signal statistics string struct sys tempfile textwrap threading time timeit traceback types typing unicodedata unittest urllib uuid warnings weakref xml zipfile zlib zoneinfo __future__ typing_extensions";

const BUILTINS: &str = "cls abs all any ascii bin bool bytearray bytes callable chr classmethod compile complex delattr dict dir divmod enumerate eval exec filter float format frozenset getattr globals hasattr hash hex id input int isinstance issubclass iter len list locals map max memoryview min next object oct open ord pow print property range repr reversed round set setattr slice sorted staticmethod str sum super tuple type vars zip if elif while for in and or not return yield assert with lambda await except raise del is from global nonlocal else case match print Exception ValueError TypeError KeyError RuntimeError LookupError IndexError AttributeError NotImplementedError PermissionError TimeoutError ConnectionError OSError";

/// Methods of plain values, and of what a call gave back.
const PLAIN: &str = "add append as_dict capitalize clear copy count date decode dict discard encode endswith extend extract find format get group groups hexdigest index insert intersection isdigit isoformat items join json keys lower lstrip match model_dump pop popitem raise_for_status read remove replace reverse rsplit rstrip search setdefault sort split splitlines startswith strftime strip sub timestamp title total_seconds union update upper values write zfill debug info warning error exception";

/// Calls on a client that make another client, or only prepare one.
const PREPARES: &str = "session client resource connect connection cursor create_engine sessionmaker scoped_session pipeline begin channel from_url insecure_channel secure_channel text select insert update delete adapter mount close";

/// What an object that reaches another process is usually called: its methods are never passed over.
fn reaches_out(name: &str) -> bool {
    let holder = name
        .rsplit_once('.')
        .map_or("", |(holder, _)| holder)
        .to_lowercase();
    let holder = holder.rsplit('.').next().unwrap_or("");
    [
        "session", "client", "conn", "http", "cursor", "db", "database", "redis", "stub",
        "channel", "producer", "queue", "bucket",
    ]
    .iter()
    .any(|word| {
        holder.split('_').any(|part| part == *word) || holder.ends_with(word) && word.len() > 4
    })
}

fn listed(words: &str, word: &str) -> bool {
    words.split(' ').any(|known| known == word)
}

/// Where the code answers the request without this call: the handler a failure of it lands in.
/// A hop whose guard catches its failure is weak — there is a way through the code that does not
/// need it. A hop with no guard at all is strong, because its failure becomes the request's.
#[derive(Debug, Clone, PartialEq)]
pub struct Guard {
    /// The line that catches it, as written: `except TimeoutError:`, `with suppress(OSError):`.
    pub handler: String,
    pub file: String,
    pub line: usize,
    /// Whether what it names can be the failure of this hop: no type at all, `Exception`, an error
    /// a call out of the process raises, or an error of the hop's own library. False for a handler
    /// that names only the project's own error class — it catches a failure the code raised itself,
    /// and whether the hop's ever reaches it is not readable from the text.
    pub catches: bool,
}

/// The errors a call out of the process raises in Python, whatever the library.
const OUTSIDE: &str = "Exception BaseException OSError IOError EnvironmentError TimeoutError ConnectionError \
                       ConnectionResetError ConnectionRefusedError ConnectionAbortedError BrokenPipeError \
                       InterruptedError FileNotFoundError PermissionError BlockingIOError error";

/// The types a handler names, from either form it is written in.
fn named_in(handler: &str) -> Vec<String> {
    let inner = match (handler.find('('), handler.rfind(')')) {
        (Some(open), Some(close)) if open < close => handler[open + 1..close].to_string(),
        _ => handler
            .trim_start_matches("except")
            .trim_end_matches(':')
            .split(" as ")
            .next()
            .unwrap_or("")
            .to_string(),
    };
    inner
        .split(',')
        .map(|name| name.trim().trim_matches(['(', ')']).trim().to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

/// Whether `handler` can catch the failure of a call made through `library`.
fn answers(handler: &str, library: &str) -> bool {
    let names = named_in(handler);
    if names.is_empty() {
        return true; // `except:` catches everything there is.
    }
    names.iter().any(|name| {
        let last = name.rsplit('.').next().unwrap_or(name);
        let first = name.split('.').next().unwrap_or(name);
        listed(OUTSIDE, last) || first == library || library.starts_with(first) && first.len() > 2
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub to: String,
    pub timeout: String,
    pub file: String,
    pub line: usize,
    /// Reached through a method that was found by its name alone.
    pub guessed: bool,
    /// What answers a failure of it, when anything on the way to it does: innermost first among
    /// those that can catch this failure, else the innermost of those that may not.
    pub weak: Option<Guard>,
}

#[derive(Debug, Default)]
pub struct Found {
    pub calls: Vec<Call>,
    pub unknown: Vec<Call>,
}

#[derive(Debug, Clone)]
struct Block {
    /// `function`, or `Class.method`.
    name: String,
    start: usize,
    end: usize,
    /// The names its parameters bind. Inside the function these are whatever the caller passed, so
    /// they stand in front of a module of the same name: `def classify(request, …)` beside
    /// `import urllib.request` is the caller's dictionary, not the library.
    args: Vec<String>,
}

/// What a name in a file stands for.
#[derive(Debug, Clone, PartialEq)]
enum Is {
    /// A library that leaves the process: its name and what it reaches.
    Client(&'static str, &'static str),
    /// A module of the repository.
    Module(PathBuf),
    /// Something a module of the repository holds.
    Of(PathBuf, String),
    /// Stays in the process.
    Inside,
    Foreign,
}

struct Source {
    text: String,
    /// The text with strings and comments blanked, byte for byte.
    code: String,
    names: HashMap<String, Is>,
    functions: Vec<Block>,
    classes: Vec<Block>,
    /// The ranges a failure does not leave: `try` with a handler that does not raise again,
    /// and `with suppress(…)`.
    caught: Vec<Caught>,
}

/// A range of code whose failure the file itself answers, and the handler that answers it.
#[derive(Debug, Clone)]
struct Caught {
    start: usize,
    end: usize,
    handler: String,
    line: usize,
}

impl Source {
    /// Every guarded range `at` sits in, outermost first: a `try` inside a `try` answers it twice,
    /// and which of the two can catch this failure is not known until the hop names its library.
    fn guards(&self, at: usize) -> Vec<&Caught> {
        let mut out: Vec<&Caught> = self
            .caught
            .iter()
            .filter(|caught| caught.start <= at && at < caught.end)
            .collect();
        out.sort_by_key(|caught| caught.start);
        out
    }
}

/// Blank strings and comments, and keep every byte where it is.
fn blank(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut at = 0;
    let wipe = |out: &mut Vec<u8>, from: usize, to: usize| {
        for byte in &mut out[from..to] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    while at < bytes.len() {
        match bytes[at] {
            b'#' => {
                let end = text[at..]
                    .find('\n')
                    .map_or(bytes.len(), |found| at + found);
                wipe(&mut out, at, end);
                at = end;
            }
            quote @ (b'"' | b'\'') => {
                let long = bytes[at..].starts_with(&[quote; 3]);
                let close = if long { 3 } else { 1 };
                let mut end = at + close;
                while end < bytes.len()
                    && !bytes[end..].starts_with(&[quote; 3][..close])
                    && (long || bytes[end] != b'\n')
                {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                let end = (end + close).min(bytes.len());
                // The quotes stay, so an argument is still seen to be there.
                wipe(&mut out, at + 1, end - 1);
                at = end;
            }
            _ => at += 1,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where the bracket opened at `open` closes.
fn closes(code: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// Where the block whose header line holds `signature` ends: the first line after it indented no
/// deeper than `indent`.
fn indented(code: &str, signature: usize, indent: usize) -> usize {
    let mut end = code[signature..]
        .find('\n')
        .map_or(code.len(), |at| signature + at + 1);
    for line in code[end..].split_inclusive('\n') {
        let bare = line.trim_start();
        if !bare.is_empty() && line.len() - bare.len() <= indent {
            break;
        }
        end += line.len();
    }
    end
}

/// The ranges of `code` whose failure the file answers itself. A `try` counts when one of its
/// `except` clauses does not raise again — then there is a way on through the code without what
/// the body did. `with suppress(…)` always counts. Nothing else is read as a guard: a failure
/// that is not caught here reaches the caller.
fn catches(code: &str) -> Vec<Caught> {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    static CLAUSE: OnceLock<Regex> = OnceLock::new();
    static RAISES: OnceLock<Regex> = OnceLock::new();
    let head = HEAD.get_or_init(|| {
        Regex::new(r"(?m)^([ \t]*)(try[ \t]*:|(?:async[ \t]+)?with[ \t]+[\w.]*suppress[ \t]*\()")
            .expect("guards")
    });
    let clause = CLAUSE.get_or_init(|| {
        Regex::new(r"^([ \t]*)(except\b[^\n]*|else[ \t]*:|finally[ \t]*:)").expect("clauses")
    });
    let raises = RAISES.get_or_init(|| Regex::new(r"(?m)^[ \t]*raise\b").expect("raises"));
    let line_of = |at: usize| code[..at].matches('\n').count() + 1;
    let mut out = Vec::new();
    for found in head.captures_iter(code) {
        let indent = found[1].len();
        let keyword = found.get(2).expect("a keyword");
        if !keyword.as_str().starts_with("try") {
            // `with suppress(…)`: the whole statement, however many lines its arguments take.
            let close = closes(code, keyword.end() - 1);
            let said: String = code[keyword.start()..=close.min(code.len() - 1)]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            out.push(Caught {
                start: keyword.start(),
                end: indented(code, close, indent),
                handler: format!("{said}:"),
                line: line_of(keyword.start()),
            });
            continue;
        }
        // The handlers that follow the body, each at the `try`'s own indentation.
        let mut at = indented(code, keyword.start(), indent);
        while let Some(next) = clause.captures(&code[at..]) {
            let mark = next.get(2).expect("a clause");
            if next[1].len() != indent {
                break;
            }
            let end = indented(code, at + mark.start(), indent);
            if mark.as_str().starts_with("except") && !raises.is_match(&code[at + mark.end()..end])
            {
                out.push(Caught {
                    start: keyword.start(),
                    end: at,
                    handler: mark
                        .as_str()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                    line: line_of(at + mark.start()),
                });
                break;
            }
            at = end;
        }
    }
    out
}

fn blocks(code: &str, word: &str) -> Vec<Block> {
    let head = Regex::new(&format!(
        r"(?m)^([ \t]*)(?:async[ \t]+)?{word}[ \t]+(\w+)[ \t]*([(:])"
    ))
    .expect("blocks");
    head.captures_iter(code)
        .map(|found| {
            let indent = found[1].len();
            let mark = found.get(3).expect("a mark");
            let signature = if mark.as_str() == "(" {
                closes(code, mark.start())
            } else {
                mark.start()
            };
            let end = indented(code, signature, indent);
            let args = if mark.as_str() == "(" {
                parameters(&code[mark.start() + 1..signature])
            } else {
                Vec::new()
            };
            Block {
                name: found[2].to_string(),
                start: signature,
                end,
                args,
            }
        })
        .collect()
}

/// The names a parameter list binds, `self` and `cls` apart: one identifier per part, at the depth
/// the list itself is, so a default value with its own commas or brackets is passed over.
fn parameters(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut part) = (0usize, String::new());
    for letter in list.chars().chain(std::iter::once(',')) {
        match letter {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let name: String = part
                    .trim()
                    .trim_start_matches('*')
                    .trim()
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() && name != "self" && name != "cls" {
                    out.push(name);
                }
                part.clear();
                continue;
            }
            _ => {}
        }
        part.push(letter);
    }
    out
}

fn client(module: &str) -> Option<Is> {
    CLIENTS
        .iter()
        .find(|(name, _)| {
            module == *name
                || module
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
        .map(|(name, reaches)| Is::Client(name, reaches))
}

struct Reader {
    root: PathBuf,
    sources: HashMap<PathBuf, Option<std::rc::Rc<Source>>>,
    seen: HashSet<(PathBuf, String)>,
    found: Found,
    /// The methods of the repository's classes by name, read when first asked for.
    methods: Option<HashMap<String, Vec<(PathBuf, String)>>>,
    /// How many methods found by name alone the walk is inside of.
    guessing: usize,
    /// The handlers the walk is inside of, outermost first: the innermost is what makes a hop
    /// found here weak. A guard at the caller counts, so strength is a property of the way
    /// through the code, not of the call on its own.
    guards: Vec<Guard>,
}

/// A method more classes than this define says nothing about which one is called.
const MANY: usize = 4;

impl Reader {
    /// Follow the methods called as the last part of `name`, whichever class of the repository has them.
    fn by_name(&mut self, name: &str, depth: usize) -> bool {
        if self.methods.is_none() {
            let (_, files, _) = crate::util::git(
                &self.root,
                &[
                    "ls-files",
                    "-z",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                    "*.py",
                ],
            );
            let mut methods: HashMap<String, Vec<(PathBuf, String)>> = HashMap::new();
            for file in files
                .split('\0')
                .filter(|file| !file.is_empty() && !crate::loosened::is_test(file))
                .take(5_000)
            {
                let file = self.root.join(file);
                let Some(source) = self.source(&file) else {
                    continue;
                };
                for function in &source.functions {
                    if let Some((_, method)) = function.name.split_once('.') {
                        methods
                            .entry(method.to_string())
                            .or_default()
                            .push((file.clone(), function.name.clone()));
                    }
                }
            }
            self.methods = Some(methods);
        }
        let Some((_, method)) = name.rsplit_once('.') else {
            return false;
        };
        let held = self
            .methods
            .as_ref()
            .and_then(|methods| methods.get(method))
            .cloned()
            .unwrap_or_default();
        if held.is_empty() || held.len() > MANY {
            return false;
        }
        self.guessing += 1;
        for (file, method) in held {
            self.walk(&file, &method, depth + 1);
        }
        self.guessing -= 1;
        true
    }

    /// The file of a module: from the root, from `src`, and from every folder above the file that names it.
    fn module(&self, name: &str, by: &Path) -> Option<PathBuf> {
        let dots = name.len() - name.trim_start_matches('.').len();
        let rest = name.trim_start_matches('.').replace('.', "/");
        let mut bases: Vec<PathBuf> = Vec::new();
        if dots > 0 {
            bases.extend(by.ancestors().nth(dots).map(Path::to_path_buf));
        } else {
            bases.extend([self.root.clone(), self.root.join("src")]);
            bases.extend(
                by.ancestors()
                    .skip(1)
                    .take_while(|dir| dir.starts_with(&self.root))
                    .map(Path::to_path_buf),
            );
        }
        bases.into_iter().find_map(|base| {
            let base = if rest.is_empty() {
                base
            } else {
                base.join(&rest)
            };
            [base.with_extension("py"), base.join("__init__.py")]
                .into_iter()
                .find(|file| file.is_file() && file.starts_with(&self.root))
        })
    }

    fn place(&self, module: &str, by: &Path) -> Is {
        if let Some(file) = self.module(module, by) {
            return Is::Module(file);
        }
        client(module).unwrap_or_else(|| {
            let top = module.split('.').next().unwrap_or("");
            if listed(INSIDE, top) {
                Is::Inside
            } else {
                Is::Foreign
            }
        })
    }

    fn source(&mut self, file: &Path) -> Option<std::rc::Rc<Source>> {
        if let Some(held) = self.sources.get(file) {
            return held.clone();
        }
        let read = std::fs::read_to_string(file).ok().map(|text| {
            static IMPORT: OnceLock<Regex> = OnceLock::new();
            static FROM: OnceLock<Regex> = OnceLock::new();
            let import = IMPORT
                .get_or_init(|| Regex::new(r"(?m)^[ \t]*import[ \t]+([^\n]+)").expect("imports"));
            let from = FROM.get_or_init(|| {
                Regex::new(r"(?m)^[ \t]*from[ \t]+([\w.]+)[ \t]+import[ \t]+(\([^)]*\)|[^\n]+)")
                    .expect("imports")
            });
            let code = blank(&text);
            let mut names = HashMap::new();
            let parts = |list: &str| -> Vec<(String, String)> {
                list.trim_matches(['(', ')'])
                    .split(',')
                    .map(|part| part.split_whitespace().collect::<Vec<_>>())
                    .filter(|part| !part.is_empty())
                    .map(|part| {
                        (
                            part[0].to_string(),
                            part.get(2).unwrap_or(&part[0]).to_string(),
                        )
                    })
                    .collect()
            };
            for found in import.captures_iter(&code) {
                for (module, name) in parts(&found[1]) {
                    let is = self.place(&module, file);
                    names.insert(name, is);
                }
            }
            for found in from.captures_iter(&code) {
                let module = &found[1];
                for (item, name) in parts(&found[2]) {
                    let inner = if module.ends_with('.') {
                        format!("{module}{item}")
                    } else {
                        format!("{module}.{item}")
                    };
                    let is = match (self.module(&inner, file), self.place(module, file)) {
                        (Some(file), _) => Is::Module(file),
                        (None, Is::Module(file)) => Is::Of(file, item),
                        // `from urllib import request`: the module inside is the one that leaves.
                        (None, other) => client(&inner).unwrap_or(other),
                    };
                    names.insert(name, is);
                }
            }
            let classes = blocks(&code, "class");
            let mut functions = blocks(&code, "def");
            for function in &mut functions {
                if let Some(class) = classes
                    .iter()
                    .rfind(|class| class.start < function.start && function.end <= class.end)
                {
                    function.name = format!("{}.{}", class.name, function.name);
                }
            }
            let caught = catches(&code);
            let mut source = Source {
                text,
                code,
                names,
                functions,
                classes,
                caught,
            };
            learn(&mut source, file);
            std::rc::Rc::new(source)
        });
        self.sources.insert(file.to_path_buf(), read.clone());
        read
    }

    fn unknown(&mut self, to: &str, file: &Path, line: usize) {
        if !self.found.unknown.iter().any(|call| call.to == to) {
            let file = self.shown(file);
            // The library is not known here, so only a handler that catches whatever there is counts.
            let weak = self
                .guards
                .iter()
                .rev()
                .find(|guard| named_in(&guard.handler).is_empty())
                .cloned()
                .map(|guard| Guard {
                    catches: true,
                    ..guard
                });
            let weak = weak.or_else(|| self.guards.last().cloned());
            self.found.unknown.push(Call {
                to: to.to_string(),
                timeout: String::new(),
                file,
                line,
                guessed: self.guessing > 0,
                weak,
            });
        }
    }

    fn shown(&self, file: &Path) -> String {
        file.strip_prefix(&self.root)
            .unwrap_or(file)
            .to_string_lossy()
            .into_owned()
    }

    /// Follow `name` of `file`, through what the file only passes on. False when it is not there.
    fn walk(&mut self, file: &Path, name: &str, depth: usize) -> bool {
        let Some(source) = self.source(file) else {
            return false;
        };
        let made = source.classes.iter().any(|class| class.name == name);
        let wanted = if made {
            format!("{name}.__init__")
        } else {
            name.to_string()
        };
        let Some(function) = source
            .functions
            .iter()
            .find(|function| function.name == wanted)
            .cloned()
        else {
            let (head, rest) = name
                .split_once('.')
                .map_or((name, String::new()), |(head, rest)| {
                    (head, format!(".{rest}"))
                });
            return match source.names.get(head).cloned() {
                Some(Is::Of(other, item)) if other != file => {
                    depth < 40 && self.walk(&other, &format!("{item}{rest}"), depth + 1)
                }
                // A class that keeps its parent's method, or needs no `__init__`.
                _ => made,
            };
        };
        let once = format!(
            "{wanted}{}",
            if self.guards.is_empty() {
                ""
            } else {
                " (guarded)"
            }
        );
        if depth >= 40 || !self.seen.insert((file.to_path_buf(), once)) {
            return true;
        }
        static CALL: OnceLock<Regex> = OnceLock::new();
        let calls = CALL.get_or_init(|| {
            Regex::new(r"([A-Za-z_]\w*(?:\s*\.\s*[A-Za-z_]\w*)*)\s*\(").expect("calls")
        });
        for found in calls.captures_iter(&source.code[function.start..function.end]) {
            let target = found.get(1).expect("a target");
            let at = function.start + target.start();
            let before = source.code[..at].trim_end();
            if before.ends_with("def") || before.ends_with("class") {
                continue;
            }
            let name: String = target.as_str().split_whitespace().collect();
            let on_result = before.ends_with('.');
            let open = function.start + found.get(0).expect("a call").end() - 1;
            let caught: Vec<Guard> = source
                .guards(at)
                .into_iter()
                .map(|caught| Guard {
                    handler: caught.handler.clone(),
                    file: self.shown(file),
                    line: caught.line,
                    catches: false,
                })
                .collect();
            let guarded = caught.len();
            self.guards.extend(caught);
            self.call(&source, file, &function, &name, on_result, at, open, depth);
            self.guards.truncate(self.guards.len() - guarded);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn call(
        &mut self,
        source: &Source,
        file: &Path,
        function: &Block,
        name: &str,
        on_result: bool,
        at: usize,
        open: usize,
        depth: usize,
    ) {
        let line = source.code[..at].matches('\n').count() + 1;
        let last = name.rsplit('.').next().unwrap_or(name);
        if on_result {
            // A method of what a call gave back: `session.query(…).all()` was counted where it began.
            return;
        }
        if !name.contains('.') && listed(BUILTINS, name) {
            return;
        }
        let class = function
            .name
            .split_once('.')
            .map(|(class, _)| class.to_string());
        if let (Some(method), Some(class)) = (name.strip_prefix("self."), &class) {
            if !method.contains('.') && self.walk(file, &format!("{class}.{method}"), depth + 1) {
                return;
            }
        }
        // The longest beginning of the name that is known: `self.db.execute` by `self.db`.
        let first = name.split('.').next().unwrap_or(name);
        let shadowed = function.args.iter().any(|arg| arg == first);
        let mut head = name;
        let known = if shadowed {
            None
        } else {
            loop {
                if let Some(is) = source.names.get(head) {
                    break Some((
                        is.clone(),
                        name[head.len()..].trim_start_matches('.').to_string(),
                    ));
                }
                match head.rsplit_once('.') {
                    Some((shorter, _)) => head = shorter,
                    None => break None,
                }
            }
        };
        match known {
            Some((Is::Inside, _)) => {}
            Some((Is::Client(library, reaches), rest)) => {
                let makes = last.starts_with(|c: char| c.is_uppercase()) && last != "Popen"
                    || listed(PREPARES, &last.to_lowercase());
                if !makes && !(rest.is_empty() && head != name) {
                    self.hop(source, file, library, reaches, line, open);
                }
            }
            Some((Is::Module(other), rest)) => {
                if rest.is_empty() || !self.walk(&other, &rest, depth + 1) {
                    self.unknown(name, file, line);
                }
            }
            Some((Is::Of(other, item), rest)) => {
                let wanted = if rest.is_empty() {
                    item
                } else {
                    format!("{item}.{rest}")
                };
                if !self.walk(&other, &wanted, depth + 1) {
                    self.unplaced(name, file, line, depth);
                }
            }
            // Making an object of a library that is not known: what is called on it is listed.
            Some((Is::Foreign, _)) if last.starts_with(|c: char| c.is_uppercase()) => {}
            Some((Is::Foreign, _)) => self.unknown(name, file, line),
            None if !name.contains('.') => {
                if !self.walk(file, name, depth + 1) {
                    self.unknown(name, file, line);
                }
            }
            None if self.walk(file, name, depth + 1) => {}
            None => self.unplaced(name, file, line, depth),
        }
    }

    /// A method of something whose class the text does not show.
    fn unplaced(&mut self, name: &str, file: &Path, line: usize, depth: usize) {
        let last = name.rsplit('.').next().unwrap_or(name);
        let plain = listed(PLAIN, last);
        if reaches_out(name) || !plain && !self.by_name(name, depth) {
            self.unknown(name, file, line);
        }
    }

    fn hop(
        &mut self,
        source: &Source,
        file: &Path,
        library: &str,
        reaches: &str,
        line: usize,
        open: usize,
    ) {
        static HOST: OnceLock<Regex> = OnceLock::new();
        static TIMEOUT: OnceLock<Regex> = OnceLock::new();
        let end = closes(&source.code, open);
        let host = HOST.get_or_init(|| Regex::new(r#"https?://([\w.\-]+)"#).expect("hosts"));
        let timeout =
            TIMEOUT.get_or_init(|| Regex::new(r"\btimeout\s*=\s*([^,)\n]+)").expect("timeouts"));
        let to = host.captures(&source.text[open..end]).map_or_else(
            || format!("{reaches} ({library})"),
            |found| found[1].to_string(),
        );
        let timeout = match timeout.captures(&source.code[open..end]) {
            Some(found) => match found[1].trim() {
                "None" => "none".to_string(),
                number if number.parse::<f64>().is_ok() => format!("{number} s"),
                other => format!("unknown: `{other}`"),
            },
            // Without the argument these two wait for ever.
            None if matches!(library, "requests" | "urllib.request") => "none".to_string(),
            None => "unknown: not set at the call".to_string(),
        };
        let file = self.shown(file);
        // The innermost handler that can catch a failure of this library; failing that, the innermost
        // there is, so the draft can say that something catches but not that it catches this.
        let weak = self
            .guards
            .iter()
            .rev()
            .find(|guard| answers(&guard.handler, library))
            .cloned()
            .map(|guard| Guard {
                catches: true,
                ..guard
            })
            .or_else(|| self.guards.last().cloned());
        self.found.calls.push(Call {
            to,
            timeout,
            file,
            line,
            guessed: self.guessing > 0,
            weak,
        });
    }
}

/// What the variables of a file hold, as far as an assignment shows it: a client, one of the repository's
/// classes, or a value.
fn learn(source: &mut Source, file: &Path) {
    static SET: OnceLock<Regex> = OnceLock::new();
    let set = SET.get_or_init(|| {
        Regex::new(r"(?m)(?:^[ \t]*((?:self\.)?\w+)[ \t]*(?::[^=\n]+)?=[ \t]*(?:await[ \t]+)?([\w.]+)\()|(?:\bwith[ \t]+([\w.]+)\([^\n]*\)[ \t]+as[ \t]+(\w+))").expect("assignments")
    });
    for found in set.captures_iter(&source.code) {
        let part = |at: usize| found.get(at).map(|part| part.as_str());
        let (Some(name), Some(from)) = (part(1).or(part(4)), part(2).or(part(3))) else {
            continue;
        };
        let last = from.rsplit('.').next().unwrap_or(from);
        let mut head = from;
        let origin = loop {
            if let Some(is) = source.names.get(head) {
                break Some(is.clone());
            }
            match head.rsplit_once('.') {
                Some((shorter, _)) => head = shorter,
                None => break None,
            }
        };
        let holds = match origin {
            Some(Is::Client(library, reaches))
                if last.starts_with(|c: char| c.is_uppercase())
                    || listed(PREPARES, &last.to_lowercase()) =>
            {
                Some(Is::Client(library, reaches))
            }
            // What a call over the network gave back is a value here.
            Some(Is::Client(..) | Is::Inside) => Some(Is::Inside),
            Some(Is::Of(other, item))
                if head == from && item.starts_with(|c: char| c.is_uppercase()) =>
            {
                Some(Is::Of(other, item))
            }
            Some(Is::Module(other)) if last.starts_with(|c: char| c.is_uppercase()) => {
                Some(Is::Of(other, last.to_string()))
            }
            None if source.classes.iter().any(|class| class.name == from) => {
                Some(Is::Of(file.to_path_buf(), from.to_string()))
            }
            _ => None,
        };
        match holds {
            Some(is) => {
                source.names.entry(name.to_string()).or_insert(is);
            }
            None => {}
        }
    }
}

/// Every call that leaves the process on the way through `function`, and what could not be placed.
pub fn follow(root: &Path, file: &str, function: &str) -> crate::util::Result<Found> {
    let root = crate::util::realpath(root);
    let path = crate::util::realpath(&root.join(file));
    if !path.starts_with(&root) || !path.is_file() {
        crate::bail!("{file} is not a file of this repository");
    }
    let mut reader = Reader {
        root,
        sources: HashMap::new(),
        seen: HashSet::new(),
        found: Found::default(),
        methods: None,
        guessing: 0,
        guards: Vec::new(),
    };
    if !reader.walk(&path, function, 0) {
        crate::bail!("{file} defines no `{function}` (a method is `Class.method`)");
    }
    Ok(reader.found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_followed_through_the_repository_and_the_rest_is_unknown() {
        let dir = crate::util::TempDir::new("chain-python-").unwrap();
        let put = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put(
            "shop/orders.py",
            r#"import json, requests
from .stock import Stock, reserve as take
from shop import prices
import stripe

session = requests.Session()

def create_order(
    body,
    notify,
) -> dict:
    """Never calls requests.get("https://doc.example")."""
    data = json.loads(body)  # requests.get("https://comment.example")
    price = prices.of(data["id"])
    take(data["id"])
    stock = Stock()
    stock.confirm(data)
    stripe.Charge.create(amount=price)
    notify.send(data)
    answer = session.post(
        "https://mail.internal/send",
        json=data,
    )
    data.get("x")
    return answer.json()

def other():
    requests.get("https://never.example")
"#,
        );
        put("shop/prices.py", "import httpx, os\nLIMIT = 2\ndef of(id):\n    if id: return again(id)\ndef again(id):\n    of(id)\n    return httpx.get(f\"https://prices.internal/{id}\", timeout=1.5).json()\n");
        put("shop/stock.py", "import psycopg2\nimport redis\nclass Stock:\n    def __init__(self):\n        self.db = psycopg2.connect('dbname=x')\n        self.cur = self.db.cursor()\n    def confirm(self, data):\n        self._write(data)\n    def _write(self, data):\n        self.cur.execute('update', data)\ncache = redis.Redis()\ndef reserve(id):\n    cache.set(id, 1, timeout=LIMIT)\n");
        put("shop/__init__.py", "");
        let found = follow(dir.path(), "shop/orders.py", "create_order").unwrap();
        let calls: Vec<String> = found
            .calls
            .iter()
            .map(|call| {
                format!(
                    "{} | {} | {}:{}",
                    call.to, call.timeout, call.file, call.line
                )
            })
            .collect();
        assert_eq!(
            calls,
            [
                "prices.internal | 1.5 s | shop/prices.py:7",
                "Redis (redis) | unknown: `LIMIT` | shop/stock.py:13",
                "PostgreSQL (psycopg2) | unknown: not set at the call | shop/stock.py:10",
                "mail.internal | none | shop/orders.py:20",
            ]
        );
        let unknown: Vec<&str> = found.unknown.iter().map(|call| call.to.as_str()).collect();
        assert_eq!(unknown, ["stripe.Charge.create", "notify.send"]);
        // A method is found by its name when few classes have it; a client by what it is called.
        put("shop/pay.py", "from .ways import way\ndef pay(id, gateway, prices, cache_client):\n    prices.get(id)\n    cache_client.get(id)\n    gateway.charge(id)\n");
        put("shop/ways.py", "import httpx\nclass Card:\n    def charge(self, id):\n        httpx.post('https://card.example/pay', timeout=2)\n");
        crate::testutil::git(dir.path(), &["git", "init", "-q"]);
        let found = follow(dir.path(), "shop/pay.py", "pay").unwrap();
        assert_eq!(
            found
                .calls
                .iter()
                .map(|call| (call.to.as_str(), call.guessed))
                .collect::<Vec<_>>(),
            [("card.example", true)]
        );
        assert_eq!(
            found
                .unknown
                .iter()
                .map(|call| call.to.as_str())
                .collect::<Vec<_>>(),
            ["cache_client.get"]
        );
        assert!(follow(dir.path(), "shop/orders.py", "nothing").is_err());
        assert!(follow(dir.path(), "../x.py", "f").is_err());
    }

    /// Weak and strong are read, not argued: weak is a handler on the way to the call that does not
    /// raise again, strong is the absence of one. The handler may be in another file than the call.
    #[test]
    fn strength_is_read_from_what_catches_the_failure() {
        let dir = crate::util::TempDir::new("chain-strength-").unwrap();
        let put = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put("shop/__init__.py", "");
        put(
            "shop/calls.py",
            r#"import httpx
from contextlib import suppress

def strong():
    httpx.get("https://a.example", timeout=1)

def swallowed():
    try:
        httpx.get("https://b.example", timeout=1)
    except httpx.HTTPError:
        return None

def raised():
    try:
        httpx.get("https://c.example", timeout=1)
    except httpx.HTTPError as error:
        raise RuntimeError("no") from error

def first_handler_wins():
    try:
        httpx.get("https://d.example", timeout=1)
    except TimeoutError:
        raise
    except httpx.HTTPError:
        pass

def suppressed():
    with suppress(httpx.HTTPError):
        httpx.get("https://e.example", timeout=1)

def in_the_handler():
    try:
        pass
    except Exception:
        httpx.get("https://f.example", timeout=1)

def only_our_own_error():
    try:
        httpx.get("https://g.example", timeout=1)
    except ShopError:
        return None

def ours_outside_and_theirs_inside():
    try:
        try:
            httpx.get("https://h.example", timeout=1)
        except ShopError:
            return None
    except OSError:
        return None
"#,
        );
        // The guard is at the caller, the call is a file away: the request goes on all the same.
        put("shop/far.py", "from .calls import strong\ndef caller():\n    try:\n        strong()\n    except Exception:\n        return None\n\ndef plain_caller():\n    strong()\n");
        let read = |function: &str| -> Vec<(String, Option<String>)> {
            let file = if function.starts_with("caller") || function.starts_with("plain") {
                "shop/far.py"
            } else {
                "shop/calls.py"
            };
            follow(dir.path(), file, function)
                .unwrap()
                .calls
                .iter()
                .map(|call| {
                    let said = call.weak.as_ref().map(|guard| {
                        format!(
                            "{}{} {}:{}",
                            if guard.catches { "" } else { "may not catch: " },
                            guard.handler,
                            guard.file,
                            guard.line
                        )
                    });
                    (call.to.clone(), said)
                })
                .collect()
        };
        assert_eq!(read("strong"), [("a.example".to_string(), None)]);
        assert_eq!(
            read("swallowed"),
            [(
                "b.example".to_string(),
                Some("except httpx.HTTPError: shop/calls.py:10".to_string())
            )]
        );
        assert_eq!(read("raised"), [("c.example".to_string(), None)]);
        assert_eq!(
            read("first_handler_wins"),
            [(
                "d.example".to_string(),
                Some("except httpx.HTTPError: shop/calls.py:24".to_string())
            )]
        );
        assert_eq!(
            read("suppressed"),
            [(
                "e.example".to_string(),
                Some("with suppress(httpx.HTTPError): shop/calls.py:28".to_string())
            )]
        );
        // A call in the handler itself is not guarded by it.
        assert_eq!(read("in_the_handler"), [("f.example".to_string(), None)]);
        assert_eq!(
            read("caller"),
            [(
                "a.example".to_string(),
                Some("except Exception: shop/far.py:5".to_string())
            )]
        );
        assert_eq!(read("plain_caller"), [("a.example".to_string(), None)]);
        // A handler that names only the project's own error settles nothing: it is said, not believed.
        assert_eq!(
            read("only_our_own_error"),
            [(
                "g.example".to_string(),
                Some("may not catch: except ShopError: shop/calls.py:40".to_string())
            )]
        );
        // The one that can catch it wins over the nearer one that cannot.
        assert_eq!(
            read("ours_outside_and_theirs_inside"),
            [(
                "h.example".to_string(),
                Some("except OSError: shop/calls.py:49".to_string())
            )]
        );
    }
}
