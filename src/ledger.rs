//! Ledger adapter: schema v1 parsing (docs/LEDGER-SCHEMA.md) and a live tailer.
//!
//! The sibling `rex-ledger` schema is not final, so everything the rest of the
//! program knows about ledger lines goes through [`parse_line`]. Changing the
//! on-disk format means changing only this file.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;

use serde::Deserialize;

/// Who ran the command. Only present when the ledger records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Actor {
    Human,
    Agent,
    #[default]
    Unknown,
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

/// Wire shape of schema v1. Unknown fields are ignored on purpose.
#[derive(Deserialize)]
struct Raw {
    ts: f64,
    cmd: String,
    rex_block: String,
    id: Option<String>,
    end: Option<f64>,
    exit: Option<i64>,
    cwd: Option<String>,
    host: Option<String>,
    rex_session: Option<String>,
    actor: Option<String>,
    snippet: Option<String>,
    snippet_truncated: Option<bool>,
}

/// The bash DEBUG-trap hook can record its own plumbing as a command
/// (observed: `PROMPT_COMMAND=__rl_precmd`). Hide those.
fn is_junk(cmd: &str) -> bool {
    let c = cmd.trim();
    c.is_empty() || c.starts_with("PROMPT_COMMAND=") || c.starts_with("__rl_")
}

/// Make captured output safe to draw: strip ANSI sequences, expand tabs and
/// drop remaining control characters (a stray `\r` would corrupt the TUI).
fn sanitize(s: &str) -> String {
    strip_ansi_escapes::strip_str(s.replace('\t', "    "))
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}

/// Parse one JSONL line. `None` means "skip this line" (bad JSON, missing a
/// required field, or junk); never an error, so one bad line cannot stop the tail.
pub fn parse_line(line: &str) -> Option<Entry> {
    let raw: Raw = serde_json::from_str(line.trim()).ok()?;
    if is_junk(&raw.cmd) || raw.rex_block.is_empty() {
        return None;
    }
    let actor = match raw.actor.as_deref() {
        Some("human") => Actor::Human,
        Some("agent") => Actor::Agent,
        _ => Actor::Unknown,
    };
    Some(Entry {
        id: raw
            .id
            .unwrap_or_else(|| format!("{}@{:.6}", raw.rex_block, raw.ts)),
        ts: raw.ts,
        end: raw.end,
        exit: raw
            .exit
            .map(|c| c.clamp(i32::MIN as i64, i32::MAX as i64) as i32),
        cwd: raw.cwd,
        cmd: raw.cmd,
        host: raw.host,
        session: raw.rex_session,
        block: raw.rex_block,
        actor,
        snippet: raw.snippet.map(|s| sanitize(&s)).filter(|s| !s.is_empty()),
        snippet_truncated: raw.snippet_truncated.unwrap_or(false),
    })
}

/// Default ledger path: `$XDG_DATA_HOME/rex-ledger/ledger.jsonl`.
/// The sibling rex-ledger design doc does not exist yet, so this is a guess
/// (see docs/LEDGER-SCHEMA.md); override with `--ledger`.
pub fn default_path() -> PathBuf {
    directories::BaseDirs::new()
        .map(|d| d.data_dir().join("rex-ledger").join("ledger.jsonl"))
        .unwrap_or_else(|| PathBuf::from("ledger.jsonl"))
}

/// Largest slice of an existing file read on first poll. Older history is
/// dropped; a ledger can grow without bound.
const INITIAL_CAP: u64 = 8 * 1024 * 1024;

/// Offset-tracking tail reader.
///
/// Safe against a concurrent `O_APPEND` writer because only bytes up to the
/// last `\n` are parsed; a trailing partial line stays buffered until the
/// writer finishes it. Truncation and inode replacement restart from zero.
pub struct Tailer {
    path: PathBuf,
    offset: u64,
    ino: Option<u64>,
    partial: Vec<u8>,
    /// First read started mid-file: drop bytes up to the first newline.
    skipping: bool,
    cap: u64,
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
        }
    }

    fn reset(&mut self) {
        self.offset = 0;
        self.partial.clear();
        self.skipping = false;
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
        if (fresh || self.offset == 0) && len > self.cap {
            self.offset = len - self.cap;
            self.skipping = true;
        }
        if len == self.offset {
            return Ok(Vec::new());
        }
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::new();
        let n = f.read_to_end(&mut buf)?;
        self.offset += n as u64;
        self.partial.extend_from_slice(&buf);
        Ok(self.drain_lines())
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
        let Some(last) = self.partial.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let complete: Vec<u8> = self.partial.drain(..=last).collect();
        complete
            .split(|&b| b == b'\n')
            .filter_map(|l| parse_line(&String::from_utf8_lossy(l)))
            .collect()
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
}
