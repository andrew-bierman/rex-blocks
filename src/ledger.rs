//! Ledger adapter: line parsing (docs/LEDGER-SCHEMA.md) and a live tailer over
//! a single JSONL file or a directory of daily files.
//!
//! Everything the rest of the program knows about ledger lines goes through
//! [`parse_line_ex`]. Changing the on-disk format means changing only this file.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

/// Who ran the command. Only present when the ledger records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Actor {
    Human,
    Agent,
    #[default]
    Unknown,
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Actor::Human => "human",
            Actor::Agent => "agent",
            Actor::Unknown => "unknown",
        }
    }
}

/// One command, normalised from a ledger line.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Stable id used for bookmarks: the ledger's `id`, else `<rex_block>@<ts>`.
    pub id: String,
    pub ts: f64,
    pub end: Option<f64>,
    pub exit: Option<i32>,
    pub cwd: Option<String>,
    pub cmd: String,
    pub host: Option<String>,
    pub session: Option<String>,
    pub block: String,
    pub actor: Actor,
    pub snippet: Option<String>,
    pub snippet_truncated: bool,
    /// The writer cut `cmd` (hook `trunc: true`); it must not be re-run.
    pub cmd_truncated: bool,
}

impl Entry {
    pub fn duration(&self) -> Option<f64> {
        self.end.map(|e| (e - self.ts).max(0.0))
    }

    /// Exit status is known and non-zero.
    pub fn failed(&self) -> bool {
        matches!(self.exit, Some(c) if c != 0)
    }
}

/// The bash DEBUG-trap hook can record its own plumbing as a command
/// (observed: `PROMPT_COMMAND=__rl_precmd`). Hide those.
fn is_junk(cmd: &str) -> bool {
    let c = cmd.trim();
    c.is_empty() || c.starts_with("PROMPT_COMMAND=") || c.starts_with("__rl_")
}

/// Longest snippet kept per entry (bytes). The writer's own limit is unknown.
pub const SNIPPET_MAX: usize = 16 * 1024;
/// Longest line the tailer will buffer or parse (bytes); longer ones are dropped and counted.
pub const MAX_LINE: usize = 256 * 1024;
/// Timestamps at or above this are epoch milliseconds, below it epoch seconds
/// (1e11 s is the year 5138; 1e11 ms is 1973).
const MS_THRESHOLD: f64 = 1e11;

/// A character that draws as nothing or reorders the text around it (zero-width
/// spaces, bidirectional overrides and isolates, line separators, Hangul fillers, tag
/// characters and the supplementary variation selectors). A command with one reads
/// differently from what the shell gets, so it must not be vetted by eye and re-run.
/// Joiners (U+200C, U+200D) and the variation selectors up to U+FE0F are left out: emoji
/// and several scripts need them. The pixel packages have the same list.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// Not safe to show raw or type into a shell: a control character, or one that hides
/// or reorders text.
pub fn is_unsafe_char(c: char) -> bool {
    c.is_control() || is_invisible(c)
}

/// Make captured output safe to draw: strip ANSI sequences, expand tabs, drop
/// remaining control characters (a stray `\r` would corrupt the TUI) and show
/// invisible or reordering characters as `\u{fffd}` instead of letting them act.
fn sanitize(s: &str) -> String {
    strip_ansi_escapes::strip_str(s.replace('\t', "    "))
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .map(|c| if is_invisible(c) { '\u{fffd}' } else { c })
        .collect()
}

/// Cut `s` to at most `max` bytes on a char boundary. Returns whether it cut.
fn clip(s: &mut String, max: usize) -> bool {
    if s.len() <= max {
        return false;
    }
    let mut n = max;
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    s.truncate(n);
    true
}

/// Outcome of parsing one line.
#[derive(Debug, PartialEq)]
pub enum Parsed {
    Entry(Box<Entry>),
    /// Valid but intentionally hidden (shell plumbing recorded as a command).
    Junk,
    /// A well-formed object this reader does not understand: unknown `v` or `kind`.
    Unsupported,
    /// Not JSON, not an object, or a required field is missing or mistyped.
    Bad,
}

/// Parse one JSONL line. Required: `ts` (number), `cmd` (string), and a block
/// id under `rex_block` or `block`. Optional fields are lenient: a field of
/// the wrong type is ignored, it never drops the entry.
pub fn parse_line_ex(line: &str) -> Parsed {
    let Ok(Value::Object(o)) = serde_json::from_str::<Value>(line.trim()) else {
        return Parsed::Bad;
    };
    // Version gate: absent = the legacy rex-blocks shape; 1 = the rex-ledger
    // hook shape; anything else is a schema this reader cannot interpret.
    match o.get("v") {
        None => {}
        Some(v) if v.as_i64() == Some(1) => {}
        Some(_) => return Parsed::Unsupported,
    }
    match o.get("kind") {
        None => {}
        Some(k) if k.as_str() == Some("command") => {}
        Some(_) => return Parsed::Unsupported,
    }
    let text = |k: &str| o.get(k).and_then(Value::as_str);
    let num = |k: &str| o.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
    let (Some(ts_raw), Some(cmd)) = (num("ts"), text("cmd")) else {
        return Parsed::Bad;
    };
    // An empty id is the same as none: fall back to the other field.
    let id_text = |k: &str| text(k).filter(|s| !s.is_empty());
    let block = id_text("rex_block")
        .or_else(|| id_text("block"))
        .unwrap_or_default();
    if block.is_empty() {
        return Parsed::Bad;
    }
    if is_junk(cmd) {
        return Parsed::Junk;
    }
    let ms = ts_raw >= MS_THRESHOLD;
    let secs = |n: f64| if ms { n / 1000.0 } else { n };
    let ts = secs(ts_raw);
    let end = num("end")
        .map(secs)
        .or_else(|| num("dur_ms").filter(|d| *d >= 0.0).map(|d| ts + d / 1000.0))
        // An end before the start is a bad value, not a zero duration.
        .filter(|e| *e >= ts);
    let actor = match text("actor") {
        Some("human") => Actor::Human,
        Some("agent") => Actor::Agent,
        _ => Actor::Unknown,
    };
    let mut snippet = text("snippet").map(sanitize).filter(|s| !s.is_empty());
    let mut snippet_truncated = o
        .get("snippet_truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(s) = snippet.as_mut() {
        snippet_truncated |= clip(s, SNIPPET_MAX);
    }
    Parsed::Entry(Box::new(Entry {
        id: text("id")
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{block}@{ts:.6}")),
        ts,
        end,
        exit: o
            .get("exit")
            .and_then(Value::as_i64)
            .map(|c| c.clamp(i32::MIN as i64, i32::MAX as i64) as i32),
        cwd: text("cwd").map(str::to_owned),
        cmd: cmd.to_owned(),
        host: text("host").map(str::to_owned),
        session: id_text("rex_session")
            .or_else(|| id_text("session"))
            .map(str::to_owned),
        block: block.to_owned(),
        actor,
        snippet,
        snippet_truncated,
        cmd_truncated: o.get("trunc").and_then(Value::as_bool).unwrap_or(false),
    }))
}

impl Entry {
    /// The hook replaced a secret in `cmd` with this marker, so it is not the
    /// command that ran: `export KEY=[REDACTED]` would overwrite the real key.
    pub fn cmd_redacted(&self) -> bool {
        self.cmd.contains("[REDACTED]")
    }

    /// `cmd` had bytes that are not UTF-8, which the reader replaced: `rm caf\xe9`
    /// is not the command on record any more.
    pub fn cmd_garbled(&self) -> bool {
        self.cmd.contains('\u{FFFD}')
    }

    /// `cmd` is not exactly what ran, so it must not be offered for typing.
    pub fn cmd_inexact(&self) -> bool {
        self.cmd_truncated || self.cmd_redacted() || self.cmd_garbled()
    }
}

#[cfg(test)]
/// Parse one JSONL line. `None` means "skip this line" (see [`parse_line_ex`]
/// for why); never an error, so one bad line cannot stop the tail.
pub fn parse_line(line: &str) -> Option<Entry> {
    match parse_line_ex(line) {
        Parsed::Entry(e) => Some(*e),
        _ => None,
    }
}

/// Lines the reader could not use. Surfaced in the UI so schema drift does not
/// look like an empty ledger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Malformed JSON or a missing/mistyped required field.
    pub bad: u64,
    /// Unknown `v` or `kind`.
    pub unsupported: u64,
    /// Longer than [`MAX_LINE`].
    pub oversize: u64,
}

impl Stats {
    pub fn total(&self) -> u64 {
        self.bad + self.unsupported + self.oversize
    }

    fn add(&mut self, o: Stats) {
        self.bad += o.bad;
        self.unsupported += o.unsupported;
        self.oversize += o.oversize;
    }
}

/// Ledger location: `$REX_LEDGER_DIR` (as the hook reads it), else
/// `${XDG_DATA_HOME:-$HOME/.local/share}/rex-ledger` on Unix (matching
/// `rex-ledger`'s own XDG default on both Linux and macOS). A directory; day
/// files are in `commands/`.
pub fn default_path() -> PathBuf {
    default_path_with(
        std::env::var_os("REX_LEDGER_DIR").as_deref(),
        std::env::var_os("XDG_DATA_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

fn default_path_with(
    rex_ledger_dir: Option<&std::ffi::OsStr>,
    xdg_data_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> PathBuf {
    if let Some(d) = rex_ledger_dir.filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    if let Some(d) = xdg_data_home.filter(|d| !d.is_empty()) {
        return PathBuf::from(d).join("rex-ledger");
    }
    #[cfg(unix)]
    if let Some(h) = home.filter(|h| !h.is_empty()) {
        return PathBuf::from(h).join(".local/share/rex-ledger");
    }
    #[cfg(not(unix))]
    let _ = home;
    directories::BaseDirs::new()
        .map(|d| d.data_dir().join("rex-ledger"))
        .unwrap_or_else(|| PathBuf::from("rex-ledger"))
}

/// Largest total slice of existing files read on first poll. Older history is
/// dropped; a ledger can grow without bound.
const INITIAL_CAP: u64 = 8 * 1024 * 1024;
/// At most this many day files are read on first poll.
const INITIAL_FILES: usize = 3;
/// Bytes read per `read` call, so one poll never holds an unbounded buffer.
const CHUNK: u64 = 1024 * 1024;
/// Bytes remembered before the read offset to notice an in-place rewrite.
const ANCHOR: usize = 64;

/// One entry per id (the last row wins: it completes the earlier one), oldest start first.
/// File order is not enough: the hook writes a row when its command ends, so a nested
/// `bash` comes after everything that was run inside it.
pub fn settle(entries: Vec<Entry>) -> Vec<Entry> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Entry> = Vec::with_capacity(entries.len());
    for e in entries {
        if let Some(&i) = at.get(&e.id) {
            out[i] = e;
        } else {
            at.insert(e.id.clone(), out.len());
            out.push(e);
        }
    }
    out.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    out
}

/// Offset-tracking tail reader for one file.
///
/// Safe against a concurrent `O_APPEND` writer because only bytes up to the
/// last `\n` are parsed; a trailing partial line stays buffered until the
/// writer finishes it. Truncation, inode replacement and in-place rewrites
/// (the bytes just before the offset changed) restart from zero.
pub struct Tailer {
    path: PathBuf,
    offset: u64,
    ino: Option<u64>,
    partial: Vec<u8>,
    /// Drop bytes up to the next newline: the read started mid-file, or the
    /// current line exceeded [`MAX_LINE`].
    skipping: bool,
    cap: u64,
    /// Last bytes consumed, compared with the file before each read.
    anchor: Vec<u8>,
    pub stats: Stats,
    /// The initial read skipped older bytes of this file.
    pub history_cut: bool,
}

impl Tailer {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self::with_cap(path, INITIAL_CAP)
    }

    fn with_cap(path: impl Into<PathBuf>, cap: u64) -> Self {
        Tailer {
            path: path.into(),
            offset: 0,
            ino: None,
            partial: Vec::new(),
            skipping: false,
            cap,
            anchor: Vec::new(),
            stats: Stats::default(),
            history_cut: false,
        }
    }

    fn reset(&mut self) {
        self.offset = 0;
        self.partial.clear();
        self.anchor.clear();
        self.skipping = false;
        // The file is read again from the start; keeping these would count its bad lines twice.
        self.stats = Stats::default();
    }

    /// Read everything appended since the last call. A missing file is not an
    /// error (the ledger may not exist yet); it yields nothing.
    pub fn poll(&mut self) -> io::Result<Vec<Entry>> {
        let meta = match fs::metadata(&self.path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.reset();
                self.ino = None;
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        };
        let ino = ino_of(&meta);
        let len = meta.len();
        let fresh = self.ino.is_none();
        if (self.ino.is_some() && self.ino != ino) || len < self.offset {
            self.reset();
        }
        self.ino = ino;
        let mut f = File::open(&self.path)?;
        if self.offset > 0 && !self.anchor.is_empty() && !self.anchor_intact(&mut f)? {
            self.reset();
        }
        if (fresh || self.offset == 0) && len > self.cap {
            // One byte early, so a cut exactly between two lines keeps the second.
            self.offset = len - self.cap - 1;
            self.skipping = true;
            self.history_cut = true;
        }
        // The initial budget is shared between files; a later re-read is not.
        self.cap = self.cap.max(INITIAL_CAP);
        let mut out = Vec::new();
        f.seek(SeekFrom::Start(self.offset))?;
        loop {
            let mut chunk = Vec::new();
            let n = (&mut f).take(CHUNK).read_to_end(&mut chunk)?;
            if n == 0 {
                break;
            }
            self.offset += n as u64;
            self.anchor
                .extend_from_slice(&chunk[chunk.len().saturating_sub(ANCHOR)..]);
            let excess = self.anchor.len().saturating_sub(ANCHOR);
            self.anchor.drain(..excess);
            self.partial.extend_from_slice(&chunk);
            out.extend(self.drain_lines());
            if (n as u64) < CHUNK {
                break;
            }
        }
        Ok(out)
    }

    /// The bytes just before the read offset are still what we consumed.
    fn anchor_intact(&self, f: &mut File) -> io::Result<bool> {
        let n = self.anchor.len() as u64;
        f.seek(SeekFrom::Start(self.offset - n))?;
        let mut now = vec![0u8; self.anchor.len()];
        Ok(f.read_exact(&mut now).is_ok() && now == self.anchor)
    }

    fn drain_lines(&mut self) -> Vec<Entry> {
        if self.skipping {
            match self.partial.iter().position(|&b| b == b'\n') {
                Some(i) => {
                    self.partial.drain(..=i);
                    self.skipping = false;
                }
                None => {
                    self.partial.clear();
                    return Vec::new();
                }
            }
        }
        let mut out = Vec::new();
        if let Some(last) = self.partial.iter().rposition(|&b| b == b'\n') {
            let complete: Vec<u8> = self.partial.drain(..=last).collect();
            for l in complete.split(|&b| b == b'\n') {
                if let Some(e) = self.parse_bytes(l) {
                    out.push(e);
                }
            }
        }
        if self.partial.len() > MAX_LINE {
            // No newline in sight and already too long: discard to the next one.
            self.partial.clear();
            self.skipping = true;
            self.stats.oversize += 1;
        }
        out
    }

    /// Parse one complete line, counting what is dropped. A line that is
    /// garbage only because a crashed writer left an unterminated fragment in
    /// front of it is recovered from the first embedded `{"` that parses.
    fn parse_bytes(&mut self, l: &[u8]) -> Option<Entry> {
        if l.len() > MAX_LINE {
            self.stats.oversize += 1;
            return None;
        }
        let text = String::from_utf8_lossy(l);
        if text.trim().is_empty() {
            return None;
        }
        let mut parsed = parse_line_ex(&text);
        if parsed == Parsed::Bad {
            self.stats.bad += 1; // the fragment itself is lost
            parsed = text
                .match_indices("{\"")
                .skip_while(|(i, _)| *i == 0)
                .map(|(i, _)| parse_line_ex(&text[i..]))
                .find(|p| *p != Parsed::Bad)
                .unwrap_or(Parsed::Junk);
        }
        match parsed {
            Parsed::Entry(e) => Some(*e),
            Parsed::Unsupported => {
                self.stats.unsupported += 1;
                None
            }
            Parsed::Junk | Parsed::Bad => None,
        }
    }
}

/// An older day file as it was at startup. It is not read unless it changes.
struct Deferred {
    len: u64,
    ino: Option<u64>,
    modified: Option<SystemTime>,
}

impl Deferred {
    fn of(m: &fs::Metadata) -> Self {
        Deferred {
            len: m.len(),
            ino: ino_of(m),
            modified: m.modified().ok(),
        }
    }

    /// A tailer for the file once it has changed: from the old end when it only
    /// grew, else (truncated, replaced or rewritten) from the start.
    fn promote(&self, p: &Path) -> Option<Tailer> {
        let now = Self::of(&fs::metadata(p).ok()?);
        if now.len == self.len && now.ino == self.ino && now.modified == self.modified {
            return None;
        }
        let mut t = Tailer::new(p);
        if now.ino == self.ino && now.len > self.len {
            // Back to the last line start, so a row half written at startup is kept.
            t.ino = now.ino;
            t.offset = line_start(p, self.len).unwrap_or(self.len);
        }
        Some(t)
    }
}

/// The start of the line containing byte `end`, looking back at most [`MAX_LINE`].
fn line_start(p: &Path, end: u64) -> io::Result<u64> {
    let from = end.saturating_sub(MAX_LINE as u64);
    let mut f = File::open(p)?;
    f.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::new();
    f.take(end - from).read_to_end(&mut buf)?;
    Ok(buf
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(end, |i| from + i as u64 + 1))
}

/// Reads a ledger: either one JSONL file, or a directory of daily files
/// (`<dir>/commands/YYYY-MM-DD.jsonl`, or `<dir>/*.jsonl`). In directory mode
/// the newest few files are all tailed. The hook names a file by each shell's
/// own local date, so around midnight, or with shells in different time zones,
/// rows keep arriving in a file that is not the newest.
pub struct Ledger {
    root: PathBuf,
    /// Files being tailed, oldest first.
    tails: Vec<Tailer>,
    /// Every file noticed so far; one that is not here is new.
    seen: HashSet<PathBuf>,
    /// Older files left out of the initial window, until they change.
    deferred: HashMap<PathBuf, Deferred>,
    retired: Stats,
    older_not_loaded: bool,
    unreadable: usize,
    max_files: usize,
    init_cap: u64,
}

impl Ledger {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_limits(root, INITIAL_FILES, INITIAL_CAP)
    }

    fn with_limits(root: impl Into<PathBuf>, max_files: usize, init_cap: u64) -> Self {
        Ledger {
            root: root.into(),
            tails: Vec::new(),
            seen: HashSet::new(),
            deferred: HashMap::new(),
            retired: Stats::default(),
            older_not_loaded: false,
            unreadable: 0,
            max_files,
            init_cap,
        }
    }

    fn is_single_file(&self) -> bool {
        self.root.is_file() || self.root.extension().is_some_and(|e| e == "jsonl")
    }

    /// Where to point a file watcher.
    pub fn watch_root(&self) -> PathBuf {
        if self.is_single_file() {
            self.root
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| ".".into())
        } else {
            self.root.clone()
        }
    }

    /// Whether the watcher should descend below `watch_root`. A ledger
    /// directory holds only its day files; a single file's parent is an
    /// arbitrary directory that may be huge.
    pub fn watch_recursive(&self) -> bool {
        !self.is_single_file()
    }

    /// Ledger files, oldest first (day files sort by name).
    fn files(&self) -> io::Result<Vec<PathBuf>> {
        if self.is_single_file() {
            return Ok(vec![self.root.clone()]);
        }
        let sub = self.root.join("commands");
        let dir = if sub.is_dir() { sub } else { self.root.clone() };
        let listing = match fs::read_dir(dir) {
            Ok(listing) => listing,
            // Not created yet. Anything else (permissions) must not look like an empty ledger.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut files: Vec<PathBuf> = listing
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "jsonl") && p.is_file())
            .collect();
        files.sort();
        Ok(files)
    }

    pub fn stats(&self) -> Stats {
        let mut s = self.retired;
        for t in &self.tails {
            s.add(t.stats);
        }
        s
    }

    /// Entries from before the initial window (older day files, or the head of
    /// a large file) were not loaded.
    pub fn older_not_loaded(&self) -> bool {
        self.older_not_loaded
    }

    /// Files that failed to read in the last poll while others succeeded.
    pub fn unreadable(&self) -> usize {
        self.unreadable
    }

    /// Everything appended since the last call, in time order when it came from
    /// more than one file. A file that cannot be read does not hold back the
    /// others: this fails only when no file could be read.
    pub fn poll(&mut self) -> io::Result<Vec<Entry>> {
        let files = match self.files() {
            Ok(files) => files,
            Err(e) if self.tails.is_empty() => return Err(e),
            // The files already being tailed may still be readable.
            Err(_) => Vec::new(),
        };
        if self.seen.is_empty() {
            let mut budget = self.init_cap;
            let mut tailed = Vec::new();
            for p in files.iter().rev().take(self.max_files) {
                // With no budget left a file is still tailed, from its end.
                self.tails.push(Tailer::with_cap(p, budget));
                tailed.push(p.clone());
                // A file that cannot be opened will not use any of the budget.
                let size = File::open(p)
                    .and_then(|f| f.metadata())
                    .map_or(0, |m| m.len());
                budget = budget.saturating_sub(size);
            }
            self.tails.reverse();
            self.older_not_loaded = self.tails.len() < files.len();
            for p in files.iter().filter(|p| !tailed.contains(p)) {
                if let Ok(m) = fs::metadata(p) {
                    self.deferred.insert(p.clone(), Deferred::of(&m));
                    self.seen.insert(p.clone());
                }
            }
            self.seen.extend(tailed);
        } else {
            // Every file, not just the newest few: a file created late with an
            // older date (a shell in another time zone) is not among them.
            // Once tailed, a file stays tailed: rows keep arriving in it.
            for p in &files {
                if !self.seen.contains(p) {
                    self.tails.push(Tailer::new(p));
                } else if let Some(t) = self.deferred.get(p).and_then(|d| d.promote(p)) {
                    self.deferred.remove(p);
                    self.tails.push(t);
                }
            }
            self.tails.sort_by(|a, b| a.path.cmp(&b.path));
            self.seen.extend(files);
        }
        let mut out = Vec::new();
        let (mut sources, mut failed, mut error) = (0, 0, None);
        for t in &mut self.tails {
            match t.poll() {
                Ok(new) => {
                    sources += usize::from(!new.is_empty());
                    out.extend(new);
                    self.older_not_loaded |= t.history_cut;
                }
                Err(e) => {
                    failed += 1;
                    error = Some(e);
                }
            }
        }
        if sources > 1 {
            out.sort_by(|a, b| a.ts.total_cmp(&b.ts));
        }
        if let Some(e) = error
            && failed == self.tails.len()
        {
            self.unreadable = 0;
            return Err(e);
        }
        self.unreadable = failed;
        Ok(out)
    }
}

#[cfg(unix)]
fn ino_of(m: &fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(m.ino())
}

#[cfg(not(unix))]
fn ino_of(_: &fs::Metadata) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn line(cmd: &str, block: &str, ts: f64) -> String {
        format!(r#"{{"ts":{ts},"cmd":"{cmd}","rex_block":"{block}"}}"#)
    }

    #[test]
    fn parses_hook_sample_without_new_fields() {
        let l = r#"{"ts":1795498220.015577,"end":1795498220.01566,"exit":0,"cwd":"/a","cmd":"echo hello","host":"h","pid":1,"ppid":2,"rex_block":"block:1","rex_session":"session:1"}"#;
        let e = parse_line(l).unwrap();
        assert_eq!(e.cmd, "echo hello");
        assert_eq!(e.actor, Actor::Unknown);
        assert!(e.snippet.is_none());
        assert_eq!(e.id, "block:1@1795498220.015577");
        assert!(e.duration().unwrap() < 0.001);
    }

    #[test]
    fn parses_full_v1_entry() {
        let l = r#"{"id":"x1","ts":1.0,"end":3.5,"exit":2,"cmd":"make","rex_block":"b","actor":"agent","snippet":"err","snippet_truncated":true}"#;
        let e = parse_line(l).unwrap();
        assert_eq!(e.id, "x1");
        assert_eq!(e.actor, Actor::Agent);
        assert!(e.failed());
        assert_eq!(e.duration(), Some(2.5));
        assert!(e.snippet_truncated);
    }

    #[test]
    fn snippet_is_sanitised_for_drawing() {
        let l = r#"{"ts":1,"cmd":"x","rex_block":"b","snippet":"\u001b[31mred\u001b[0m\r\na\tb"}"#;
        assert_eq!(parse_line(l).unwrap().snippet.unwrap(), "red\na    b");
    }

    #[test]
    fn snippet_hides_no_invisible_or_bidirectional_characters() {
        let l = r#"{"ts":1,"cmd":"x","rex_block":"b","snippet":"ok a\u202eb\u200bc \ud83d\udc68\u200d\ud83d\udcbb"}"#;
        let s = parse_line(l).unwrap().snippet.unwrap();
        assert!(
            !s.chars().any(is_invisible),
            "invisible text reached the screen: {s:?}"
        );
        assert!(s.contains('\u{200d}'), "joiners are kept for emoji: {s:?}");
    }

    #[test]
    fn characters_that_draw_as_nothing_are_unsafe() {
        // Hangul fillers, a grapheme joiner, line separators, a variation selector that
        // can carry hidden data, and an unassigned character of the tag block.
        for c in "\u{3164}\u{ffa0}\u{115f}\u{1160}\u{34f}\u{2028}\u{2029}\u{17b4}\u{e0100}\u{e01ef}\u{e0fff}".chars()
        {
            assert!(is_unsafe_char(c), "U+{:04X}", c as u32);
        }
        // Emoji presentation, joiners and ordinary Hangul stay usable.
        for c in "\u{fe0f}\u{200d}\u{200c}\u{d55c}\u{1100}".chars() {
            assert!(!is_unsafe_char(c), "U+{:04X}", c as u32);
        }
    }

    #[test]
    fn skips_junk_and_bad_lines() {
        assert!(parse_line("not json").is_none());
        assert!(
            parse_line(r#"{"ts":1,"cmd":"x"}"#).is_none(),
            "no rex_block"
        );
        assert!(parse_line(&line("PROMPT_COMMAND=__rl_precmd", "b", 1.0)).is_none());
        assert!(parse_line(&line("  ", "b", 1.0)).is_none());
    }

    #[test]
    fn fixture_parses_with_expected_skips() {
        let text = include_str!("../fixtures/ledger.jsonl");
        let entries: Vec<_> = text.lines().filter_map(parse_line).collect();
        assert_eq!(entries.len(), 8, "10 lines, 1 junk, 1 malformed");
        assert!(entries.iter().any(|e| e.actor == Actor::Agent));
        assert!(entries.iter().any(|e| e.failed()));
    }

    #[test]
    fn tail_buffers_partial_line_until_newline() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        let mut t = Tailer::new(&p);
        assert!(t.poll().unwrap().is_empty(), "missing file is fine");
        let full = line("one", "b", 1.0);
        let (a, b) = full.split_at(10);
        let mut f = File::create(&p).unwrap();
        f.write_all(a.as_bytes()).unwrap();
        assert!(t.poll().unwrap().is_empty());
        f.write_all(b.as_bytes()).unwrap();
        assert!(t.poll().unwrap().is_empty(), "still no newline");
        f.write_all(b"\n").unwrap();
        let got = t.poll().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].cmd, "one");
        assert!(t.poll().unwrap().is_empty(), "no re-read");
    }

    #[test]
    fn tail_survives_bad_line_in_the_middle() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        fs::write(
            &p,
            format!(
                "{}\n{{garbage\n{}\n",
                line("a", "b", 1.0),
                line("c", "b", 2.0)
            ),
        )
        .unwrap();
        let got = Tailer::new(&p).poll().unwrap();
        assert_eq!(
            got.iter().map(|e| e.cmd.as_str()).collect::<Vec<_>>(),
            ["a", "c"]
        );
    }

    #[test]
    fn tail_resets_on_truncation_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        fs::write(
            &p,
            format!("{}\n{}\n", line("a", "b", 1.0), line("b", "b", 2.0)),
        )
        .unwrap();
        let mut t = Tailer::new(&p);
        assert_eq!(t.poll().unwrap().len(), 2);
        // truncate in place to something shorter
        fs::write(&p, format!("{}\n", line("z", "b", 3.0))).unwrap();
        let got = t.poll().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].cmd, "z");
        // replace the file (new inode) with longer content
        let q = dir.path().join("new.jsonl");
        fs::write(
            &q,
            format!(
                "{}\n{}\n{}\n",
                line("p", "b", 4.0),
                line("q", "b", 5.0),
                line("r", "b", 6.0)
            ),
        )
        .unwrap();
        fs::rename(&q, &p).unwrap();
        assert_eq!(t.poll().unwrap().len(), 3);
    }

    #[test]
    fn a_cut_between_two_lines_keeps_the_second() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        let row = |i: u32| format!("{}\n", line(&format!("c{i}"), "b", f64::from(i)));
        fs::write(&p, (0..10).map(row).collect::<String>()).unwrap();
        let cap = row(0).len() as u64 * 4;
        assert_eq!(Tailer::with_cap(&p, cap).poll().unwrap().len(), 4);
        assert_eq!(Tailer::with_cap(&p, cap - 1).poll().unwrap().len(), 3);
    }

    #[test]
    fn a_reread_does_not_count_the_same_bad_line_twice() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        let text = format!("garbage\n{}\n", line("a", "b", 1.0));
        fs::write(&p, &text).unwrap();
        let mut l = Ledger::new(&p);
        l.poll().unwrap();
        for _ in 0..2 {
            let q = dir.path().join("new");
            fs::write(&q, &text).unwrap();
            fs::rename(&q, &p).unwrap();
            assert_eq!(l.poll().unwrap().len(), 1);
            assert_eq!(l.stats().total(), 1);
        }
    }

    #[test]
    fn older_day_files_load_only_what_is_written_after_startup() {
        let dir = tempfile::tempdir().unwrap();
        let day = |n: u32| dir.path().join(format!("{n}.jsonl"));
        let row = |cmd: &str| format!("{}\n", line(cmd, "b", 1.0));
        for n in 1..=4 {
            fs::write(day(n), row(&format!("day{n}"))).unwrap();
        }
        // A row half written at startup.
        let half = row("half");
        let append = |p: &Path, text: &str| {
            let mut f = File::options().append(true).open(p).unwrap();
            f.write_all(text.as_bytes()).unwrap();
        };
        append(&day(1), &half[..5]);
        let mut l = Ledger::with_limits(dir.path(), 2, INITIAL_CAP);
        let cmds = |v: Vec<Entry>| v.into_iter().map(|e| e.cmd).collect::<Vec<_>>();
        assert_eq!(cmds(l.poll().unwrap()), ["day3", "day4"]);
        assert!(l.poll().unwrap().is_empty(), "older files stay unread");
        assert!(l.older_not_loaded());

        append(&day(1), &half[5..]);
        assert_eq!(cmds(l.poll().unwrap()), ["half"]);

        // Rewritten shorter: read again from the start.
        fs::write(day(2), row("x")).unwrap();
        assert_eq!(cmds(l.poll().unwrap()), ["x"]);

        // Created late with an older date.
        fs::write(day(0), row("late")).unwrap();
        assert_eq!(cmds(l.poll().unwrap()), ["late"]);
    }

    #[test]
    fn an_older_file_past_the_budget_is_still_tailed() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("1.jsonl"), dir.path().join("2.jsonl"));
        fs::write(&old, format!("{}\n", line("old", "b", 1.0))).unwrap();
        fs::write(&new, format!("{}\n", line("new", "b", 2.0)).repeat(20)).unwrap();
        let mut l = Ledger::with_limits(dir.path(), 3, 200);
        assert!(l.poll().unwrap().iter().all(|e| e.cmd == "new"));
        assert!(l.older_not_loaded());
        let mut f = File::options().append(true).open(&old).unwrap();
        writeln!(f, "{}", line("late", "b", 3.0)).unwrap();
        let got = l.poll().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].cmd, "late");
    }

    #[test]
    fn tail_caps_initial_read_and_drops_the_cut_line() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        let mut text = String::new();
        for i in 0..100 {
            text.push_str(&line(&format!("c{i}"), "b", i as f64));
            text.push('\n');
        }
        fs::write(&p, &text).unwrap();
        let got = Tailer::with_cap(&p, 500).poll().unwrap();
        assert!(!got.is_empty() && got.len() < 100);
        assert_eq!(got.last().unwrap().cmd, "c99");
        // every returned entry is intact (the cut first line was dropped)
        assert!(got.iter().all(|e| e.cmd.starts_with('c')));
    }

    #[test]
    fn tail_reads_appends_from_a_concurrent_writer_intact() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        let wp = p.clone();
        let writer = std::thread::spawn(move || {
            let mut f = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(wp)
                .unwrap();
            for i in 0..2000 {
                let l = format!("{}\n", line(&format!("cmd{i}"), "b", i as f64));
                // alternate whole-line and split writes
                if i % 7 == 0 {
                    let (a, b) = l.split_at(l.len() / 2);
                    f.write_all(a.as_bytes()).unwrap();
                    f.write_all(b.as_bytes()).unwrap();
                } else {
                    f.write_all(l.as_bytes()).unwrap();
                }
            }
        });
        let mut t = Tailer::new(&p);
        let mut seen = Vec::new();
        while !writer.is_finished() {
            seen.extend(t.poll().unwrap());
        }
        writer.join().unwrap();
        seen.extend(t.poll().unwrap());
        assert_eq!(seen.len(), 2000);
        assert!(
            seen.iter()
                .enumerate()
                .all(|(i, e)| e.cmd == format!("cmd{i}"))
        );
    }

    // ---- rex-ledger hook shape, versions, leniency ----

    const HOOK_LINE: &str = r#"{"v":1,"kind":"command","id":"h.1.1795499556428","ts":1795499556428,"dur_ms":1500,"exit":1,"cmd":"false","trunc":false,"cwd":"/w","host":"h","user":"u","shell":"bash","pid":1,"tty":null,"session":"session:01","block":"block:01-origin","actor":"agent","actor_src":"env:X"}"#;

    #[test]
    fn parses_the_rex_ledger_hook_shape() {
        let e = parse_line(HOOK_LINE).unwrap();
        assert_eq!(e.block, "block:01-origin");
        assert_eq!(e.session.as_deref(), Some("session:01"));
        assert_eq!(e.id, "h.1.1795499556428");
        assert!(
            (e.ts - 1795499556.428).abs() < 1e-6,
            "ms converted to seconds"
        );
        assert!((e.duration().unwrap() - 1.5).abs() < 1e-6, "dur_ms mapped");
        assert_eq!(e.actor, Actor::Agent);
        assert!(e.failed());
    }

    #[test]
    fn truncated_hook_command_is_flagged() {
        let e = parse_line(&HOOK_LINE.replace(r#""trunc":false"#, r#""trunc":true"#)).unwrap();
        assert!(e.cmd_truncated);
        assert!(!parse_line(HOOK_LINE).unwrap().cmd_truncated);
    }

    #[test]
    fn hook_fixture_files_yield_entries() {
        for f in [
            include_str!("../fixtures/hook-ledger/commands/2026-11-23.jsonl"),
            include_str!("../fixtures/hook-ledger/commands/2026-11-24.jsonl"),
        ] {
            let es: Vec<_> = f.lines().filter_map(parse_line).collect();
            assert_eq!(es.len(), 3);
            assert!(es.iter().all(|e| e.block == "block:01-origin"));
        }
    }

    #[test]
    fn unknown_version_or_kind_is_unsupported_not_misread() {
        let l = |extra: &str| format!(r#"{{{extra},"ts":1,"cmd":"x","rex_block":"b"}}"#);
        assert_eq!(parse_line_ex(&l(r#""v":2"#)), Parsed::Unsupported);
        assert_eq!(parse_line_ex(&l(r#""v":"1""#)), Parsed::Unsupported);
        assert_eq!(
            parse_line_ex(&l(r#""kind":"session""#)),
            Parsed::Unsupported
        );
        assert!(matches!(
            parse_line_ex(&l(r#""v":1,"kind":"command""#)),
            Parsed::Entry(_)
        ));
    }

    #[test]
    fn mistyped_optional_fields_do_not_drop_the_entry() {
        let l = r#"{"ts":1.5,"cmd":"x","rex_block":"b","exit":"oops","end":"soon","cwd":7,"actor":3,"snippet":false,"id":9,"host":[]}"#;
        let e = parse_line(l).expect("entry survives bad optional fields");
        assert_eq!(e.exit, None);
        assert_eq!(e.end, None);
        assert_eq!(e.cwd, None);
        assert_eq!(e.id, "b@1.500000");
    }

    #[test]
    fn mistyped_required_fields_are_bad() {
        assert_eq!(
            parse_line_ex(r#"{"ts":"1","cmd":"x","rex_block":"b"}"#),
            Parsed::Bad
        );
        assert_eq!(
            parse_line_ex(r#"{"ts":1,"cmd":5,"rex_block":"b"}"#),
            Parsed::Bad
        );
        assert_eq!(
            parse_line_ex(r#"{"ts":1,"cmd":"x","block":null}"#),
            Parsed::Bad
        );
        assert_eq!(parse_line_ex("[1]"), Parsed::Bad);
    }

    #[test]
    fn end_before_start_is_no_duration_not_zero() {
        let e = parse_line(r#"{"ts":1,"end":0,"cmd":"x","rex_block":"b"}"#).unwrap();
        assert_eq!(e.end, None);
        assert_eq!(e.duration(), None);
    }

    #[test]
    fn huge_snippet_is_capped_and_flagged() {
        let l = format!(
            r#"{{"ts":1,"cmd":"x","rex_block":"b","snippet":"{}"}}"#,
            "é".repeat(SNIPPET_MAX)
        );
        let e = parse_line(&l).unwrap();
        assert!(e.snippet.unwrap().len() <= SNIPPET_MAX);
        assert!(e.snippet_truncated);
    }

    // ---- tailer robustness ----

    #[test]
    fn tail_counts_skipped_lines() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        fs::write(
            &p,
            format!(
                "{}\n{{garbage\n{{\"v\":2,\"ts\":1,\"cmd\":\"x\",\"rex_block\":\"b\"}}\n{}\n",
                line("a", "b", 1.0),
                line("c", "b", 2.0)
            ),
        )
        .unwrap();
        let mut t = Tailer::new(&p);
        assert_eq!(t.poll().unwrap().len(), 2);
        assert_eq!(
            t.stats,
            Stats {
                bad: 1,
                unsupported: 1,
                oversize: 0
            }
        );
    }

    #[test]
    fn unterminated_fragment_does_not_swallow_the_next_entry() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        // a crashed writer left half a line; the next writer appended a whole one
        fs::write(
            &p,
            format!(
                "{}\n{{\"ts\":1,\"cmd\":\"cra{}\n",
                line("a", "b", 1.0),
                line("next", "b", 2.0)
            ),
        )
        .unwrap();
        let mut t = Tailer::new(&p);
        let cmds: Vec<_> = t.poll().unwrap().into_iter().map(|e| e.cmd).collect();
        assert_eq!(cmds, ["a", "next"]);
        assert_eq!(t.stats.bad, 1, "the fragment itself is counted as lost");
    }

    #[test]
    fn in_place_rewrite_is_detected_same_size_and_larger() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        fs::write(
            &p,
            format!("{}\n{}\n", line("aaa", "b", 1.0), line("bbb", "b", 2.0)),
        )
        .unwrap();
        let mut t = Tailer::new(&p);
        assert_eq!(t.poll().unwrap().len(), 2);
        // same inode, same size, different bytes
        let mut f = fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.write_all(format!("{}\n{}\n", line("xxx", "b", 1.0), line("yyy", "b", 2.0)).as_bytes())
            .unwrap();
        let got: Vec<_> = t.poll().unwrap().into_iter().map(|e| e.cmd).collect();
        assert_eq!(got, ["xxx", "yyy"]);
        // same inode, larger
        f.set_len(0).unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        let big = format!(
            "{}\n{}\n{}\n{}\n",
            line("p1", "b", 1.0),
            line("p2", "b", 2.0),
            line("p3", "b", 3.0),
            line("p4", "b", 4.0)
        );
        f.write_all(big.as_bytes()).unwrap();
        let got: Vec<_> = t.poll().unwrap().into_iter().map(|e| e.cmd).collect();
        assert_eq!(got, ["p1", "p2", "p3", "p4"]);
    }

    #[test]
    fn oversize_lines_are_dropped_and_do_not_grow_the_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        let mut t = Tailer::new(&p);
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
            .unwrap();
        // a giant line with no newline yet
        f.write_all(&vec![b'x'; MAX_LINE + 10]).unwrap();
        assert!(t.poll().unwrap().is_empty());
        assert!(t.partial.is_empty(), "buffer was discarded");
        assert_eq!(t.stats.oversize, 1);
        // the rest of that line, then a good one: only the good one parses
        f.write_all(format!("tail\n{}\n", line("ok", "b", 1.0)).as_bytes())
            .unwrap();
        let got = t.poll().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].cmd, "ok");
        assert_eq!(t.stats.oversize, 1);
    }

    // ---- directory of daily files ----

    fn day_dir() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("commands");
        fs::create_dir(&c).unwrap();
        (dir, c)
    }

    #[test]
    fn directory_reads_hook_fixture_and_follows_rollover() {
        let (dir, c) = day_dir();
        fs::write(
            c.join("2026-11-23.jsonl"),
            include_str!("../fixtures/hook-ledger/commands/2026-11-23.jsonl"),
        )
        .unwrap();
        fs::write(
            c.join("2026-11-24.jsonl"),
            include_str!("../fixtures/hook-ledger/commands/2026-11-24.jsonl"),
        )
        .unwrap();
        let mut l = Ledger::new(dir.path());
        assert_eq!(l.poll().unwrap().len(), 6, "last day files are all read");
        assert!(l.poll().unwrap().is_empty());
        // append to today, then midnight: a new file appears
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(c.join("2026-11-24.jsonl"))
            .unwrap();
        writeln!(f, "{}", line("late", "block:01-origin", 1.0)).unwrap();
        fs::write(
            c.join("2026-11-25.jsonl"),
            format!("{}\n", line("after-midnight", "block:01-origin", 2.0)),
        )
        .unwrap();
        let cmds: Vec<_> = l.poll().unwrap().into_iter().map(|e| e.cmd).collect();
        assert_eq!(
            cmds,
            ["late", "after-midnight"],
            "nothing lost across rollover"
        );
        // and the new file keeps being tailed
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(c.join("2026-11-25.jsonl"))
            .unwrap();
        writeln!(f, "{}", line("next-day", "block:01-origin", 3.0)).unwrap();
        assert_eq!(l.poll().unwrap()[0].cmd, "next-day");
    }

    #[test]
    fn directory_skips_a_day_and_waits_for_a_missing_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rex-ledger");
        let mut l = Ledger::new(&root);
        assert!(l.poll().unwrap().is_empty(), "no directory yet is fine");
        let c = root.join("commands");
        fs::create_dir_all(&c).unwrap();
        fs::write(
            c.join("2026-11-24.jsonl"),
            format!("{}\n", line("one", "b", 1.0)),
        )
        .unwrap();
        assert_eq!(l.poll().unwrap().len(), 1);
        fs::write(
            c.join("2026-11-25.jsonl"),
            format!("{}\n", line("two", "b", 2.0)),
        )
        .unwrap();
        fs::write(
            c.join("2026-11-26.jsonl"),
            format!("{}\n", line("three", "b", 3.0)),
        )
        .unwrap();
        let cmds: Vec<_> = l.poll().unwrap().into_iter().map(|e| e.cmd).collect();
        assert_eq!(cmds, ["two", "three"]);
    }

    #[test]
    fn a_file_created_late_with_an_older_date_is_still_tailed() {
        // A shell in another time zone opens yesterday's file after today's
        // three newest files already exist. It is not among the newest three,
        // so a poll that only looks at the newest few would never tail it.
        let dir = tempfile::tempdir().unwrap();
        for day in ["2026-12-22", "2026-12-23", "2026-12-24"] {
            fs::write(
                dir.path().join(format!("{day}.jsonl")),
                format!("{}\n", line("seed", "b", 1.0)),
            )
            .unwrap();
        }
        let mut l = Ledger::new(dir.path());
        assert_eq!(l.poll().unwrap().len(), 3);
        fs::write(
            dir.path().join("2026-12-21.jsonl"),
            format!("{}\n", line("late", "b", 2.0)),
        )
        .unwrap();
        let got: Vec<_> = l.poll().unwrap().into_iter().map(|e| e.cmd).collect();
        assert_eq!(got, ["late"], "older file created after the newest three");
        // And it keeps being tailed, not just read once.
        let mut f = File::options()
            .append(true)
            .open(dir.path().join("2026-12-21.jsonl"))
            .unwrap();
        writeln!(f, "{}", line("later", "b", 3.0)).unwrap();
        assert_eq!(l.poll().unwrap()[0].cmd, "later");
    }

    #[test]
    fn an_older_file_beyond_the_initial_window_is_tailed_once_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        for day in ["2026-12-21", "2026-12-22", "2026-12-23", "2026-12-24"] {
            fs::write(
                dir.path().join(format!("{day}.jsonl")),
                format!("{}\n", line("seed", "b", 1.0)),
            )
            .unwrap();
        }
        let mut l = Ledger::new(dir.path());
        assert_eq!(
            l.poll().unwrap().len(),
            3,
            "only the newest three load first"
        );
        assert!(l.older_not_loaded());
        let mut f = File::options()
            .append(true)
            .open(dir.path().join("2026-12-21.jsonl"))
            .unwrap();
        writeln!(f, "{}", line("late", "b", 2.0)).unwrap();
        let got: Vec<_> = l.poll().unwrap().into_iter().map(|e| e.cmd).collect();
        // Only the append: its history stays outside the window.
        assert_eq!(
            got,
            ["late"],
            "the fourth file is tailed, not ignored forever"
        );
    }

    #[test]
    fn directory_initial_window_is_bounded_and_flagged() {
        let (dir, c) = day_dir();
        for d in 1..=5 {
            fs::write(
                c.join(format!("2026-11-0{d}.jsonl")),
                format!("{}\n", line(&format!("d{d}"), "b", d as f64)),
            )
            .unwrap();
        }
        let mut l = Ledger::with_limits(dir.path(), 2, 1 << 20);
        let cmds: Vec<_> = l.poll().unwrap().into_iter().map(|e| e.cmd).collect();
        assert_eq!(cmds, ["d4", "d5"]);
        assert!(l.older_not_loaded());
    }

    #[test]
    fn single_file_mode_still_works_and_reports_cut_history() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        let text: String = (0..100)
            .map(|i| format!("{}\n", line(&format!("c{i}"), "b", i as f64)))
            .collect();
        fs::write(&p, text).unwrap();
        let mut l = Ledger::with_limits(&p, 3, 500);
        let got = l.poll().unwrap();
        assert!(!got.is_empty() && got.len() < 100);
        assert!(l.older_not_loaded());
    }

    #[test]
    fn fifty_thousand_entries_parse_quickly() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("l.jsonl");
        let text: String = (0..50_000)
            .map(|i| format!("{}\n", line(&format!("c{i}"), "b", i as f64)))
            .collect();
        fs::write(&p, text).unwrap();
        let t0 = std::time::Instant::now();
        assert_eq!(Tailer::new(&p).poll().unwrap().len(), 50_000);
        assert!(t0.elapsed().as_secs() < 10, "took {:?}", t0.elapsed());
    }

    #[test]
    fn default_path_prefers_env_then_xdg_then_local_share() {
        use std::ffi::OsStr;
        assert_eq!(
            default_path_with(
                Some(OsStr::new("/custom/ledger")),
                Some(OsStr::new("/xdg")),
                Some(OsStr::new("/home/u")),
            ),
            PathBuf::from("/custom/ledger")
        );
        assert_eq!(
            default_path_with(None, Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u"))),
            PathBuf::from("/xdg/rex-ledger")
        );
        #[cfg(unix)]
        assert_eq!(
            default_path_with(None, None, Some(OsStr::new("/home/u"))),
            PathBuf::from("/home/u/.local/share/rex-ledger")
        );
    }

    #[test]
    fn watch_root_for_bare_filename_uses_dot_not_empty() {
        let l = Ledger::new("ledger.jsonl");
        assert_eq!(l.watch_root(), PathBuf::from("."));
    }

    #[test]
    fn only_a_ledger_directory_is_watched_recursively() {
        // A single file is watched through its parent, which can be $HOME.
        assert!(!Ledger::new("ledger.jsonl").watch_recursive());
        assert!(!Ledger::new("/home/u/ledger.jsonl").watch_recursive());
        let dir = tempfile::tempdir().unwrap();
        assert!(Ledger::new(dir.path()).watch_recursive());
    }

    #[test]
    fn empty_and_corrupted_ledger_files_in_spaced_quoted_dir_do_not_error() {
        let dir = tempfile::tempdir().unwrap();
        let weird = dir.path().join("dir with 'spaces' & \"quotes\"/commands");
        fs::create_dir_all(&weird).unwrap();
        fs::write(weird.join("2026-12-09.jsonl"), "").unwrap();
        fs::write(
            weird.join("2026-12-10.jsonl"),
            b"not json\n\xff\xfe\xfd\n{\"v\":99,\"ts\":1,\"cmd\":\"x\",\"rex_block\":\"b\"}\n{\"ts\":2,\"cmd\":\"echo 'ok'\",\"rex_block\":\"b\"}\n",
        )
        .unwrap();
        let mut l = Ledger::new(weird.parent().unwrap());
        let entries = l.poll().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].cmd, "echo 'ok'");
        assert!(l.stats().total() >= 2);
    }

    #[test]
    fn empty_ids_count_as_missing() {
        let l = r#"{"ts":1,"cmd":"x","rex_block":"","block":"b","rex_session":""}"#;
        let e = parse_line(l).unwrap();
        assert_eq!((e.block.as_str(), e.session), ("b", None));
    }

    #[test]
    fn rows_still_arrive_in_a_file_that_is_no_longer_the_newest() {
        let dir = tempfile::tempdir().unwrap();
        let write = |day: &str, l: String| {
            let mut f = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.path().join(day))
                .unwrap();
            writeln!(f, "{l}").unwrap();
        };
        write("2026-12-24.jsonl", line("first", "b", 1.0));
        let mut l = Ledger::new(dir.path());
        assert_eq!(l.poll().unwrap().len(), 1);
        // A shell in another time zone opens tomorrow's file; this one keeps writing today's.
        write("2026-12-25.jsonl", line("utc", "b", 3.0));
        write("2026-12-24.jsonl", line("local", "b", 2.0));
        let cmds = |es: Vec<Entry>| es.into_iter().map(|e| e.cmd).collect::<Vec<_>>();
        assert_eq!(cmds(l.poll().unwrap()), ["local", "utc"], "in time order");
        write("2026-12-24.jsonl", line("late", "b", 4.0));
        assert_eq!(cmds(l.poll().unwrap()), ["late"]);
        // Yesterday's file can also be created after today's.
        write("2026-12-23.jsonl", line("behind", "b", 5.0));
        assert_eq!(cmds(l.poll().unwrap()), ["behind"]);
        assert!(l.poll().unwrap().is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn an_unreadable_day_file_does_not_hide_the_others() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (
            dir.path().join("2026-12-23.jsonl"),
            dir.path().join("2026-12-24.jsonl"),
        );
        fs::write(&a, line("old", "b", 1.0) + "\n").unwrap();
        fs::write(&b, line("new", "b", 2.0) + "\n").unwrap();
        let mode = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        mode(&b, 0o000);
        if File::open(&b).is_ok() {
            return; // running as root: nothing is unreadable
        }
        let mut l = Ledger::new(dir.path());
        assert_eq!(l.poll().unwrap().len(), 1);
        assert_eq!(l.unreadable(), 1);
        mode(&b, 0o644);
        assert_eq!(l.poll().unwrap()[0].cmd, "new");
        assert_eq!(l.unreadable(), 0);
        mode(&a, 0o000);
        mode(&b, 0o000);
        assert!(l.poll().is_err(), "nothing readable is an error");
    }
}
