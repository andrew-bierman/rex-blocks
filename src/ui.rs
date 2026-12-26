//! Drawing. Reads state from [`App`]; owns no state of its own.

use std::ops::Range;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};

use unicode_segmentation::UnicodeSegmentation;

use crate::app::{App, Mode, Source, Wrapped};
use crate::ledger::{Actor, Entry};

pub struct View<'a> {
    pub origin: &'a str,
    pub tail_note: &'a str,
    pub ledger_path: &'a Path,
    pub ledger_exists: bool,
}

const PREVIEW_LINES: usize = 2;

pub fn draw(f: &mut Frame, app: &mut App, view: &View) {
    let area = f.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    let head_h: u16 = if area.height < 4 { 0 } else { 1 };
    // The re-run prompt and status messages exist only in the footer, so a
    // short pane gives up a body row for them instead of hiding them.
    let must_show = app.mode == Mode::ConfirmRerun || !app.status.is_empty();
    let foot_h: u16 = if app.mode == Mode::ConfirmRerun && area.height >= 6 {
        // As tall as the prompt needs, keeping one body row.
        let need = confirm_rows(app, area.width as usize, usize::MAX).len();
        need.min((area.height - head_h - 1) as usize) as u16
    } else if area.height < 6 {
        u16::from(must_show && area.height >= 2)
    } else if area.height < 10 {
        1
    } else if area.height < 14 {
        2
    } else {
        4
    };
    let [head, body, foot] = Layout::vertical([
        Constraint::Length(head_h),
        Constraint::Fill(1),
        Constraint::Length(foot_h),
    ])
    .areas(area);
    if head.height > 0 {
        f.render_widget(header(app, view, head.width), head);
    }
    let shown = if app.mode == Mode::ConfirmRerun {
        app.confirm_from
    } else {
        app.mode
    };
    if body.height > 0 {
        match shown {
            Mode::Detail => detail(f, app, body),
            _ => list(f, app, body, view),
        }
    }
    if foot.height > 0 {
        f.render_widget(footer(app, foot.width, foot.height), foot);
    }
}

fn header<'a>(app: &mut App, view: &View, width: u16) -> Paragraph<'a> {
    let shown = app.visible().len();
    let mut spans = vec![
        Span::styled(" blocks ", Style::new().bold().reversed()),
        Span::raw(format!(
            " {} {shown}/{} ",
            short(view.origin),
            app.entries.len()
        )),
    ];
    for (on, label) in [
        (app.filters.failed, "[failed]"),
        (app.filters.agent, "[agent]"),
        (app.filters.bookmarked, "[starred]"),
    ] {
        if on {
            spans.push(Span::styled(format!("{label} "), Style::new().yellow()));
        }
    }
    if !app.query.is_empty() || app.mode == Mode::Search {
        spans.push(Span::styled(format!("/{}", app.query), Style::new().cyan()));
    }
    // Warnings first: the ledger path is long and would push them off the edge.
    for note in app.notes() {
        spans.push(Span::styled(format!("  {note}"), Style::new().yellow()));
    }
    if width >= 60 && !view.tail_note.is_empty() {
        spans.push(Span::styled(
            format!("  {}", view.tail_note),
            Style::new().dark_gray(),
        ));
    }
    Paragraph::new(Line::from(spans))
}

pub fn empty_message(app: &App, ledger_path: &Path, ledger_exists: bool) -> String {
    if app.entries.is_empty() && app.skipped > 0 {
        "No readable commands for this pane. The ledger has lines this version cannot read (see header).".into()
    } else if app.entries.is_empty() && !ledger_exists {
        format!(
            "No ledger found at {}.\n\nInstall and enable the rex-ledger shell hook (or pass --ledger PATH) so commands are recorded.\nWaiting for the ledger... Press q to close.",
            ledger_path.display()
        )
    } else if app.entries.is_empty() {
        "No commands recorded for this pane yet.\nRun a command in the origin pane, or press q to close.".into()
    } else {
        "No blocks match the current filters.".into()
    }
}

fn list(f: &mut Frame, app: &mut App, area: Rect, view: &View) {
    let vis = app.visible();
    if vis.is_empty() {
        let msg = empty_message(app, view.ledger_path, view.ledger_exists);
        f.render_widget(Paragraph::new(msg).wrap(Wrap { trim: true }), area);
        return;
    }
    let show_preview = area.height >= 10 && area.width >= 44;
    let now = now_secs();
    let row = |&i: &usize| {
        item(
            &app.entries[i],
            app.bookmarks.contains(&app.entries[i].id),
            now,
            area.width,
            show_preview,
        )
    };
    // Keep the view where it was, but never scrolled past the point where the last rows
    // fill the pane (after a filter, a resize or dropped entries).
    let mut free = area.height as usize;
    let fits = vis.iter().rev().map(row).take_while(|i| {
        let fits = i.height() <= free;
        free = free.saturating_sub(i.height());
        fits
    });
    let last_offset = vis.len() - fits.count().max(1);
    // Build only the rows that can be on screen: doing it for all 20,000 on every frame
    // made each key take a noticeable time. An item is at least two rows high, so
    // `most` of them always reach past the bottom of the pane.
    let most = area.height as usize / 2 + 1;
    let selected = app.selected.min(vis.len() - 1);
    let start = app
        .list_offset
        .min(last_offset)
        .min(selected)
        .max(selected.saturating_sub(most));
    let end = (start.max(selected) + most).min(vis.len());
    let items: Vec<ListItem> = vis[start..end].iter().map(row).collect();
    let mut state = ListState::default().with_selected(Some(selected - start));
    let list = List::new(items).highlight_style(Style::new().bg(Color::Indexed(238)));
    f.render_stateful_widget(list, area, &mut state);
    app.list_offset = start + state.offset();
}

fn item(e: &Entry, starred: bool, now: f64, width: u16, show_preview: bool) -> ListItem<'static> {
    let (glyph, color) = match e.exit {
        Some(0) => ("✓".to_string(), Color::Green),
        Some(c) => (format!("✗{c}"), Color::Red),
        None if e.end.is_none() => ("…".to_string(), Color::Yellow),
        None => ("?".to_string(), Color::DarkGray),
    };
    let w = width as usize;
    let prefix_w = 2 + glyph.chars().count() + 1;
    let agent_tag = if e.actor == Actor::Agent && w >= 28 {
        "  [agent]"
    } else if e.actor == Actor::Agent && w >= 20 {
        " [a]"
    } else {
        ""
    };
    let cmd_budget = w.saturating_sub(prefix_w + agent_tag.chars().count());
    let cmd_text = if cmd_budget == 0 {
        String::new()
    } else {
        truncate_str(&one_line(&e.cmd), cmd_budget)
    };
    let mut l1 = vec![
        Span::styled(if starred { "★ " } else { "  " }, Style::new().yellow()),
        Span::styled(glyph, Style::new().fg(color).bold()),
        Span::raw(" "),
        Span::styled(cmd_text, Style::new().bold()),
    ];
    if !agent_tag.is_empty() {
        l1.push(Span::styled(agent_tag, Style::new().cyan()));
    }

    let mut tail_parts = Vec::new();
    if let Some(d) = e.duration() {
        tail_parts.push(fmt_duration(d));
    }
    tail_parts.push(fmt_age(now - e.ts));
    let tail = tail_parts.join(" · ");

    let cwd_raw = &one_line(e.cwd.as_deref().unwrap_or("?"));
    let indent_w = if w < 24 { 2 } else { 4 };
    let indent = " ".repeat(indent_w);
    let meta_line = if w < 20 {
        truncate_str(&format!("{indent}{tail}"), w)
    } else {
        let fixed_w = indent_w + 3 + tail.chars().count();
        let cwd_budget = w.saturating_sub(fixed_w);
        if cwd_budget >= 3 {
            let cwd = truncate_str(cwd_raw, cwd_budget);
            format!("{indent}{cwd} · {tail}")
        } else {
            truncate_str(&format!("{indent}{tail}"), w)
        }
    };

    let mut lines = vec![
        Line::from(l1),
        Line::styled(meta_line, Style::new().dark_gray()),
    ];
    if show_preview && let Some(s) = &e.snippet {
        let preview_budget = w.saturating_sub(6);
        for l in s
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(PREVIEW_LINES)
        {
            let clipped = truncate_str(l, preview_budget);
            lines.push(Line::styled(
                format!("    │ {clipped}"),
                Style::new().dark_gray(),
            ));
        }
    }
    if show_preview {
        lines.push(Line::raw(""));
    }
    ListItem::new(lines)
}

fn detail(f: &mut Frame, app: &mut App, area: Rect) {
    let source = app.source;
    let Some(e) = app.selected_entry().cloned() else {
        return;
    };
    let repeated = app
        .live
        .as_ref()
        .is_some_and(|l| l.entry_id == e.id && l.repeated);
    let label = match source {
        Source::Live if repeated => {
            "live capture (heuristic; command ran more than once, showing the last)"
        }
        Source::Snippet if e.snippet_truncated => "ledger snippet (truncated)",
        Source::Snippet => "ledger snippet",
        Source::Live => "live capture (heuristic: sliced from pane scrollback)",
    };
    // Shorten the command, not the label: it says how far to trust the output.
    let width = area.width as usize;
    let short_label = match source {
        Source::Live => "heuristic",
        Source::Snippet if e.snippet_truncated => "truncated",
        Source::Snippet => "snippet",
    };
    let cmd = one_line(&e.cmd);
    let title = [label, short_label]
        .iter()
        .find_map(|label| {
            let post = format!(" · {label} ");
            let room = width.checked_sub(1 + Span::raw(post.as_str()).width())?;
            (room >= 8).then(|| format!(" {}{post}", truncate_str(&cmd, room)))
        })
        .unwrap_or_else(|| truncate_str(&format!(" {cmd} · {short_label} "), width));
    let block = Block::new().borders(Borders::TOP).title(title);
    let inner = block.inner(area);
    let inner_h = inner.height as usize;
    // Wrap here and draw only the window. Letting the widget wrap would make
    // `scroll` count rows this code cannot see (the end of long lines was
    // unreachable) and its offset is a u16, which a long capture overflows.
    let text = detail_window(app, &e.id, inner.width as usize, inner_h);
    f.render_widget(Paragraph::new(text).block(block), area);
}

/// The rows of the open block that are on screen. Clamps `app.scroll`.
fn detail_window(app: &mut App, id: &str, width: usize, height: usize) -> Vec<Line<'static>> {
    if app.source == Source::Live
        && let Some(live) = app.live.as_mut().filter(|l| l.entry_id == id)
        && let Ok(lines) = &live.lines
        && !lines.is_empty()
    {
        if live.wrapped.as_ref().is_none_or(|w| w.width != width) {
            let rows = wrap_all(lines, width);
            live.wrapped = Some(Wrapped { width, rows });
        }
        let rows = live.wrapped.as_ref().map_or(&[][..], |w| &w.rows);
        return window(lines, rows, &mut app.scroll, height);
    }
    // A snippet (at most `SNIPPET_MAX`) or a one-line message.
    let lines = app.detail_lines();
    window(&lines, &wrap_all(&lines, width), &mut app.scroll, height)
}

fn window(
    lines: &[String],
    rows: &[(usize, Range<usize>)],
    scroll: &mut usize,
    height: usize,
) -> Vec<Line<'static>> {
    *scroll = (*scroll).min(rows.len().saturating_sub(height));
    rows.iter()
        .skip(*scroll)
        .take(height)
        .map(|(line, bytes)| Line::raw(lines[*line][bytes.clone()].to_owned()))
        .collect()
}

fn wrap_all(lines: &[String], width: usize) -> Vec<(usize, Range<usize>)> {
    let mut rows = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut start = 0;
        for row in wrap_rows(line, width) {
            rows.push((i, start..start + row.len()));
            start += row.len();
        }
    }
    rows
}

/// Split one line into rows at most `width` terminal columns wide (hard wrap,
/// as a terminal does). An empty line is one empty row. Measured per grapheme, as
/// ratatui draws: `⚠️` is two characters of width 1 and 0 but takes two columns, and a
/// row that comes out too wide would lose its end without a trace.
fn wrap_rows(line: &str, width: usize) -> Vec<&str> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let (mut start, mut cols) = (0, 0);
    for (i, g) in line.grapheme_indices(true) {
        let w = Span::raw(g).width();
        if cols + w > width && i > start {
            rows.push(&line[start..i]);
            (start, cols) = (i, 0);
        }
        cols += w;
    }
    rows.push(&line[start..]);
    rows
}

fn footer(app: &mut App, width: u16, height: u16) -> Paragraph<'static> {
    let compact = width < 64;
    let hints = match app.mode {
        Mode::Search => {
            if compact {
                "type filter · Enter keep · Esc clear"
            } else {
                "type to filter · Enter keep · Esc clear"
            }
        }
        Mode::ConfirmRerun => {
            let rows = confirm_rows(app, width as usize, height as usize);
            let bold = Style::new().yellow().bold();
            return Paragraph::new(
                rows.into_iter()
                    .map(|r| Line::styled(r, bold))
                    .collect::<Vec<_>>(),
            );
        }
        Mode::Detail => {
            if compact {
                "j/k scroll · Tab src · y/Y copy · r run · b star · Esc · q"
            } else {
                "j/k scroll · Tab snippet/live · y copy output · Y copy cmd · r re-run · b star · o jump · Esc back · q quit"
            }
        }
        Mode::List => {
            if compact {
                "j/k · Enter · / search · f/a/m filter · y/Y · r · b · o · q"
            } else {
                "j/k move · Enter expand · / search · f failed · a agent · m starred · y/Y copy · r re-run · b star · o jump · q quit"
            }
        }
    };

    if height <= 1 {
        let line = if app.status.is_empty() {
            Line::styled(
                truncate_str(hints, width as usize),
                Style::new().dark_gray(),
            )
        } else {
            Line::styled(
                truncate_str(&app.status, width as usize),
                Style::new().add_modifier(Modifier::ITALIC),
            )
        };
        return Paragraph::new(line);
    }

    if height == 2 {
        return Paragraph::new(vec![
            Line::styled(
                truncate_str(&app.status, width as usize),
                Style::new().add_modifier(Modifier::ITALIC),
            ),
            Line::styled(
                truncate_str(hints, width as usize),
                Style::new().dark_gray(),
            ),
        ]);
    }

    Paragraph::new(vec![
        Line::styled(
            app.status.clone(),
            Style::new().add_modifier(Modifier::ITALIC),
        ),
        Line::styled(hints, Style::new().dark_gray()),
    ])
    .wrap(Wrap { trim: true })
}

/// The re-run prompt in at most `height` rows. What must survive a small pane
/// comes first: how to answer, then the command. A command that does not fit
/// loses its middle, marked, so its end (`; rm -rf x`) is never hidden silently.
fn confirm_rows(app: &App, width: usize, height: usize) -> Vec<String> {
    let (cmd, cwd) = app
        .pending_rerun
        .clone()
        .map(|(cmd, cwd)| (cmd, one_line(&cwd.unwrap_or_else(|| "unknown".into()))))
        .unwrap_or_default();
    let fit = |pre: &str, post: &str, cols: usize| {
        let room = cols.saturating_sub(Span::raw(format!("{pre}{post}")).width());
        format!("{pre}{}{post}", cut_middle(&cmd, room))
    };
    if height <= 1 {
        let post = if width >= 40 {
            "`? y/Enter · Esc"
        } else {
            "`? y/Esc"
        };
        return vec![truncate_str(&fit("Re-run `", post, width), width)];
    }
    let mut rows = vec![truncate_str(
        "y/Enter confirm · any other key cancel",
        width,
    )];
    let left = height - 1;
    let question = format!("Re-run `{cmd}` in the origin pane?");
    let mut asked: Vec<String> = wrap_rows(&question, width)
        .into_iter()
        .map(str::to_owned)
        .collect();
    if asked.len() > left {
        // A wide character that does not fit at the end of a row leaves a column empty,
        // so what fits by total width can still need one row too many.
        for cols in (1..=width.saturating_mul(left)).rev() {
            let short = fit("Re-run `", "`?", cols);
            asked = wrap_rows(&short, width)
                .into_iter()
                .map(str::to_owned)
                .collect();
            if asked.len() <= left {
                break;
            }
        }
        asked.truncate(left);
    }
    rows.append(&mut asked);
    let note = format!(
        "Runs in the pane's CURRENT directory, not the recorded one ({cwd}); \
         any text already typed at the prompt is cleared first."
    );
    rows.extend(wrap_rows(&note, width).into_iter().map(str::to_owned));
    rows.truncate(height);
    rows
}

/// `s` in at most `max` columns, dropping the middle and saying how much.
fn cut_middle(s: &str, max: usize) -> String {
    if Span::raw(s).width() <= max {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
    let cols = |cs: &[char]| Span::raw(cs.iter().collect::<String>()).width();
    let build = |keep: usize| {
        let (head, tail) = (keep.div_ceil(2), keep / 2);
        let hidden = chars.len() - keep;
        (
            chars[..head].iter().collect::<String>(),
            chars[chars.len() - tail..].iter().collect::<String>(),
            if max >= 30 {
                format!("…[{hidden} hidden]…")
            } else {
                "…".into()
            },
        )
    };
    let mut keep = chars.len().saturating_sub(1).min(max);
    while keep > 0 {
        let (head, tail, mark) = build(keep);
        let all: Vec<char> = format!("{head}{mark}{tail}").chars().collect();
        if cols(&all) <= max {
            return all.into_iter().collect();
        }
        keep -= 1;
    }
    "…".into()
}

/// `s` with control characters as visible symbols: drawn raw they vanish, and
/// `echo a⏎rm b` would read as `echo arm b`. Zero-width and bidirectional characters
/// become `�` for the same reason.
fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' => '⏎',
            '\0'..='\x1f' => char::from_u32(0x2400 + c as u32).unwrap_or('�'),
            c if crate::ledger::is_unsafe_char(c) => '�',
            c => c,
        })
        .collect()
}

/// `s` in at most `max` terminal columns, ending in `…` when it was cut.
fn truncate_str(s: &str, max: usize) -> String {
    let mut cols = 0;
    // Byte length of the longest prefix that leaves a column for the `…`.
    let mut keep = 0;
    for (i, g) in s.grapheme_indices(true) {
        cols += Span::raw(g).width();
        if cols > max {
            let mark = if max == 0 { "" } else { "…" };
            return format!("{}{mark}", &s[..keep]);
        }
        if cols < max {
            keep = i + g.len();
        }
    }
    s.to_string()
}

fn short(id: &str) -> String {
    let tail = id.rsplit(':').next().unwrap_or(id);
    tail.chars().take(8).collect()
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn fmt_duration(s: f64) -> String {
    // Thresholds sit where the rounded text would tip over ("1000ms", "60.0s").
    if s < 0.9995 {
        format!("{:.0}ms", s * 1000.0)
    } else if s < 59.95 {
        format!("{s:.1}s")
    } else {
        let s = s.round() as u64;
        format!("{}m{:02}s", s / 60, s % 60)
    }
}

fn fmt_age(s: f64) -> String {
    let s = s.max(0.0) as u64;
    match s {
        0..=59 => format!("{s}s ago"),
        60..=3599 => format!("{}m ago", s / 60),
        3600..=86399 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_ages_read_naturally() {
        assert_eq!(fmt_duration(0.2), "200ms");
        assert_eq!(fmt_duration(4.54), "4.5s");
        assert_eq!(fmt_duration(125.0), "2m05s");
        assert_eq!(fmt_duration(0.9996), "1.0s");
        assert_eq!(fmt_duration(59.96), "1m00s");
        assert_eq!(fmt_age(-5.0), "0s ago");
        assert_eq!(fmt_age(86400.0), "1d ago");
        assert_eq!(fmt_age(30.0), "30s ago");
        assert_eq!(fmt_age(7300.0), "2h ago");
    }

    #[test]
    fn the_confirm_prompt_shows_a_recorded_directory_without_hidden_or_reordering_text() {
        let mut app = App::new(Default::default());
        app.pending_rerun = Some(("ls".into(), Some("/tmp/a\u{202e}b\u{200b}c\nd".into())));
        let text = confirm_rows(&app, 200, usize::MAX).join(" | ");
        assert!(!text.chars().any(crate::ledger::is_unsafe_char), "{text:?}");
        assert!(
            text.contains("/tmp/a\u{fffd}b\u{fffd}c\u{23ce}d"),
            "{text:?}"
        );
    }

    #[test]
    fn short_id_uses_tail_of_uuid() {
        assert_eq!(short("block:01a20c08-8af6"), "01a20c08");
    }

    #[test]
    fn empty_message_distinguishes_missing_ledger_empty_pane_and_skipped() {
        let p = Path::new("/tmp/missing-rex-ledger");
        let mut app = App::new(Default::default());
        let missing = empty_message(&app, p, false);
        assert!(missing.contains("No ledger found at /tmp/missing-rex-ledger"));
        assert!(missing.contains("Press q to close"));

        let empty_existing = empty_message(&app, p, true);
        assert!(empty_existing.contains("No commands recorded for this pane yet"));
        assert!(empty_existing.contains("press q to close"));

        app.skipped = 2;
        let unreadable = empty_message(&app, p, true);
        assert!(unreadable.contains("No readable commands for this pane"));
    }

    #[test]
    fn empty_missing_ledger_renders_helpful_message() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = App::new(Default::default());
        let backend = TestBackend::new(80, 20);
        let mut term = Terminal::new(backend).unwrap();
        let view = View {
            origin: "pane:01a20c08-8af6",
            tail_note: "/home/u/.local/share/rex-ledger (polling)",
            ledger_path: Path::new("/home/u/.local/share/rex-ledger"),
            ledger_exists: false,
        };
        term.draw(|f| draw(f, &mut app, &view)).unwrap();
        let buf = term.backend().buffer().clone();
        let out: String = (0..20)
            .map(|y| (0..80).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(out.contains("blocks"), "missing header:\n{out}");
        assert!(
            out.contains("No ledger found at /home/u/.local/share/rex-ledger"),
            "missing empty message:\n{out}"
        );
        assert!(
            out.contains("rex-ledger shell hook"),
            "missing hook hint:\n{out}"
        );
        assert!(
            out.contains("Press q to close"),
            "missing close hint:\n{out}"
        );
        assert!(out.contains("j/k move"), "missing footer:\n{out}");
    }

    #[test]
    fn empty_existing_ledger_renders_helpful_message() {
        let mut app = App::new(Default::default());
        let out = render_text(&mut app, 80, 20);
        assert!(out.contains("blocks"), "missing header:\n{out}");
        assert!(
            out.contains("No commands recorded for this pane yet"),
            "missing empty message:\n{out}"
        );
        assert!(
            out.contains("press q to close"),
            "missing close hint:\n{out}"
        );
        assert!(out.contains("j/k move"), "missing footer:\n{out}");
    }

    fn sample_app() -> App {
        let mut app = App::new(Default::default());
        app.push(vec![Entry {
            id: "1".into(),
            ts: now_secs() - 15.0,
            end: Some(now_secs() - 14.5),
            exit: Some(0),
            cwd: Some("/Users/andrew/Code/very/long/project/directory/path".into()),
            cmd: "cargo test --workspace --all-targets --locked -- --nocapture".into(),
            host: None,
            session: None,
            block: "b1".into(),
            actor: Actor::Agent,
            snippet: Some("line one of output\nline two of output\nline three".into()),
            snippet_truncated: false,
            cmd_truncated: false,
        }]);
        app
    }

    fn render_text(app: &mut App, width: u16, height: u16) -> String {
        render_with(app, width, height, "tailing live")
    }

    #[test]
    fn drawing_only_nearby_rows_shows_what_drawing_all_of_them_would() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = App::new(Default::default());
        app.push(
            (0..60)
                .map(|i| {
                    // Two to five rows high, so offsets cannot be guessed from the index.
                    let snippet = ["", "one", "one\\ntwo"][i % 3];
                    let l = format!(
                        r#"{{"ts":{i},"cmd":"cmd-{i}","rex_block":"b","snippet":"{snippet}"}}"#
                    );
                    crate::ledger::parse_line(&l).unwrap()
                })
                .collect(),
        );
        let mut offset = 0;
        // Jumps, single steps and resizes, each starting from the offset the last one left.
        for step in 0..600_usize {
            app.selected = match step % 7 {
                0 => step * 37 % 60,
                1 | 2 => app.selected.saturating_sub(1),
                _ => (app.selected + 1).min(59),
            };
            let height = [1, 2, 3, 9, 10, 13, 24, 200][step / 5 % 8];
            let area = Rect::new(0, 0, 50, height);
            let view = View {
                origin: "",
                tail_note: "",
                ledger_path: Path::new(""),
                ledger_exists: true,
            };
            let mut term = Terminal::new(TestBackend::new(50, height)).unwrap();
            term.draw(|f| list(f, &mut app, area, &view)).unwrap();
            let got = term.backend().buffer().clone();

            let items: Vec<ListItem> = app
                .entries
                .iter()
                .map(|e| item(e, false, now_secs(), 50, height >= 10))
                .collect();
            let mut free = height as usize;
            let fits = items
                .iter()
                .rev()
                .take_while(|i| {
                    let fits = i.height() <= free;
                    free = free.saturating_sub(i.height());
                    fits
                })
                .count();
            let mut state = ListState::default()
                .with_offset(offset.min(items.len() - fits.max(1)))
                .with_selected(Some(app.selected));
            let all = List::new(items).highlight_style(Style::new().bg(Color::Indexed(238)));
            let mut term = Terminal::new(TestBackend::new(50, height)).unwrap();
            term.draw(|f| f.render_stateful_widget(all, area, &mut state))
                .unwrap();
            offset = state.offset();
            assert_eq!(app.list_offset, offset, "step {step}, height {height}");
            assert_eq!(&got, term.backend().buffer(), "step {step}");
        }
    }

    fn render_with(app: &mut App, width: u16, height: u16, tail_note: &str) -> String {
        use ratatui::{Terminal, backend::TestBackend};
        let backend = TestBackend::new(width, height);
        let mut term = Terminal::new(backend).unwrap();
        let view = View {
            origin: "pane:01a20c08-8af6",
            tail_note,
            ledger_path: Path::new("/nonexistent/ledger.jsonl"),
            ledger_exists: true,
        };
        term.draw(|f| draw(f, app, &view)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn narrow_short_pane_adapts_header_list_and_footer() {
        let mut app = sample_app();
        app.filters.failed = false;
        let out = render_text(&mut app, 36, 10);
        // Header omits tail_note on < 60 cols
        assert!(!out.contains("tailing live"));
        assert!(out.contains("blocks"));
        // Preview lines omitted when width < 44
        assert!(!out.contains("│ line one"));
        // Long command and cwd are truncated with ellipsis
        assert!(out.contains('…'));
        // Compact footer on < 64 cols
        assert!(out.contains("j/k · Enter"));
    }

    #[test]
    fn wide_pane_shows_tail_note_preview_and_full_footer() {
        let mut app = sample_app();
        let out = render_text(&mut app, 100, 30);
        assert!(out.contains("tailing live"));
        assert!(out.contains("│ line one of output"));
        assert!(out.contains("j/k move · Enter expand"));
    }

    #[test]
    fn detail_mode_wraps_output_and_truncates_title_on_narrow_pane() {
        let mut app = sample_app();
        app.mode = Mode::Detail;
        let out = render_text(&mut app, 36, 10);
        assert!(out.contains('…'));
        assert!(out.contains("line one of output"));
    }

    #[test]
    fn a_live_capture_is_wrapped_again_after_a_resize_or_a_new_capture() {
        let mut app = sample_app();
        app.mode = Mode::Detail;
        app.source = Source::Live;
        let id = app.selected_entry().unwrap().id.clone();
        let live = |text: &str| {
            Some(crate::app::Live {
                entry_id: id.clone(),
                lines: Ok(vec![text.to_owned(), "last".into()]),
                repeated: false,
                wrapped: None,
            })
        };
        let line = format!("{}END", "界".repeat(30));
        app.live = live(&line);
        for w in [100, 36, 50, 100] {
            // The second cell of a wide character is drawn as a space.
            let out: String = render_text(&mut app, w, 20).replace([' ', '\n'], "");
            assert!(out.contains(&format!("{line}last")), "{w}: {out}");
        }
        app.live = live("fresh");
        let out = render_text(&mut app, 100, 20);
        assert!(out.contains("fresh") && !out.contains("END"), "{out}");
    }

    #[test]
    fn micro_panes_render_without_panics_or_underflow() {
        let mut app = sample_app();
        // 20x5: height < 6 hides footer, header still visible, body gets 4 rows
        let out_20x5 = render_text(&mut app, 20, 5);
        assert!(out_20x5.contains("blocks"));
        assert!(!out_20x5.contains("j/k"));

        // 16x4: width < 20 safe without underflow, footer hidden
        let out_16x4 = render_text(&mut app, 16, 4);
        assert!(out_16x4.contains("blocks"));
        assert!(!out_16x4.contains("j/k"));

        // 16x3: height < 4 hides header and footer so list/detail keeps all rows
        let out_16x3 = render_text(&mut app, 16, 3);
        assert!(!out_16x3.contains("blocks"));
        assert!(out_16x3.contains("cargo"));
    }

    fn press(app: &mut App, c: char) {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }

    #[test]
    fn rerun_prompt_and_status_are_shown_even_on_panes_too_short_for_a_footer() {
        let mut app = sample_app();
        press(&mut app, 'r');
        assert_eq!(app.mode, Mode::ConfirmRerun);
        // Without the prompt, the next Enter would run a command unannounced.
        for (w, h) in [(40, 5), (40, 3), (20, 2)] {
            let out = render_text(&mut app, w, h);
            assert!(out.contains("Re-run"), "{w}x{h}:\n{out}");
        }
        press(&mut app, 'n');
        let out = render_text(&mut app, 40, 5);
        assert!(out.contains("re-run cancelled"), "{out}");
        // The next key clears the status and the row goes back to the list.
        press(&mut app, 'k');
        assert!(!render_text(&mut app, 40, 5).contains("re-run cancelled"));
    }

    #[test]
    fn rerun_prompt_always_shows_how_to_answer_and_the_end_of_the_command() {
        let mut app = sample_app();
        app.entries[0].cmd = format!("{}; rm -rf ~/x", "echo aaaa ".repeat(41));
        press(&mut app, 'r');
        for (w, h) in [(50, 14), (80, 14), (80, 24), (60, 8), (100, 30), (40, 6)] {
            let out = render_text(&mut app, w, h);
            assert!(out.contains("y/Enter confirm"), "{w}x{h}:\n{out}");
            let joined: String = out.lines().map(|l| l.trim_end()).collect();
            assert!(joined.contains("rm -rf ~/x"), "{w}x{h}:\n{out}");
        }
        // Too small for all of it: the cut is marked, not silent.
        assert!(render_text(&mut app, 60, 6).contains("hidden]"));
        for (w, h) in [(60, 5), (24, 4), (20, 2), (3, 6), (1, 1)] {
            render_text(&mut app, w, h);
        }
    }

    #[test]
    fn rerun_prompt_names_the_pinned_command_not_the_current_selection() {
        let mut app = sample_app();
        press(&mut app, 'r');
        app.selected = 99;
        let out = render_text(&mut app, 100, 30);
        assert!(out.contains("Re-run `cargo test --workspace"), "{out}");
    }

    #[test]
    fn detail_scrolls_to_the_end_of_wrapped_output() {
        let mut app = sample_app();
        app.entries[0].snippet = Some(format!("{}END\nlast line", "x".repeat(400)));
        app.mode = Mode::Detail;
        let top = render_text(&mut app, 36, 10);
        assert!(top.contains("xxxx") && !top.contains("END"), "{top}");
        app.scroll = usize::MAX;
        let out = render_text(&mut app, 36, 10);
        assert!(out.contains("END") && out.contains("last line"), "{out}");
        // 400 x + END = 12 rows of 36, plus "last line"; 10 rows less header,
        // two footer rows and the title leave 6 for output.
        assert_eq!(app.scroll, 13 - 6);
    }

    #[test]
    fn detail_scroll_is_not_limited_to_u16_rows() {
        let mut app = sample_app();
        let text: Vec<String> = (0..70_000).map(|i| format!("row{i}")).collect();
        app.entries[0].snippet = Some(text.join("\n"));
        app.mode = Mode::Detail;
        app.scroll = usize::MAX;
        let out = render_text(&mut app, 36, 10);
        assert!(out.contains("row69999"), "{out}");
    }

    #[test]
    fn wrap_rows_counts_columns_not_chars() {
        assert_eq!(wrap_rows("", 5), [""]);
        assert_eq!(wrap_rows("abcdef", 3), ["abc", "def"]);
        assert_eq!(wrap_rows("abc", 3), ["abc"]);
        // Double-width characters take two columns each.
        assert_eq!(wrap_rows("界界界", 4), ["界界", "界"]);
        // Narrower than one character: still makes progress.
        assert_eq!(wrap_rows("界a", 1), ["界", "a"]);
        assert_eq!(wrap_rows("ab", 0), ["a", "b"]);
    }

    #[test]
    fn rerun_prompt_shows_all_of_a_command_with_emoji_or_marks_the_cut() {
        let mut app = sample_app();
        for wide in ["⚠️", "👩‍👩‍👧", "界", "e\u{301}"] {
            app.entries[0].cmd = format!("echo {} ok; rm -rf ~; echo done", wide.repeat(12));
            press(&mut app, 'r');
            for w in 20..60 {
                for h in [6, 8, 14] {
                    let out = render_text(&mut app, w, h);
                    let joined: String = out.split_whitespace().collect();
                    assert!(
                        joined.contains("rm-rf~;echodone`") || out.contains('…'),
                        "{wide} {w}x{h}:\n{out}"
                    );
                    assert!(joined.contains("done`"), "{wide} {w}x{h}: end lost\n{out}");
                }
            }
            press(&mut app, 'n');
        }
    }

    #[test]
    fn list_view_stays_put_until_the_selection_reaches_its_edge() {
        let mut app = App::new(Default::default());
        let row = |i: usize| format!(r#"{{"ts":{i},"cmd":"cmd{i:03}","rex_block":"b"}}"#);
        app.push(
            (0..100)
                .map(|i| crate::ledger::parse_line(&row(i)).unwrap())
                .collect(),
        );
        let shown = |app: &mut App| -> Vec<String> {
            render_text(app, 80, 20)
                .split_whitespace()
                .filter(|w| w.starts_with("cmd"))
                .map(str::to_owned)
                .collect()
        };
        let bottom = shown(&mut app);
        assert_eq!(bottom.last().unwrap(), "cmd099");
        press(&mut app, 'k');
        press(&mut app, 'k');
        assert_eq!(
            shown(&mut app),
            bottom,
            "moving inside the view scrolled it"
        );
        for _ in 0..30 {
            press(&mut app, 'k');
            shown(&mut app);
        }
        assert_eq!(shown(&mut app)[0], "cmd067", "selection is at the top edge");
        // Fewer rows than the old offset: the pane is still filled.
        app.query = "cmd00".into();
        app.set_bookmarks(Default::default()); // recomputes the visible rows
        assert_eq!(shown(&mut app).len(), bottom.len());
    }

    #[test]
    fn labels_survive_long_and_wide_commands() {
        let mut app = sample_app();
        app.entries[0].cmd = "界".repeat(200);
        app.entries[0].cwd = Some("/界".repeat(100));
        app.entries[0].actor = Actor::Agent;
        app.entries[0].snippet_truncated = true;
        let out = render_text(&mut app, 60, 14);
        assert!(out.contains("[agent]") && out.contains("ago"), "{out}");
        app.mode = Mode::Detail;
        assert!(render_text(&mut app, 80, 14).contains("ledger snippet (truncated)"));
        assert!(render_text(&mut app, 24, 10).contains("truncated"));
    }

    #[test]
    fn a_multi_line_command_is_not_shown_joined() {
        let mut app = sample_app();
        app.entries[0].cmd = "echo a\nrm b\u{1b}".into();
        assert!(render_text(&mut app, 80, 14).contains("echo a⏎rm b␛"));
        app.mode = Mode::Detail;
        assert!(render_text(&mut app, 80, 14).contains("echo a⏎rm b␛"));
    }

    #[test]
    fn invisible_and_bidirectional_characters_are_made_visible() {
        let shown = one_line("echo safe\u{202e} ;\u{200b}x\u{1f468}\u{200d}\u{1f469}");
        assert!(!shown.contains(['\u{202e}', '\u{200b}']), "{shown:?}");
        assert!(shown.contains("echo safe�"), "{shown:?}");
        // Joiners stay: they are part of the emoji.
        assert!(shown.contains('\u{200d}'), "{shown:?}");
    }

    #[test]
    fn truncate_str_counts_columns() {
        assert_eq!(truncate_str("abc", 3), "abc");
        assert_eq!(truncate_str("abcd", 3), "ab…");
        assert_eq!(truncate_str("界界", 4), "界界");
        assert_eq!(truncate_str("界界界", 4), "界…");
        assert_eq!(truncate_str("ab", 1), "…");
        assert_eq!(truncate_str("ab", 0), "");
    }

    #[test]
    fn header_warnings_come_before_the_long_ledger_path() {
        let mut app = sample_app();
        app.skipped = 3;
        let note = "/home/someone/.local/share/rex-ledger/commands (watching)";
        let out = render_with(&mut app, 70, 12, note);
        assert!(out.contains("3 lines skipped"), "{out}");
    }
}
