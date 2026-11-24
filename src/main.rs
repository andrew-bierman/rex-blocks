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
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use app::{App, Effect, Live, Mode, Source};
use clap::{Parser, ValueEnum};
use crossterm::event::{self, Event, KeyEventKind};
use ledger::{Entry, Tailer};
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
    #[arg(long, env = "REX_BLOCKS_ORIGIN")]
    origin: String,
    /// Rex session id (defaults to the sidecar's own session, $REX_SESSION).
    #[arg(long, env = "REX_SESSION")]
    session: String,
    /// Ledger JSONL path (schema: docs/LEDGER-SCHEMA.md).
    #[arg(long, env = "REX_BLOCKS_LEDGER")]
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
    #[arg(long)]
    failed: bool,
    /// With --list: only agent commands.
    #[arg(long)]
    agent: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let ledger = args.ledger.clone().unwrap_or_else(ledger::default_path);
    if args.list {
        return list(&args, &ledger);
    }
    let bm_path = bookmarks::default_path();
    let mut app = App::new(bm_path.as_deref().map(bookmarks::load).unwrap_or_default());
    let rex = Rex::new(args.rex.clone(), args.session.clone());
    let mut term = ratatui::init();
    let result = run(&mut term, &mut app, &args, &rex, ledger, bm_path);
    ratatui::restore();
    result
}

fn for_origin(entries: Vec<Entry>, origin: &str) -> Vec<Entry> {
    entries.into_iter().filter(|e| e.block == origin).collect()
}

fn list(args: &Args, ledger: &PathBuf) -> Result<()> {
    let entries = for_origin(
        Tailer::new(ledger).poll().context("read ledger")?,
        &args.origin,
    );
    for e in entries
        .iter()
        .filter(|e| !args.failed || e.failed())
        .filter(|e| !args.agent || e.actor == ledger::Actor::Agent)
    {
        println!(
            "{}\t{}\t{}\t{}\t{}",
            e.exit.map_or("?".into(), |c| c.to_string()),
            e.duration().map_or("-".into(), ui::fmt_duration),
            format!("{:?}", e.actor).to_lowercase(),
            e.cwd.as_deref().unwrap_or("-"),
            e.cmd
        );
    }
    Ok(())
}

fn run(
    term: &mut ratatui::DefaultTerminal,
    app: &mut App,
    args: &Args,
    rex: &Rex,
    ledger_path: PathBuf,
    bm_path: Option<PathBuf>,
) -> Result<()> {
    let mut tail = Tailer::new(&ledger_path);
    // notify wakes the loop early; polling every second is the fallback and
    // also covers a missing parent directory or a watcher failure.
    let (tx, rx) = mpsc::channel();
    let _watcher = ledger_path.parent().and_then(|dir| {
        let mut w = notify::recommended_watcher(move |_| {
            let _ = tx.send(());
        })
        .ok()?;
        w.watch(dir, RecursiveMode::NonRecursive).ok()?;
        Some(w)
    });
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
    loop {
        if rx.try_iter().count() > 0 || last_poll.elapsed() > Duration::from_secs(1) {
            last_poll = Instant::now();
            match tail.poll() {
                Ok(new) => app.push(for_origin(new, &args.origin)),
                Err(e) => app.status = format!("ledger read failed: {e}"),
            }
        }
        term.draw(|f| {
            ui::draw(
                f,
                app,
                &ui::View {
                    origin: &args.origin,
                    tail_note: &tail_note,
                },
            )
        })?;
        if !event::poll(Duration::from_millis(250))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        let effect = app.handle_key(key);
        if effect == Effect::Quit {
            // Return focus to the origin pane, as a composer sidecar would.
            let _ = rex.focus(&args.origin);
            return Ok(());
        }
        if let Err(e) = apply(effect, app, args, rex, bm_path.as_deref()) {
            app.status = format!("{e:#}");
        }
    }
}

fn apply(
    effect: Effect,
    app: &mut App,
    args: &Args,
    rex: &Rex,
    bm_path: Option<&std::path::Path>,
) -> Result<()> {
    match effect {
        Effect::None | Effect::Quit => {}
        Effect::Jump => {
            rex.focus(&args.origin)?;
            app.status = "focused the origin pane".into();
        }
        Effect::BookmarksChanged => {
            if let Some(p) = bm_path {
                bookmarks::save(p, &app.bookmarks)?;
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
            };
            if text.is_none() {
                app.status = "no output available; Enter then Tab for a live capture".into();
            }
            copy(app, text, args)?;
        }
        Effect::Rerun(cmd) => match rex.pane_state(&args.origin)? {
            PaneState::Idle => {
                rex.type_line(&args.origin, &cmd)?;
                app.status = format!("typed into the origin pane: {cmd}");
            }
            PaneState::Busy(why) => bail!("not re-running: {why}"),
        },
        Effect::LoadLive => {
            let Some((id, cmd)) = app.selected_entry().map(|e| (e.id.clone(), e.cmd.clone()))
            else {
                return Ok(());
            };
            let lines = rex
                .capture(&args.origin, "text")
                .map_err(|e| format!("{e:#}"))
                .and_then(|cap| {
                    slice::slice_after_command(&cap, &cmd)
                        .map(|l| l.into_iter().map(str::to_owned).collect())
                        .ok_or_else(|| "command not found in scrollback (scrolled out, alternate screen, or unrecognised prompt)".to_string())
                });
            app.live = Some(Live {
                entry_id: id,
                lines,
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
