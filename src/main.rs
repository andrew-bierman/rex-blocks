//! rex-blocks: a Rust TUI sidecar that shows one Rex pane's commands as blocks.
//! See docs/DESIGN.md for why this is a sidecar and not a pane plugin.

mod app;
mod bookmarks;
mod clip;
mod ledger;
mod rex;
mod slice;
mod ui;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use app::{App, Effect, Live, Mode, Source};
use clap::builder::{NonEmptyStringValueParser, OsStringValueParser, TypedValueParser};
use clap::{Parser, ValueEnum};
use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind};
use crossterm::execute;
use ledger::{Entry, Ledger};
use notify::{RecursiveMode, Watcher};
use rex::{PaneState, Rex};

#[derive(Clone, Copy, ValueEnum)]
enum CaptureFormat {
    Text,
    Vt,
    Html,
}

impl CaptureFormat {
    fn as_str(self) -> &'static str {
        match self {
            CaptureFormat::Text => "text",
            CaptureFormat::Vt => "vt",
            CaptureFormat::Html => "html",
        }
    }
}

/// Command blocks for one Rex pane, read from the activity ledger.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Block id of the pane whose commands to show. Set by the `blocks_open` Lua action.
    // Rex reads an empty block or session as "the focused one", so an unset variable in a
    // script would type into some other pane.
    #[arg(long, env = "REX_BLOCKS_ORIGIN", value_parser = NonEmptyStringValueParser::new())]
    origin: String,
    /// Rex session id (defaults to the sidecar's own session, $REX_SESSION).
    #[arg(long, env = "REX_SESSION", value_parser = NonEmptyStringValueParser::new())]
    session: String,
    /// Ledger directory (daily files in `commands/`) or one JSONL file (schema: docs/LEDGER-SCHEMA.md).
    #[arg(long, env = "REX_BLOCKS_LEDGER", value_parser = OsStringValueParser::new().map(PathBuf::from))]
    ledger: Option<PathBuf>,
    /// `rex` executable.
    #[arg(long, env = "REX_BLOCKS_REX", default_value = "rex")]
    rex: String,
    /// Format used when copying output from a live capture. vt and html copy the whole pane.
    #[arg(long, value_enum, default_value = "text")]
    capture_format: CaptureFormat,
    /// Also copy with wl-copy (same-host Wayland only; UNTESTED).
    #[arg(long)]
    wl_copy: bool,
    /// Print blocks as tab-separated text and exit (scripting and smoke tests).
    #[arg(long)]
    list: bool,
    /// With --list: only failed commands.
    #[arg(long, requires = "list")]
    failed: bool,
    /// With --list: only agent commands.
    #[arg(long, requires = "list")]
    agent: bool,
    /// With --list: one JSON object per line (id, cmd, cwd, exit, actor, snippet_line) for
    /// scripts that type a command at a prompt. Commands with control characters,
    /// newlines or invisible text, that the hook truncated or redacted, or that are not UTF-8 are left out.
    #[arg(long, requires = "list")]
    json: bool,
    /// Type CMD at the origin pane's prompt without Enter, then exit. Refuses when a
    /// program is running or the line cannot be cleared and read back (used by blocks_pick).
    #[arg(
        long,
        value_name = "CMD",
        allow_hyphen_values = true,
        conflicts_with = "list"
    )]
    type_command: Option<String>,
    /// With --list: keep only the newest N matches.
    #[arg(long, requires = "list")]
    limit: Option<usize>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let ledger = args
        .ledger
        .clone()
        // An exported but empty $REX_BLOCKS_LEDGER means "not set".
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(ledger::default_path);
    if let Some(cmd) = &args.type_command {
        if cmd.chars().any(ledger::is_unsafe_char) {
            bail!("not typing: the command contains control characters or invisible text");
        }
        return Rex::new(args.rex.clone(), args.session.clone()).type_command(&args.origin, cmd);
    }
    if args.list {
        return list(&args, &ledger);
    }
    let bm_path = bookmarks::default_path();
    let mut app = App::new(bm_path.as_deref().map(bookmarks::load).unwrap_or_default());
    let rex = Rex::new(args.rex.clone(), args.session.clone());
    let stop = stop_flag().context("install signal handlers")?;
    let mut term = ratatui::try_init().context("rex-blocks needs a terminal (or --list)")?;
    // ratatui's own panic hook restores the rest of the terminal.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(io::stdout(), DisableBracketedPaste);
        hook(info);
    }));
    let _ = execute!(io::stdout(), EnableBracketedPaste);
    let result = run(&mut term, &mut app, &args, &rex, ledger, bm_path, &stop);
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    // Not `restore`, which panics when the terminal is already gone (SIGHUP).
    let _ = ratatui::try_restore();
    result
}

/// Set by SIGTERM, SIGINT and SIGHUP, so the event loop can leave and restore the
/// terminal. A second signal exits at once.
fn stop_flag() -> io::Result<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for signal in [
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGHUP,
    ] {
        signal_hook::flag::register_conditional_shutdown(signal, 128 + signal, stop.clone())?;
        signal_hook::flag::register(signal, stop.clone())?;
    }
    Ok(stop)
}

/// A warning on stderr. `eprintln!` panics when stderr is closed, which would lose the rows.
fn warn(message: std::fmt::Arguments) {
    let _ = writeln!(io::stderr(), "rex-blocks: {message}");
}

/// Block ids are session-scoped, so an entry that names a session must name this one.
/// Entries without a session (old ledgers) are kept; nothing can be said about them.
fn for_origin(entries: Vec<Entry>, origin: &str, session: &str) -> Vec<Entry> {
    entries
        .into_iter()
        .filter(|e| e.block == origin && e.session.as_deref().is_none_or(|s| s == session))
        .collect()
}

fn list(args: &Args, ledger: &Path) -> Result<()> {
    let mut l = Ledger::new(ledger);
    let entries = ledger::settle(for_origin(
        l.poll().context("read ledger")?,
        &args.origin,
        &args.session,
    ));
    if l.stats().total() > 0 {
        warn(format_args!(
            "skipped {} unreadable ledger lines",
            l.stats().total()
        ));
    }
    if l.unreadable() > 0 {
        warn(format_args!("{} ledger files unreadable", l.unreadable()));
    }
    if l.older_not_loaded() {
        warn(format_args!("older ledger history was not loaded"));
    }
    if !ledger.exists() {
        // Still exit 0 with no rows (the picker treats that as "nothing
        // recorded"), but a mistyped --ledger should not look like an idle pane.
        warn(format_args!("no ledger at {}", ledger.display()));
    }
    let shown = select(&entries, args);
    let mut out = io::stdout().lock();
    match write_list(&mut out, &shown, args.json).and_then(|()| out.flush()) {
        // `rex-blocks --list | head`: the reader left, which is not a failure.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        r => r.context("write list"),
    }
}

/// The entries `--list` prints: filters applied, then the newest `--limit`.
fn select<'a>(entries: &'a [Entry], args: &Args) -> Vec<&'a Entry> {
    let mut shown: Vec<&Entry> = entries
        .iter()
        .filter(|e| !args.failed || e.failed())
        .filter(|e| !args.agent || e.actor == ledger::Actor::Agent)
        .filter(|e| !args.json || !e.cmd.chars().any(ledger::is_unsafe_char))
        .filter(|e| !args.json || !e.cmd_inexact())
        .collect();
    if let Some(n) = args.limit {
        shown.drain(..shown.len().saturating_sub(n));
    }
    shown
}

/// One row per entry. In the tab-separated form, control characters in the
/// command or directory are escaped so a multi-line command stays one row and
/// nothing recorded can drive the terminal.
fn write_list(out: &mut impl Write, shown: &[&Entry], json: bool) -> io::Result<()> {
    for e in shown {
        if json {
            let first = e
                .snippet
                .as_deref()
                .and_then(|s| s.lines().find(|l| !l.is_empty()));
            writeln!(
                out,
                "{}",
                serde_json::json!({
                    "id": e.id, "cmd": e.cmd, "cwd": e.cwd, "exit": e.exit,
                    "actor": e.actor.as_str(), "snippet_line": first,
                })
            )?;
            continue;
        }
        writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}",
            e.exit.map_or("?".into(), |c| c.to_string()),
            e.duration().map_or("-".into(), ui::fmt_duration),
            e.actor.as_str(),
            tsv_field(e.cwd.as_deref().unwrap_or("-")),
            tsv_field(&e.cmd)
        )?;
    }
    Ok(())
}

fn tsv_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if ledger::is_unsafe_char(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

fn run(
    term: &mut ratatui::DefaultTerminal,
    app: &mut App,
    args: &Args,
    rex: &Rex,
    ledger_path: PathBuf,
    bm_path: Option<PathBuf>,
    stop: &AtomicBool,
) -> Result<()> {
    let mut tail = Ledger::new(&ledger_path);
    // notify wakes the loop early; polling every second is the fallback and
    // also covers a missing parent directory or a watcher failure.
    let (tx, rx) = mpsc::channel();
    let _watcher = {
        // Changes only: the default also reports opens, so each poll's own open of the
        // ledger would trigger the next poll.
        let changes = notify::Config::default().with_event_kinds(notify::EventKindMask::CORE);
        let mut w = notify::RecommendedWatcher::new(
            move |_| {
                let _ = tx.send(());
            },
            changes,
        )
        .ok();
        // A single-file ledger is watched through its parent directory, which
        // may be $HOME or a source tree: never recurse into that.
        let mode = if tail.watch_recursive() {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        let ok = w
            .as_mut()
            .is_some_and(|w| w.watch(&tail.watch_root(), mode).is_ok());
        w.filter(|_| ok)
    };
    let tail_note = format!(
        "{} ({})",
        ledger_path.display(),
        if _watcher.is_some() {
            "watching"
        } else {
            "polling"
        }
    );
    let mut last_poll = Instant::now() - Duration::from_secs(10);
    let mut read_failed = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if rx.try_iter().count() > 0 || last_poll.elapsed() > Duration::from_secs(1) {
            last_poll = Instant::now();
            match tail.poll() {
                Ok(new) => {
                    // Only drop the message this loop put there.
                    if std::mem::take(&mut read_failed) && app.status.starts_with(READ_FAILED) {
                        app.status.clear();
                    }
                    app.push(for_origin(new, &args.origin, &args.session));
                }
                Err(e) => {
                    read_failed = true;
                    app.status = format!("{READ_FAILED}: {e}");
                }
            }
            app.skipped = tail.stats().total();
            app.unreadable = tail.unreadable();
            app.older_not_loaded = tail.older_not_loaded();
        }
        term.draw(|f| {
            ui::draw(
                f,
                app,
                &ui::View {
                    origin: &args.origin,
                    tail_note: &tail_note,
                    ledger_path: &ledger_path,
                    ledger_exists: ledger_path.exists(),
                },
            )
        })?;
        if !event::poll(Duration::from_millis(250))? {
            continue;
        }
        let key = match event::read()? {
            Event::Key(key) => key,
            Event::Paste(text) => {
                app.handle_paste(&text);
                continue;
            }
            _ => continue,
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        let effect = app.handle_key(key);
        if effect == Effect::Quit {
            // Return focus to the origin pane, as a composer sidecar would.
            rex.focus_on_quit(&args.origin);
            return Ok(());
        }
        if let Err(e) = apply(effect, app, args, rex, bm_path.as_deref()) {
            app.status = format!("{e:#}");
        }
    }
}

const READ_FAILED: &str = "ledger read failed";

fn apply(
    effect: Effect,
    app: &mut App,
    args: &Args,
    rex: &Rex,
    bm_path: Option<&Path>,
) -> Result<()> {
    match effect {
        Effect::None | Effect::Quit => {}
        Effect::Jump => {
            rex.focus(&args.origin)?;
            app.status = "focused the origin pane".into();
        }
        Effect::BookmarkToggled { id, on } => {
            if let Some(p) = bm_path {
                // Merge with the file so stars from other sidecars survive.
                match bookmarks::toggle(p, &id, on) {
                    Ok(saved) => app.set_bookmarks(saved),
                    Err(e) => {
                        // Do not show a star that was not saved.
                        let mut shown = app.bookmarks.clone();
                        if on {
                            shown.remove(&id);
                        } else {
                            shown.insert(id);
                        }
                        app.set_bookmarks(shown);
                        return Err(e);
                    }
                }
            }
        }
        Effect::CopyCommand => {
            let cmd = app.selected_entry().map(|e| e.cmd.clone());
            copy(app, cmd, args)?;
        }
        Effect::CopyOutput => {
            let whole_pane = app.mode == Mode::Detail
                && app.source == Source::Live
                && !matches!(args.capture_format, CaptureFormat::Text);
            let text = if whole_pane {
                Some(rex.capture(&args.origin, args.capture_format.as_str())?)
            } else {
                app.output_text()
            }
            .filter(|t| !t.trim().is_empty());
            if text.is_none() {
                app.status = if app.mode == Mode::Detail && app.source == Source::Live {
                    "no live output to copy; Tab shows the ledger snippet".into()
                } else {
                    "no output available; Enter then Tab for a live capture".into()
                };
            }
            copy(app, text, args)?;
        }
        Effect::Rerun(cmd) => match rex.pane_state(&args.origin)? {
            PaneState::Idle => {
                rex.rerun(&args.origin, &cmd)?;
                app.status = format!("ran in the origin pane: {cmd}");
            }
            PaneState::Busy(why) => bail!("not re-running: {why}"),
        },
        Effect::LoadLive => {
            let Some((id, cmd)) = app.selected_entry().map(|e| (e.id.clone(), e.cmd.clone()))
            else {
                return Ok(());
            };
            let ran_again = app.selected_ran_again();
            let cap = rex
                .capture(&args.origin, "text")
                .map_err(|e| format!("{e:#}"));
            let (lines, repeated) = match cap {
                Err(e) => (Err(e), false),
                Ok(cap) => match slice::slice_after_command(&cap, &cmd) {
                    Some(s) => (
                        Ok(s.lines.into_iter().map(str::to_owned).collect()),
                        // `clear` can leave only the later run on the screen.
                        s.repeated || ran_again,
                    ),
                    None => (
                        Err("command not found at a prompt line in the scrollback (scrolled out, wrapped, alternate screen, or unrecognised prompt)".to_string()),
                        false,
                    ),
                },
            };
            app.live = Some(Live {
                entry_id: id,
                lines,
                repeated,
                wrapped: None,
            });
        }
    }
    Ok(())
}

fn copy(app: &mut App, text: Option<String>, args: &Args) -> Result<()> {
    if let Some(text) = text {
        app.status = clip::copy(&text, &mut io::stdout(), args.wl_copy)?;
        io::stdout().flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(session: Option<&str>, block: &str) -> Entry {
        let s = session.map_or(String::new(), |s| format!(r#","session":"{s}""#));
        let l = format!(r#"{{"ts":1.0,"cmd":"x","rex_block":"{block}"{s}}}"#);
        ledger::parse_line(&l).expect("parse")
    }

    #[test]
    fn same_block_id_in_another_session_is_dropped() {
        let es = vec![
            entry(Some("session:1"), "block:01"),
            entry(Some("session:2"), "block:01"),
            entry(None, "block:01"),
            entry(Some("session:1"), "block:02"),
        ];
        let kept = for_origin(es, "block:01", "session:1");
        assert_eq!(kept.len(), 2);
        assert!(
            kept.iter()
                .all(|e| e.session.as_deref() != Some("session:2"))
        );
    }

    fn args(extra: &[&str]) -> Result<Args, clap::Error> {
        let base = ["rex-blocks", "--origin", "b", "--session", "s"];
        Args::try_parse_from(base.iter().chain(extra))
    }

    fn rows(lines: &[&str]) -> Vec<Entry> {
        lines
            .iter()
            .map(|l| ledger::parse_line(l).expect("parse"))
            .collect()
    }

    #[test]
    fn list_only_flags_are_rejected_without_list() {
        for flag in [
            &["--failed"][..],
            &["--agent"],
            &["--json"],
            &["--limit", "3"],
        ] {
            assert!(args(flag).is_err(), "{flag:?} alone must not open the TUI");
            assert!(args(&[&["--list"], flag].concat()).is_ok(), "{flag:?}");
        }
        assert!(args(&["--list", "--type-command", "ls"]).is_err());
        assert!(args(&[]).is_ok());
    }

    #[test]
    fn an_empty_ledger_value_parses() {
        let a = args(&["--ledger", ""]).unwrap();
        assert!(a.ledger.unwrap().as_os_str().is_empty());
    }

    #[test]
    fn type_command_accepts_a_command_that_starts_with_a_hyphen() {
        for form in [&["--type-command=-la"][..], &["--type-command", "-la"]] {
            assert_eq!(args(form).unwrap().type_command.as_deref(), Some("-la"));
        }
    }

    #[test]
    fn json_list_omits_unsafe_commands_and_limit_keeps_the_newest() {
        let es = rows(&[
            r#"{"ts":1,"cmd":"false","exit":1,"rex_block":"b","actor":"agent"}"#,
            r#"{"ts":2,"cmd":"echo ok","exit":0,"rex_block":"b"}"#,
            r#"{"v":1,"ts":3,"cmd":"rm -rf /tm","trunc":true,"block":"b"}"#,
            r#"{"ts":4,"cmd":"a\nb","rex_block":"b"}"#,
            r#"{"v":1,"ts":5,"cmd":"export K=[REDACTED]","block":"b"}"#,
        ]);
        let cmds = |extra: &[&str]| -> Vec<String> {
            let a = args(extra).unwrap();
            select(&es, &a).iter().map(|e| e.cmd.clone()).collect()
        };
        assert_eq!(cmds(&["--list", "--json"]), ["false", "echo ok"]);
        assert_eq!(cmds(&["--list", "--json", "--limit", "1"]), ["echo ok"]);
        assert_eq!(cmds(&["--list", "--failed", "--agent"]), ["false"]);
        assert_eq!(cmds(&["--list"]).len(), 5, "plain list keeps every row");
        assert_eq!(cmds(&["--list", "--limit", "0"]).len(), 0);
    }

    #[test]
    fn json_list_omits_commands_with_invisible_or_bidirectional_characters() {
        let es = rows(&[
            r#"{"ts":1,"cmd":"echo a\u202e b","rex_block":"b"}"#,
            r#"{"ts":2,"cmd":"echo a\u200bb","rex_block":"b"}"#,
            r#"{"ts":3,"cmd":"echo ok","rex_block":"b"}"#,
        ]);
        let a = args(&["--list", "--json"]).unwrap();
        let kept: Vec<_> = select(&es, &a).iter().map(|e| e.cmd.clone()).collect();
        assert_eq!(kept, ["echo ok"]);
    }

    #[test]
    fn tsv_list_keeps_a_multi_line_command_on_one_row() {
        let es = rows(&[
            r#"{"ts":1,"cmd":"printf 'a\tb'\necho \u001b[2J","cwd":"/w\nx","rex_block":"b"}"#,
        ]);
        let mut out = Vec::new();
        write_list(&mut out, &es.iter().collect::<Vec<_>>(), false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().count(), 1, "{text:?}");
        assert_eq!(text.matches('\t').count(), 4, "{text:?}");
        assert!(!text.contains('\u{1b}'));
        assert!(
            text.ends_with("/w\\nx\tprintf 'a\\tb'\\necho \\u{1b}[2J\n"),
            "{text:?}"
        );

        let mut json = Vec::new();
        write_list(&mut json, &es.iter().collect::<Vec<_>>(), true).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(v["cwd"], "/w\nx");
    }

    #[test]
    fn tsv_list_escapes_invisible_and_bidirectional_characters() {
        let es =
            rows(&[r#"{"ts":1,"cmd":"echo a\u202eb\u200bc","cwd":"/a\u2066b","rex_block":"b"}"#]);
        let mut out = Vec::new();
        write_list(&mut out, &es.iter().collect::<Vec<_>>(), false).unwrap();
        let text = String::from_utf8(out).unwrap();
        let bad = |c: char| c != '\t' && c != '\n' && ledger::is_unsafe_char(c);
        assert!(!text.chars().any(bad), "{text:?}");
        assert!(text.contains("\\u{202e}"), "{text:?}");
    }

    #[test]
    fn a_closed_pipe_surfaces_as_broken_pipe_for_list_to_swallow() {
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let es = rows(&[r#"{"ts":1,"cmd":"x","rex_block":"b"}"#]);
        let e = write_list(&mut Closed, &es.iter().collect::<Vec<_>>(), false).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::BrokenPipe);
    }
}
