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
    let area = f.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    let head_h: u16 = if area.height < 4 { 0 } else { 1 };
    let foot_h: u16 = if area.height < 6 {
        0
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
    if width >= 60 && !view.tail_note.is_empty() {
        spans.push(Span::styled(
            format!("  {}", view.tail_note),
            Style::new().dark_gray(),
        ));
    }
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
    let show_preview = area.height >= 10 && area.width >= 44;
    let now = now_secs();
    let items: Vec<ListItem> = vis
        .iter()
        .map(|&i| {
            item(
                &app.entries[i],
                app.bookmarks.contains(&app.entries[i].id),
                now,
                area.width,
                show_preview,
            )
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(app.selected));
    let list = List::new(items).highlight_style(Style::new().bg(Color::Indexed(238)));
    f.render_stateful_widget(list, area, &mut state);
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
        truncate_str(&e.cmd, cmd_budget)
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

    let cwd_raw = e.cwd.as_deref().unwrap_or("?");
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
    let title = truncate_str(&format!(" {} · {label} ", e.cmd), area.width as usize);
    let block = Block::new().borders(Borders::TOP).title(title);
    let inner_h = block.inner(area).height as usize;
    let max = lines.len().saturating_sub(inner_h);
    app.scroll = app.scroll.min(max);
    let text: Vec<Line> = lines.into_iter().map(Line::raw).collect();
    f.render_widget(
        Paragraph::new(text)
            .block(block)
            .wrap(Wrap { trim: false })
            .scroll((app.scroll as u16, 0)),
        area,
    );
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
            let (cmd, cwd) = app
                .selected_entry()
                .map(|e| {
                    (
                        e.cmd.clone(),
                        e.cwd.clone().unwrap_or_else(|| "unknown".into()),
                    )
                })
                .unwrap_or_default();
            if height <= 1 {
                let msg = truncate_str(
                    &format!("Re-run `{cmd}`? y/Enter confirm · Esc cancel"),
                    width as usize,
                );
                return Paragraph::new(Line::styled(msg, Style::new().yellow().bold()));
            }
            if height == 2 {
                return Paragraph::new(vec![
                    Line::styled(
                        truncate_str(
                            &format!("Re-run `{cmd}` in current dir ({cwd})?"),
                            width as usize,
                        ),
                        Style::new().yellow().bold(),
                    ),
                    Line::raw("y/Enter confirm · any other key cancel"),
                ]);
            }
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

fn truncate_str(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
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
        use ratatui::{Terminal, backend::TestBackend};
        let backend = TestBackend::new(width, height);
        let mut term = Terminal::new(backend).unwrap();
        let view = View {
            origin: "pane:01a20c08-8af6",
            tail_note: "tailing live",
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
}
