//! Drawing. Reads state from [`App`]; owns no state of its own.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};

use crate::app::{App, Mode, Source};
use crate::ledger::{Actor, Entry};

pub struct View<'a> {
    pub origin: &'a str,
    pub tail_note: &'a str,
    pub ledger_path: &'a Path,
    pub ledger_exists: bool,
}

const PREVIEW_LINES: usize = 2;

pub fn draw(f: &mut Frame, app: &mut App, view: &View) {
    let [head, body, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(4),
    ])
    .areas(f.area());
    f.render_widget(header(app, view), head);
    let shown = if app.mode == Mode::ConfirmRerun {
        app.confirm_from
    } else {
        app.mode
    };
    match shown {
        Mode::Detail => detail(f, app, body),
        _ => list(f, app, body, view),
    }
    f.render_widget(footer(app), foot);
}

fn header<'a>(app: &mut App, view: &View) -> Paragraph<'a> {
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
    spans.push(Span::styled(
        format!("  {}", view.tail_note),
        Style::new().dark_gray(),
    ));
    for note in app.notes() {
        spans.push(Span::styled(format!("  {note}"), Style::new().yellow()));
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
        f.render_widget(
            Paragraph::new(msg).dark_gray().wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let now = now_secs();
    let items: Vec<ListItem> = vis
        .iter()
        .map(|&i| {
            item(
                &app.entries[i],
                app.bookmarks.contains(&app.entries[i].id),
                now,
            )
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(app.selected));
    let list = List::new(items).highlight_style(Style::new().bg(Color::Indexed(238)));
    f.render_stateful_widget(list, area, &mut state);
}

fn item(e: &Entry, starred: bool, now: f64) -> ListItem<'static> {
    let (glyph, color) = match e.exit {
        Some(0) => ("✓".to_string(), Color::Green),
        Some(c) => (format!("✗{c}"), Color::Red),
        None if e.end.is_none() => ("…".to_string(), Color::Yellow),
        None => ("?".to_string(), Color::DarkGray),
    };
    let mut l1 = vec![
        Span::styled(if starred { "★ " } else { "  " }, Style::new().yellow()),
        Span::styled(glyph, Style::new().fg(color).bold()),
        Span::raw(" "),
        Span::styled(e.cmd.clone(), Style::new().bold()),
    ];
    if e.actor == Actor::Agent {
        l1.push(Span::styled("  [agent]", Style::new().cyan()));
    }
    let mut meta = vec![e.cwd.clone().unwrap_or_else(|| "?".into())];
    if let Some(d) = e.duration() {
        meta.push(fmt_duration(d));
    }
    meta.push(fmt_age(now - e.ts));
    let mut lines = vec![
        Line::from(l1),
        Line::styled(
            format!("    {}", meta.join(" · ")),
            Style::new().dark_gray(),
        ),
    ];
    if let Some(s) = &e.snippet {
        for l in s
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(PREVIEW_LINES)
        {
            lines.push(Line::styled(format!("    │ {l}"), Style::new().dark_gray()));
        }
    }
    lines.push(Line::raw(""));
    ListItem::new(lines)
}

fn detail(f: &mut Frame, app: &mut App, area: Rect) {
    let lines = app.detail_lines();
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
    let title = format!(" {} · {label} ", e.cmd);
    let block = Block::new().borders(Borders::TOP).title(title);
    let inner_h = block.inner(area).height as usize;
    let max = lines.len().saturating_sub(inner_h);
    app.scroll = app.scroll.min(max);
    let text: Vec<Line> = lines.into_iter().map(Line::raw).collect();
    f.render_widget(
        Paragraph::new(text)
            .block(block)
            .scroll((app.scroll as u16, 0)),
        area,
    );
}

fn footer(app: &mut App) -> Paragraph<'static> {
    let hints = match app.mode {
        Mode::Search => "type to filter · Enter keep · Esc clear".to_string(),
        Mode::ConfirmRerun => {
            let (cmd, cwd) = app
                .selected_entry()
                .map(|e| (e.cmd.clone(), e.cwd.clone().unwrap_or_else(|| "unknown".into())))
                .unwrap_or_default();
            return Paragraph::new(vec![
                Line::styled(format!("Re-run `{cmd}` in the origin pane?"), Style::new().yellow().bold()),
                Line::styled(
                    format!("It runs in the pane's CURRENT directory, not the recorded one ({cwd}); any text already typed at the prompt is cleared first."),
                    Style::new().yellow(),
                ),
                Line::raw("y/Enter confirm · any other key cancel"),
            ])
            .wrap(Wrap { trim: true });
        }
        Mode::Detail => "j/k scroll · Tab snippet/live · y copy output · Y copy cmd · r re-run · b star · o jump · Esc back · q quit".into(),
        Mode::List => "j/k move · Enter expand · / search · f failed · a agent · m starred · y/Y copy · r re-run · b star · o jump · q quit".into(),
    };
    Paragraph::new(vec![
        Line::styled(
            app.status.clone(),
            Style::new().add_modifier(Modifier::ITALIC),
        ),
        Line::styled(hints, Style::new().dark_gray()),
    ])
    .wrap(Wrap { trim: true })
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
    if s < 1.0 {
        format!("{:.0}ms", s * 1000.0)
    } else if s < 60.0 {
        format!("{s:.1}s")
    } else {
        format!("{}m{:02}s", s as u64 / 60, s as u64 % 60)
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
        assert_eq!(fmt_age(30.0), "30s ago");
        assert_eq!(fmt_age(7300.0), "2h ago");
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
}
