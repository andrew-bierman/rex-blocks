//! UI state and key handling. Pure: side effects are returned as [`Effect`]s
//! and executed by `main`, so everything here is unit-testable.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

use crate::ledger::{Actor, Entry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    List,
    Detail,
    Search,
    ConfirmRerun,
}

/// Where the expanded view takes output from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Snippet stored in the ledger entry: authoritative for old commands.
    Snippet,
    /// Live `rex capture` of the origin pane, sliced heuristically.
    Live,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Quit,
    /// Focus the origin pane, keep the sidecar open.
    Jump,
    CopyCommand,
    CopyOutput,
    /// Type this command into the origin pane (already confirmed).
    Rerun(String),
    /// Capture the origin pane for the selected block.
    LoadLive,
    /// The entry `id` was starred (`on`) or unstarred.
    BookmarkToggled {
        id: String,
        on: bool,
    },
}

/// Result of a live capture for one entry.
pub struct Live {
    pub entry_id: String,
    pub lines: Result<Vec<String>, String>,
    /// The command ran more than once (at several prompts, or by the ledger); the last
    /// one was used.
    pub repeated: bool,
    /// How `ui` wrapped `lines`, for the width it did that at. A capture can be
    /// 100,000 lines, too many to wrap again on every frame.
    pub wrapped: Option<Wrapped>,
}

pub struct Wrapped {
    pub width: usize,
    /// One screen row each: the index into `lines`, and the bytes of that line.
    pub rows: Vec<(usize, Range<usize>)>,
}

#[derive(Default)]
pub struct Filters {
    pub failed: bool,
    pub agent: bool,
    pub bookmarked: bool,
}

/// Most entries kept in memory; the oldest are dropped past this.
pub const MAX_ENTRIES: usize = 20_000;

/// A parsed search query. For plain ASCII patterns over an ASCII command and
/// cwd, an O(n) subsequence check is exactly nucleo's fuzzy match and skips its
/// scoring matrix; everything else falls back to `Pattern::score`.
struct Query {
    pattern: Pattern,
    ascii: Option<Vec<AsciiAtom>>,
}

struct AsciiAtom {
    needle: Vec<u8>,
    case_sensitive: bool,
}

impl Query {
    fn new(raw: &str) -> Self {
        let pattern = Pattern::parse(raw, CaseMatching::Smart, Normalization::Smart);
        let ascii = pattern
            .atoms
            .iter()
            .map(|atom| {
                if atom.negative || atom.kind != AtomKind::Fuzzy {
                    return None;
                }
                let Utf32Str::Ascii(bytes) = atom.needle_text() else {
                    return None;
                };
                Some(AsciiAtom {
                    case_sensitive: bytes.iter().any(u8::is_ascii_uppercase),
                    needle: bytes.to_vec(),
                })
            })
            .collect();
        Query { pattern, ascii }
    }

    fn matches(&self, e: &Entry, matcher: &mut Matcher, buf: &mut Vec<char>) -> bool {
        self.matches_text(&e.cmd, e.cwd.as_deref(), matcher, buf)
    }

    fn matches_text(
        &self,
        cmd: &str,
        cwd: Option<&str>,
        matcher: &mut Matcher,
        buf: &mut Vec<char>,
    ) -> bool {
        let cwd = cwd.unwrap_or("");
        if let Some(atoms) = &self.ascii
            && cmd.is_ascii()
            && cwd.is_ascii()
        {
            return atoms.iter().all(|atom| atom.matches(cmd, cwd));
        }
        let hay = format!("{cmd} {cwd}");
        self.pattern
            .score(Utf32Str::new(&hay, buf), matcher)
            .is_some()
    }
}

impl AsciiAtom {
    fn matches(&self, cmd: &str, cwd: &str) -> bool {
        if self.needle.is_empty() {
            return true;
        }
        let mut at = 0;
        for b in cmd.bytes().chain([b' ']).chain(cwd.bytes()) {
            let want = self.needle[at];
            let hit = if self.case_sensitive {
                b == want
            } else {
                b.eq_ignore_ascii_case(&want)
            };
            if hit {
                at += 1;
                if at == self.needle.len() {
                    return true;
                }
            }
        }
        false
    }
}

pub struct App {
    pub entries: Vec<Entry>,
    /// Ids of `entries`, for O(1) dedupe.
    ids: HashSet<String>,
    max_entries: usize,
    /// Entries dropped from the front to stay under the cap.
    pub evicted: usize,
    /// Ledger lines the reader could not use (see `ledger::Stats`).
    pub skipped: u64,
    /// The ledger reader did not load all older history.
    pub older_not_loaded: bool,
    /// `visible()` result, cleared whenever entries, filters, query or stars change.
    vis_cache: Option<Vec<usize>>,
    pub bookmarks: BTreeSet<String>,
    pub filters: Filters,
    pub query: String,
    pub selected: usize,
    /// First row the list drew last time, so moving up does not drag the view along.
    pub list_offset: usize,
    pub mode: Mode,
    pub source: Source,
    pub scroll: usize,
    pub live: Option<Live>,
    pub status: String,
    /// Mode to return to after the re-run confirmation.
    pub confirm_from: Mode,
    /// The command (and its recorded cwd) the confirmation prompt asked about.
    /// Pinned when the prompt opens so a ledger row arriving before the answer
    /// cannot swap in a different, unvetted command.
    pub pending_rerun: Option<(String, Option<String>)>,
    /// The selection (id, and whether it was the newest row) from before a filter
    /// or search matched nothing, so that clearing it goes back there.
    held: Option<(String, bool)>,
    /// Ledger files that could not be read (see `Ledger::unreadable`).
    pub unreadable: usize,
    matcher: Matcher,
}

impl App {
    pub fn new(bookmarks: BTreeSet<String>) -> Self {
        App {
            entries: Vec::new(),
            ids: HashSet::new(),
            max_entries: MAX_ENTRIES,
            evicted: 0,
            skipped: 0,
            older_not_loaded: false,
            vis_cache: None,
            bookmarks,
            filters: Filters::default(),
            query: String::new(),
            selected: 0,
            list_offset: 0,
            mode: Mode::List,
            source: Source::Snippet,
            scroll: 0,
            live: None,
            status: String::new(),
            confirm_from: Mode::List,
            pending_rerun: None,
            held: None,
            unreadable: 0,
            matcher: Matcher::new(Config::DEFAULT),
        }
    }

    /// Indices into `entries` that pass the filters, oldest first.
    pub fn visible(&mut self) -> Vec<usize> {
        if let Some(v) = &self.vis_cache {
            return v.clone();
        }
        let v = self.compute_visible();
        self.vis_cache = Some(v.clone());
        v
    }

    fn compute_visible(&mut self) -> Vec<usize> {
        let query = (!self.query.is_empty()).then(|| Query::new(&self.query));
        let mut buf = Vec::new();
        let mut out = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            if self.filters.failed && !e.failed() {
                continue;
            }
            if self.filters.agent && e.actor != Actor::Agent {
                continue;
            }
            if self.filters.bookmarked && !self.bookmarks.contains(&e.id) {
                continue;
            }
            if let Some(q) = &query
                && !q.matches(e, &mut self.matcher, &mut buf)
            {
                continue;
            }
            out.push(i);
        }
        out
    }

    /// Short header notices about data that is missing or unreadable.
    pub fn notes(&self) -> Vec<String> {
        let mut n = Vec::new();
        if self.skipped > 0 {
            n.push(format!("{} lines skipped", self.skipped));
        }
        if self.unreadable > 0 {
            n.push(format!("{} ledger files unreadable", self.unreadable));
        }
        if self.older_not_loaded || self.evicted > 0 {
            n.push("(older history not loaded)".into());
        }
        n
    }

    pub fn selected_entry(&mut self) -> Option<&Entry> {
        let vis = self.visible();
        vis.get(self.selected).map(|&i| &self.entries[i])
    }

    /// A later entry looks the same in a capture, which is searched for the first
    /// line of a command: the output found there is that entry's, not this one's.
    pub fn selected_ran_again(&mut self) -> bool {
        let vis = self.visible();
        let Some(&at) = vis.get(self.selected) else {
            return false;
        };
        let first = |e: &Entry| e.cmd.lines().next().map(|l| l.trim().to_owned());
        let shown = first(&self.entries[at]);
        self.entries[at + 1..].iter().any(|e| first(e) == shown)
    }

    /// Run `change`, then keep the same entry selected (or clamp).
    fn keep_selection(&mut self, change: impl FnOnce(&mut Self)) {
        let newest = self.selected + 1 >= self.visible().len();
        let current = self.selected_entry().map(|e| (e.id.clone(), newest));
        let was_empty = current.is_none();
        let kept = current.or_else(|| self.held.take());
        change(self);
        self.vis_cache = None;
        let vis = self.visible();
        let last = vis.len().saturating_sub(1);
        let found = kept
            .as_ref()
            .and_then(|(id, _)| vis.iter().position(|&i| self.entries[i].id == *id));
        self.selected = match (&kept, found) {
            (Some((_, true)), _) if was_empty => last,
            (_, Some(at)) => at,
            _ => self.selected.min(last),
        };
        if kept.is_some() && found.is_none() {
            // The open block is gone from the list (unstarred under the starred
            // filter, or evicted): do not show another one in its place.
            for mode in [&mut self.mode, &mut self.confirm_from] {
                if *mode == Mode::Detail {
                    *mode = Mode::List;
                }
            }
        }
        if vis.is_empty() {
            self.held = kept;
        }
    }

    /// Add new entries. One with an id already shown replaces that entry: it is the same
    /// row read again, or the completed row of a command that was running. Follows the newest block
    /// when the selection was already on it, but only while browsing the list:
    /// an open detail view or re-run prompt stays on the entry it was opened for.
    pub fn push(&mut self, new: Vec<Entry>) {
        if new.is_empty() {
            return;
        }
        let vis = self.visible();
        let following = matches!(self.mode, Mode::List | Mode::Search)
            && (vis.is_empty() || self.selected + 1 >= vis.len());
        self.keep_selection(|a| {
            // Where each id is; built only when one repeats, which is rare.
            let mut at: Option<HashMap<String, usize>> = None;
            for e in new {
                if a.ids.insert(e.id.clone()) {
                    if let Some(at) = &mut at {
                        at.insert(e.id.clone(), a.entries.len());
                    }
                    a.entries.push(e);
                    continue;
                }
                let at = at.get_or_insert_with(|| {
                    let ids = a.entries.iter().enumerate();
                    ids.map(|(i, e)| (e.id.clone(), i)).collect()
                });
                if let Some(&i) = at.get(&e.id) {
                    a.entries[i] = e;
                }
            }
            // The list is oldest first. A row can arrive out of order: a shell still
            // writing yesterday's file after midnight, or a tailer reset re-emitting rows
            // that were evicted earlier. Order by time, also before dropping "the oldest"
            // or the newest rows would be the ones lost.
            if !a.entries.is_sorted_by(|x, y| x.ts <= y.ts) {
                a.entries.sort_by(|x, y| x.ts.total_cmp(&y.ts));
            }
            if a.entries.len() > a.max_entries {
                let n = a.entries.len() - a.max_entries;
                for e in a.entries.drain(..n) {
                    a.ids.remove(&e.id);
                }
                a.evicted += n;
            }
        });
        if following {
            self.selected = self.visible().len().saturating_sub(1);
        }
    }

    pub fn detail_lines(&mut self) -> Vec<String> {
        let source = self.source;
        let Some(e) = self.selected_entry().cloned() else {
            return Vec::new();
        };
        match source {
            Source::Snippet => match &e.snippet {
                Some(s) => s.lines().map(str::to_owned).collect(),
                None => vec!["(the ledger recorded no output for this command)".into()],
            },
            Source::Live => match &self.live {
                Some(l) if l.entry_id == e.id => match &l.lines {
                    Ok(lines) if lines.is_empty() => vec!["(no output after the command)".into()],
                    Ok(lines) => lines.clone(),
                    Err(err) => vec![format!("live capture unavailable: {err}")],
                },
                _ => vec!["(capturing...)".into()],
            },
        }
    }

    /// Text for "copy output" from what is currently available (snippet, or
    /// the sliced live capture when that is the shown source).
    pub fn output_text(&mut self) -> Option<String> {
        if self.mode == Mode::Detail && self.source == Source::Live {
            let id = self.selected_entry().map(|e| e.id.clone())?;
            // A capture taken for another entry must not be copied as this one's output.
            let live = self.live.as_ref().filter(|l| l.entry_id == id)?;
            return live
                .lines
                .as_ref()
                .ok()
                .map(|l| l.join("\n"))
                // An empty OSC 52 write can clear the clipboard.
                .filter(|t| !t.is_empty());
        }
        self.selected_entry().and_then(|e| e.snippet.clone())
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effect {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Effect::Quit;
        }
        // A status describes the previous key's outcome; `main::apply` sets the
        // next one after this returns.
        self.status.clear();
        // Ctrl+R or Alt+Y is not `r` or `y`. (Both together is AltGr, which types text.)
        let modified = key.modifiers.contains(KeyModifiers::CONTROL)
            != key.modifiers.contains(KeyModifiers::ALT);
        if modified && matches!(key.code, KeyCode::Char(_)) && self.mode != Mode::ConfirmRerun {
            return Effect::None;
        }
        if modified && self.mode == Mode::ConfirmRerun {
            return self.confirm_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        }
        match self.mode {
            Mode::Search => self.search_key(key),
            Mode::ConfirmRerun => self.confirm_key(key),
            Mode::List | Mode::Detail => self.browse_key(key),
        }
    }

    /// Pasted text is only ever search input. Read as keys, a word such as
    /// `library` would open the re-run prompt (`r`) and answer it (`y`).
    pub fn handle_paste(&mut self, text: &str) {
        self.status.clear();
        match self.mode {
            Mode::Search => self.keep_selection(|a| {
                a.query.extend(text.chars().filter(|c| !c.is_control()));
            }),
            Mode::ConfirmRerun => {
                self.confirm_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            }
            Mode::List | Mode::Detail => self.status = "paste ignored; press / to search".into(),
        }
    }

    fn search_key(&mut self, key: KeyEvent) -> Effect {
        match key.code {
            KeyCode::Enter => self.mode = Mode::List,
            KeyCode::Esc => {
                self.keep_selection(|a| a.query.clear());
                self.mode = Mode::List;
            }
            KeyCode::Backspace => self.keep_selection(|a| {
                a.query.pop();
            }),
            KeyCode::Char(c) => self.keep_selection(|a| a.query.push(c)),
            _ => {}
        }
        self.selected = self.selected.min(self.visible().len().saturating_sub(1));
        Effect::None
    }

    fn confirm_key(&mut self, key: KeyEvent) -> Effect {
        self.mode = self.confirm_from;
        let pending = self.pending_rerun.take();
        match key.code {
            KeyCode::Char('y') | KeyCode::Enter => match pending {
                Some((cmd, _)) => Effect::Rerun(cmd),
                None => Effect::None,
            },
            _ => {
                self.status = "re-run cancelled".into();
                Effect::None
            }
        }
    }

    fn browse_key(&mut self, key: KeyEvent) -> Effect {
        let detail = self.mode == Mode::Detail;
        let n = self.visible().len();
        match key.code {
            KeyCode::Char('q') => return Effect::Quit,
            KeyCode::Char('o') => return Effect::Jump,
            KeyCode::Char('y') => return Effect::CopyOutput,
            KeyCode::Char('Y') => return Effect::CopyCommand,
            KeyCode::Char('b') => return self.toggle_bookmark(),
            KeyCode::Char('r') => return self.ask_rerun(),
            KeyCode::Char('j') | KeyCode::Down if detail => self.scroll_by(1),
            KeyCode::Char('k') | KeyCode::Up if detail => self.scroll_by(-1),
            KeyCode::PageDown | KeyCode::Char(' ') if detail => self.scroll_by(15),
            KeyCode::PageUp if detail => self.scroll_by(-15),
            KeyCode::Char('g') | KeyCode::Home if detail => self.scroll = 0,
            KeyCode::Char('G') | KeyCode::End if detail => self.scroll = usize::MAX,
            KeyCode::Esc | KeyCode::Char('h') | KeyCode::Left if detail => {
                self.mode = Mode::List;
            }
            KeyCode::Tab if detail => return self.toggle_source(),
            KeyCode::Char('j') | KeyCode::Down => {
                self.selected = (self.selected + 1).min(n.saturating_sub(1))
            }
            KeyCode::Char('k') | KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::PageDown => self.selected = (self.selected + 10).min(n.saturating_sub(1)),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(10),
            KeyCode::Char('g') | KeyCode::Home => self.selected = 0,
            KeyCode::Char('G') | KeyCode::End => self.selected = n.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => return self.expand(),
            KeyCode::Char('/') if !detail => self.mode = Mode::Search,
            KeyCode::Char('f') if !detail => {
                self.keep_selection(|a| a.filters.failed = !a.filters.failed)
            }
            KeyCode::Char('a') if !detail => {
                self.keep_selection(|a| a.filters.agent = !a.filters.agent)
            }
            KeyCode::Char('m') if !detail => {
                self.keep_selection(|a| a.filters.bookmarked = !a.filters.bookmarked)
            }
            _ => {}
        }
        Effect::None
    }

    fn scroll_by(&mut self, d: isize) {
        // In wrapped rows, which only the draw knows: `ui::detail` clamps this
        // to the last full screen on every frame.
        self.scroll = self.scroll.saturating_add_signed(d);
    }

    fn expand(&mut self) -> Effect {
        let Some(has_snippet) = self.selected_entry().map(|e| e.snippet.is_some()) else {
            return Effect::None;
        };
        self.mode = Mode::Detail;
        self.scroll = 0;
        if has_snippet {
            self.source = Source::Snippet;
            Effect::None
        } else {
            self.source = Source::Live;
            Effect::LoadLive
        }
    }

    fn toggle_source(&mut self) -> Effect {
        self.scroll = 0;
        match self.source {
            Source::Live => {
                self.source = Source::Snippet;
                Effect::None
            }
            Source::Snippet => {
                self.source = Source::Live;
                Effect::LoadLive
            }
        }
    }

    fn toggle_bookmark(&mut self) -> Effect {
        let Some(id) = self.selected_entry().map(|e| e.id.clone()) else {
            return Effect::None;
        };
        let on = !self.bookmarks.contains(&id);
        self.keep_selection(|a| {
            if on {
                a.bookmarks.insert(id.clone());
            } else {
                a.bookmarks.remove(&id);
            }
        });
        Effect::BookmarkToggled { id, on }
    }

    /// Replace the stars (after merging with the file) and keep the selection.
    pub fn set_bookmarks(&mut self, bookmarks: BTreeSet<String>) {
        self.keep_selection(|a| a.bookmarks = bookmarks);
    }

    fn ask_rerun(&mut self) -> Effect {
        let Some((cmd, cwd, cut, redacted, garbled)) = self.selected_entry().map(|e| {
            (
                e.cmd.clone(),
                e.cwd.clone(),
                e.cmd_truncated,
                e.cmd_redacted(),
                e.cmd_garbled(),
            )
        }) else {
            return Effect::None;
        };
        if cut {
            self.status = "refusing to re-run: the ledger truncated this command".into();
        } else if redacted {
            self.status = "refusing to re-run: the ledger redacted part of this command".into();
        } else if garbled {
            self.status = "refusing to re-run: the command is not valid UTF-8".into();
        } else if cmd.chars().any(crate::ledger::is_unsafe_char) {
            self.status = "refusing to re-run: command contains control characters, newlines \
                           or invisible text"
                .into();
        } else {
            self.confirm_from = self.mode;
            self.pending_rerun = Some((cmd, cwd));
            self.mode = Mode::ConfirmRerun;
        }
        Effect::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::parse_line;

    fn app() -> App {
        let mut a = App::new(BTreeSet::new());
        let es: Vec<_> = include_str!("../fixtures/ledger.jsonl")
            .lines()
            .filter_map(parse_line)
            .filter(|e| e.block == "block:01-origin")
            .collect();
        a.push(es);
        a
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn cmds(a: &mut App) -> Vec<String> {
        let v = a.visible();
        v.iter().map(|&i| a.entries[i].cmd.clone()).collect()
    }

    #[test]
    fn follows_newest_and_other_panes_are_excluded() {
        let mut a = app();
        assert_eq!(a.entries.len(), 7);
        assert_eq!(a.selected_entry().unwrap().cmd, "echo done");
    }

    #[test]
    fn failed_filter_keeps_nonzero_exits_only() {
        let mut a = app();
        a.handle_key(key('f'));
        assert_eq!(cmds(&mut a), ["cargo test", "false", "npm run build"]);
        a.handle_key(key('f'));
        assert_eq!(a.visible().len(), 7);
    }

    #[test]
    fn agent_filter_and_selection_is_kept() {
        let mut a = app();
        a.handle_key(key('a'));
        assert_eq!(cmds(&mut a), ["rg TODO src", "npm run build"]);
        assert_eq!(a.selected_entry().unwrap().cmd, "npm run build");
    }

    #[test]
    fn fuzzy_search_matches_cmd_and_cwd() {
        let mut a = app();
        a.handle_key(key('/'));
        for c in "cgtst".chars() {
            a.handle_key(key(c));
        }
        assert_eq!(cmds(&mut a), ["cargo test"]);
        a.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(a.visible().len(), 7);
    }

    #[test]
    fn bookmark_toggle_and_filter() {
        let mut a = app();
        let id = a.selected_entry().unwrap().id.clone();
        assert_eq!(
            a.handle_key(key('b')),
            Effect::BookmarkToggled {
                id: id.clone(),
                on: true
            }
        );
        a.handle_key(key('m'));
        assert_eq!(cmds(&mut a), ["echo done"]);
        assert_eq!(
            a.handle_key(key('b')),
            Effect::BookmarkToggled { id, on: false }
        );
        assert!(a.visible().is_empty());
        // Stars merged from the file replace the set and refresh the filter.
        let other = a.entries[0].id.clone();
        a.set_bookmarks([other].into());
        assert_eq!(a.visible().len(), 1);
    }

    #[test]
    fn expand_without_snippet_asks_for_live_capture() {
        let mut a = app();
        a.handle_key(key('g'));
        a.handle_key(key('j')); // cargo test (has snippet)
        assert_eq!(a.handle_key(key('l')), Effect::None);
        assert_eq!(a.source, Source::Snippet);
        a.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        a.handle_key(key('G'));
        a.handle_key(key('k')); // npm run build
        a.handle_key(key('k')); // sleep 100: no snippet
        assert_eq!(a.selected_entry().unwrap().cmd, "sleep 100");
        assert_eq!(a.handle_key(key('l')), Effect::LoadLive);
        assert_eq!(a.source, Source::Live);
    }

    #[test]
    fn rerun_requires_confirmation() {
        let mut a = app();
        assert_eq!(a.handle_key(key('r')), Effect::None);
        assert_eq!(a.mode, Mode::ConfirmRerun);
        assert_eq!(a.handle_key(key('n')), Effect::None);
        assert_eq!(a.mode, Mode::List);
        a.handle_key(key('r'));
        assert_eq!(a.handle_key(key('y')), Effect::Rerun("echo done".into()));
    }

    #[test]
    fn rerun_refuses_control_characters() {
        let mut a = App::new(BTreeSet::new());
        a.push(vec![
            parse_line(r#"{"ts":1,"cmd":"a\nb","rex_block":"b"}"#).unwrap(),
        ]);
        a.handle_key(key('r'));
        assert_eq!(a.mode, Mode::List);
        assert!(a.status.contains("refusing"));
    }

    #[test]
    fn rerun_refuses_invisible_and_bidirectional_characters() {
        // The prompt would show `echo safe` while the shell runs more, or the reverse.
        for cmd in [
            "echo safe\u{202e} ; rm -rf ~",
            "echo\u{200b}x",
            "echo \u{2066}x",
            "echo x\u{feff}",
            "echo \u{e0041}",
        ] {
            let mut a = App::new(BTreeSet::new());
            let line = format!(
                r#"{{"ts":1,"cmd":{},"rex_block":"b"}}"#,
                serde_json::json!(cmd)
            );
            a.push(vec![parse_line(&line).unwrap()]);
            a.handle_key(key('r'));
            assert_eq!(a.mode, Mode::List, "{cmd:?}");
            assert!(a.status.contains("refusing"), "{cmd:?}");
        }
        // Joiners are part of emoji and several scripts.
        let mut a = App::new(BTreeSet::new());
        a.push(vec![
            parse_line(
                "{\"ts\":1,\"cmd\":\"echo \u{1f468}\u{200d}\u{1f469}\",\"rex_block\":\"b\"}",
            )
            .unwrap(),
        ]);
        a.handle_key(key('r'));
        assert_eq!(a.mode, Mode::ConfirmRerun);
    }

    #[test]
    fn a_row_from_an_older_day_file_is_placed_by_time_not_arrival() {
        // After midnight a shell still writes yesterday's file: its row is older than rows
        // already shown, and must not be listed (or selected) as the newest.
        let row = |ts: u32, cmd: &str| {
            parse_line(&format!(r#"{{"ts":{ts},"cmd":"{cmd}","rex_block":"b"}}"#)).unwrap()
        };
        let mut a = App::new(BTreeSet::new());
        a.push(vec![row(10, "one"), row(30, "three")]);
        a.push(vec![row(20, "two")]);
        assert_eq!(cmds(&mut a), ["one", "two", "three"]);
        assert_eq!(
            a.selected_entry().unwrap().cmd,
            "three",
            "still following the newest"
        );
        // A selection on an older row stays on it while another is inserted before it.
        a.handle_key(key('g'));
        a.push(vec![row(5, "zero")]);
        assert_eq!(a.selected_entry().unwrap().cmd, "one");
        assert_eq!(cmds(&mut a), ["zero", "one", "two", "three"]);
    }

    #[test]
    fn rerun_refuses_truncated_commands() {
        let mut a = App::new(BTreeSet::new());
        a.push(vec![
            parse_line(r#"{"v":1,"ts":1,"cmd":"rm -rf /tm","trunc":true,"block":"b"}"#).unwrap(),
        ]);
        a.handle_key(key('r'));
        assert_eq!(a.mode, Mode::List);
        assert!(a.status.contains("truncated"));
    }

    #[test]
    fn rerun_refuses_redacted_commands() {
        let mut a = App::new(BTreeSet::new());
        a.push(vec![
            parse_line(r#"{"v":1,"ts":1,"cmd":"export K=[REDACTED]","trunc":false,"block":"b"}"#)
                .unwrap(),
        ]);
        a.handle_key(key('r'));
        assert_eq!(a.mode, Mode::List);
        assert!(a.status.contains("redacted"), "{}", a.status);
    }

    #[test]
    fn pasted_text_and_ctrl_keys_never_rerun() {
        let mut a = app();
        a.handle_paste("library\n");
        assert_eq!((a.mode, a.pending_rerun.clone()), (Mode::List, None));
        a.handle_key(key('r'));
        a.handle_paste("y\n");
        assert_eq!((a.mode, a.pending_rerun.clone()), (Mode::List, None));

        let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        a.handle_key(ctrl('r'));
        assert_eq!(a.mode, Mode::List);
        a.handle_key(key('r'));
        assert_eq!(a.handle_key(ctrl('y')), Effect::None);
        assert_eq!(a.mode, Mode::List);

        a.handle_key(key('/'));
        a.handle_paste("cargo\n");
        a.handle_key(ctrl('u'));
        assert_eq!((a.mode, a.query.as_str()), (Mode::Search, "cargo"));
    }

    #[test]
    fn unstarring_the_open_block_under_the_starred_filter_returns_to_the_list() {
        let mut a = app();
        a.handle_key(key('b'));
        a.handle_key(key('k'));
        a.handle_key(key('b'));
        a.handle_key(key('m'));
        a.handle_key(key('l'));
        assert_eq!(a.mode, Mode::Detail);
        a.handle_key(key('b'));
        assert_eq!(a.mode, Mode::List);
        assert_eq!(a.visible().len(), 1);
    }

    #[test]
    fn a_filter_that_matches_nothing_does_not_lose_the_selection() {
        let mut a = App::new(BTreeSet::new());
        a.push(many(100));
        a.handle_key(key('f'));
        assert!(a.visible().is_empty());
        // The newest row was selected, so the selection still follows.
        let mut row = many(1);
        row[0].id = "new".into();
        row[0].ts = 3_000_000_000.0;
        row[0].cmd = "new".into();
        a.push(row);
        a.handle_key(key('f'));
        assert_eq!(a.selected_entry().unwrap().cmd, "new");

        for _ in 0..50 {
            a.handle_key(key('k'));
        }
        let at = a.selected_entry().unwrap().id.clone();
        a.handle_key(key('/'));
        for c in "zzz".chars() {
            a.handle_key(key(c));
        }
        assert!(a.visible().is_empty());
        a.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(a.selected_entry().unwrap().id, at);
    }

    #[test]
    fn a_command_without_output_has_nothing_to_copy() {
        let mut a = app();
        a.handle_key(key('l'));
        a.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        let entry_id = a.selected_entry().unwrap().id.clone();
        a.live = Some(Live {
            entry_id,
            lines: Ok(Vec::new()),
            repeated: false,
            wrapped: None,
        });
        assert_eq!(a.output_text(), None);
    }

    #[test]
    fn push_dedupes_by_id() {
        let mut a = app();
        let again = a.entries.clone();
        a.push(again);
        assert_eq!(a.entries.len(), 7);
    }

    #[test]
    fn a_later_row_with_the_same_id_completes_the_entry() {
        let row = |l: &str| parse_line(l).unwrap();
        let running = r#"{"id":"k1","ts":1,"cmd":"make","rex_block":"b"}"#;
        let done = r#"{"id":"k1","ts":1,"end":3,"exit":2,"cmd":"make","rex_block":"b"}"#;
        let other = r#"{"id":"k2","ts":2,"exit":0,"cmd":"ls","rex_block":"b"}"#;
        for batches in [
            vec![vec![running, other], vec![done]],
            vec![vec![running, other, done]],
        ] {
            let mut a = App::new(BTreeSet::new());
            for batch in batches {
                a.push(batch.into_iter().map(row).collect());
            }
            assert_eq!(cmds(&mut a), ["make", "ls"]);
            assert_eq!(a.entries[0].exit, Some(2), "still shown as running");
            assert_eq!(a.selected_entry().unwrap().cmd, "ls");
            a.handle_key(key('f'));
            assert_eq!(cmds(&mut a), ["make"]);
        }
    }

    #[test]
    fn output_text_prefers_snippet_in_list() {
        let mut a = app();
        assert_eq!(a.output_text().as_deref(), Some("done"));
        a.handle_key(key('G'));
        a.handle_key(key('k'));
        a.handle_key(key('k'));
        assert_eq!(a.output_text(), None, "sleep 100 has no snippet");
    }

    /// Rows newer than every fixture row, as rows that arrive later are.
    fn many(n: usize) -> Vec<Entry> {
        (0..n)
            .map(|i| {
                let ts = 2_000_000_000 + i;
                parse_line(&format!(r#"{{"ts":{ts},"cmd":"c{i}","rex_block":"b"}}"#)).unwrap()
            })
            .collect()
    }

    #[test]
    fn fifty_thousand_entries_load_fast_and_are_capped() {
        let mut a = App::new(BTreeSet::new());
        let t0 = std::time::Instant::now();
        a.push(many(50_000));
        assert!(t0.elapsed().as_secs() < 5, "took {:?}", t0.elapsed());
        assert_eq!(a.entries.len(), MAX_ENTRIES);
        assert_eq!(a.evicted, 50_000 - MAX_ENTRIES);
        assert_eq!(
            a.selected_entry().unwrap().cmd,
            "c49999",
            "follows the newest"
        );
        assert!(
            a.notes()
                .iter()
                .any(|n| n.contains("older history not loaded"))
        );
        // evicted ids can be seen again without duplicating live ones
        let again = many(50_000);
        a.push(again);
        assert_eq!(a.entries.len(), MAX_ENTRIES);
        assert_eq!(
            a.entries[0].cmd, "c30000",
            "the oldest are the ones dropped"
        );
        assert_eq!(a.entries.last().unwrap().cmd, "c49999");
        assert_eq!(a.selected_entry().unwrap().cmd, "c49999");
    }

    #[test]
    fn rerun_runs_the_prompted_command_when_a_row_arrives_mid_confirm() {
        let mut a = app();
        a.handle_key(key('r'));
        // Would be refused by `ask_rerun`; must not slip through the open prompt.
        a.push(vec![
            parse_line(r#"{"ts":9e9,"cmd":"a\nb","rex_block":"block:01-origin"}"#).unwrap(),
        ]);
        assert_eq!(a.handle_key(key('y')), Effect::Rerun("echo done".into()));
        assert_eq!(a.pending_rerun, None);
    }

    #[test]
    fn detail_stays_on_its_entry_when_new_rows_arrive() {
        let mut a = app();
        a.handle_key(key('l'));
        a.push(many(1));
        assert_eq!(a.mode, Mode::Detail);
        assert_eq!(a.selected_entry().unwrap().cmd, "echo done");
        // Back in the list, a selection on the newest row follows again.
        a.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        a.handle_key(key('G'));
        a.push(many(2));
        assert_eq!(a.selected_entry().unwrap().cmd, "c1");
    }

    #[test]
    fn copy_output_ignores_a_live_capture_of_another_entry() {
        let mut a = app();
        a.handle_key(key('l'));
        a.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(a.source, Source::Live);
        a.live = Some(Live {
            entry_id: "someone-else".into(),
            lines: Ok(vec!["stale".into()]),
            repeated: false,
            wrapped: None,
        });
        assert_eq!(a.output_text(), None);
        let id = a.selected_entry().unwrap().id.clone();
        a.live.as_mut().unwrap().entry_id = id;
        assert_eq!(a.output_text().as_deref(), Some("stale"));
    }

    #[test]
    fn status_is_cleared_by_the_next_key() {
        let mut a = app();
        a.handle_key(key('r'));
        a.handle_key(key('n'));
        assert_eq!(a.status, "re-run cancelled");
        a.handle_key(key('j'));
        assert_eq!(a.status, "");
    }

    #[test]
    fn filter_and_search_keys_do_nothing_in_detail() {
        let mut a = app();
        a.handle_key(key('l'));
        for c in ['f', 'a', 'm', '/'] {
            a.handle_key(key(c));
        }
        assert_eq!(a.mode, Mode::Detail);
        assert_eq!(a.visible().len(), 7);
        assert_eq!(a.selected_entry().unwrap().cmd, "echo done");
    }

    #[test]
    fn skipped_lines_show_in_notes() {
        let mut a = App::new(BTreeSet::new());
        assert!(a.notes().is_empty());
        a.skipped = 3;
        assert_eq!(a.notes(), ["3 lines skipped"]);
    }

    #[test]
    fn ascii_search_fast_path_agrees_with_nucleo() {
        let mut matcher = Matcher::new(Config::DEFAULT);
        let needles = [
            "c",
            "ctstblk",
            "CT",
            "cargo test",
            "foo bar",
            "\\ ",
            "^cargo",
            "'test",
            "test$",
            "!rm",
            "café",
            "ä",
            " ",
            "",
            "zzz",
        ];
        let haystacks = [
            (
                "cargo test --package rex-blocks",
                Some("/home/user/projects/rex-blocks"),
            ),
            ("CTest", None),
            ("echo café", Some("/tmp")),
            ("ä normalizes to a", Some("/x")),
            ("", Some("")),
        ];
        for needle in needles {
            let query = Query::new(needle);
            for (cmd, cwd) in haystacks {
                let mut raw = Vec::new();
                let hay = format!("{cmd} {}", cwd.unwrap_or(""));
                let expected = query
                    .pattern
                    .score(Utf32Str::new(&hay, &mut raw), &mut matcher)
                    .is_some();
                let mut buf = Vec::new();
                let got = query.matches_text(cmd, cwd, &mut matcher, &mut buf);
                assert_eq!(got, expected, "query {needle:?} against {hay:?}");
            }
        }
        assert!(Query::new("ctstblk").ascii.is_some());
    }

    #[test]
    fn failed_live_slice_is_labelled_in_detail() {
        let mut a = app();
        a.handle_key(key('G'));
        a.handle_key(key('k'));
        a.handle_key(key('k'));
        a.handle_key(key('l')); // sleep 100: no snippet -> live
        let id = a.selected_entry().unwrap().id.clone();
        a.live = Some(Live {
            entry_id: id,
            lines: Err("command not found at a prompt line".into()),
            repeated: false,
            wrapped: None,
        });
        assert!(a.detail_lines()[0].starts_with("live capture unavailable"));
    }
}
