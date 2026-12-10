//! Rendering only. Nothing in this module performs I/O.

use std::collections::VecDeque;

use ratatui::Frame;
use ratatui::buffer::CellDiffOption;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Gauge, Paragraph, Wrap};

use crate::app::{AccountDialog, App, Playback};
use crate::stations::{STATIONS, grouped};

const ACCENT: Color = Color::Rgb(255, 173, 87);
const ACCENT_ALT: Color = Color::Rgb(255, 120, 170);
const COOL: Color = Color::Rgb(120, 214, 255);
const DIM: Color = Color::Rgb(125, 125, 140);
const GOOD: Color = Color::Rgb(140, 220, 140);
const BAD: Color = Color::Rgb(255, 120, 120);
const SELECTED_BG: Color = Color::Rgb(52, 36, 66);

/// Width of the wordmark line, in terminal cells. Used to reserve room for the
/// small tagline rendered on the right of the header.
const LOGO_WIDTH: u16 = 18;

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let outer = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(8),
        Constraint::Length(1),
    ])
    .split(area);
    let left_width = if area.width >= 86 { 31 } else { 25 };
    let columns =
        Layout::horizontal([Constraint::Length(left_width), Constraint::Min(24)]).split(outer[1]);

    draw_header(frame, outer[0]);
    draw_stations(frame, app, columns[0]);
    draw_now_playing(frame, app, columns[1]);
    draw_footer(frame, app, outer[2]);

    if app.show_help {
        draw_help(frame, area);
    }

    if app.account != AccountDialog::Closed {
        draw_account(frame, app, area);
    }
}

/// One-line product mark: a broadcasting dot with two waves on each side, then
/// the wordmark. Plain ASCII on purpose: the geometric-shape glyphs used for the
/// station markers had to go because Windows console fonts draw them as "?".
fn logo() -> Line<'static> {
    Line::from(vec![
        Span::raw(" "),
        Span::styled("((", Style::new().fg(ACCENT_ALT).bold()),
        Span::styled("o", Style::new().fg(ACCENT).bold()),
        Span::styled("))", Style::new().fg(ACCENT_ALT).bold()),
        Span::raw("  "),
        Span::styled("patate", Style::new().fg(ACCENT).bold()),
        Span::styled("\u{00b7}", Style::new().fg(DIM)),
        Span::styled("fip", Style::new().fg(ACCENT_ALT).bold()),
    ])
}

fn draw_header(frame: &mut Frame, area: Rect) {
    // Below this width the tagline would collide with the mark, so the logo
    // keeps the line to itself.
    if area.width < LOGO_WIDTH + 24 {
        frame.render_widget(Paragraph::new(logo()), area);
        return;
    }

    let columns =
        Layout::horizontal([Constraint::Length(LOGO_WIDTH), Constraint::Min(0)]).split(area);
    frame.render_widget(Paragraph::new(logo()), columns[0]);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "la patate douce \u{00b7} fip ",
            Style::new().fg(DIM).italic(),
        )))
        .alignment(Alignment::Right),
        columns[1],
    );
}

fn draw_stations(frame: &mut Frame, app: &App, area: Rect) {
    let inner_width = area.width.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = Vec::new();

    for (group, indexes) in grouped() {
        lines.push(Line::from(Span::styled(
            format!(" {group}"),
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        )));
        for index in indexes {
            let station = &STATIONS[index];
            let selected = index == app.selected;
            let playing = app.playing == Some(index);

            // ASCII only: the geometric triangles (U+25B6 / U+25B8) are missing
            // from the monospace fonts shipped with Windows consoles, which draw
            // them as "?" instead. The cursor and the on-air station are told
            // apart by colour, not by a second glyph.
            let marker = if playing || selected { ">" } else { " " };
            let suffix = if playing && app.playback == Playback::Paused {
                " (paused)"
            } else {
                ""
            };
            let text = format!(" {marker} {}{suffix}", station.name);
            let text = pad(&text, inner_width);

            let style = if selected {
                Style::new()
                    .bg(SELECTED_BG)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else if playing {
                Style::new().fg(GOOD)
            } else {
                Style::new().fg(Color::Gray)
            };
            lines.push(Line::from(Span::styled(text, style)));
        }
        lines.push(Line::default());
    }

    let block = Block::bordered()
        .title(Span::styled(" Stations ", Style::new().fg(ACCENT).bold()))
        .border_style(Style::new().fg(DIM));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_now_playing(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered()
        .title(Span::styled(
            " Now playing ",
            Style::new().fg(ACCENT_ALT).bold(),
        ))
        .border_style(Style::new().fg(DIM));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let parts = Layout::vertical([
        Constraint::Length(5),
        Constraint::Length(3),
        Constraint::Length(4),
        Constraint::Min(2),
    ])
    .split(inner);

    let station = app.station_of_track().or_else(|| app.current_station());
    let mut lines = Vec::new();
    if let Some(station) = station {
        lines.push(Line::from(Span::styled(
            format!("{}  ", station.name),
            Style::new().fg(ACCENT).bold(),
        )));
        lines.push(Line::from(Span::styled(
            station.tagline,
            Style::new().fg(DIM),
        )));
    }
    lines.push(Line::default());

    if let Some(track) = app.track.as_ref() {
        lines.push(Line::from(Span::styled(
            track.title.clone(),
            Style::new().fg(Color::White).bold(),
        )));
        let mut artist = vec![Span::styled(
            track.display_artist().to_string(),
            Style::new().fg(COOL),
        )];
        if let Some(album) = track.album.as_deref() {
            artist.push(Span::styled(
                format!("  \u{2014}  {album}"),
                Style::new().fg(DIM),
            ));
        }
        lines.push(Line::from(artist));
    } else {
        let placeholder = match (app.playing.is_some(), app.meta_note.as_deref()) {
            (true, Some(reason)) => {
                format!("Waiting for track information\u{2026} ({reason})")
            }
            (true, None) => "Waiting for track information\u{2026}".to_string(),
            _ => "Press Enter to tune in".to_string(),
        };
        lines.push(Line::from(Span::styled(
            placeholder,
            Style::new().fg(DIM).italic(),
        )));
        lines.push(Line::from(""));
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), parts[0]);

    draw_progress(frame, app, parts[1]);
    draw_status(frame, app, parts[2]);
    draw_recent(frame, &app.recent, parts[3]);
}

fn draw_progress(frame: &mut Frame, app: &App, area: Rect) {
    let duration = app.track.as_ref().and_then(|track| track.duration);
    let elapsed = app.elapsed();
    let ratio = match duration {
        Some(duration) if duration > 0 => (elapsed.as_secs_f64() / duration as f64).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let label = match duration {
        Some(duration) => format!("{} / {}", clock(elapsed.as_secs()), clock(duration as u64)),
        None => clock(elapsed.as_secs()),
    };
    let gauge = Gauge::default()
        .block(
            Block::bordered()
                .title(Span::styled(" On air ", Style::new().fg(DIM)))
                .border_style(Style::new().fg(DIM)),
        )
        .gauge_style(Style::new().fg(ACCENT_ALT).bg(Color::Rgb(30, 28, 36)))
        .ratio(ratio)
        .label(Span::styled(label, Style::new().fg(Color::White)));
    frame.render_widget(gauge, area);
}

fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    let (state, state_style) = match app.playback {
        Playback::Idle => ("stopped", Style::new().fg(DIM)),
        Playback::Playing => ("playing", Style::new().fg(GOOD)),
        Playback::Paused => ("paused", Style::new().fg(ACCENT)),
        Playback::Reconnecting => ("reconnecting", Style::new().fg(BAD)),
        Playback::Failed => ("audio error", Style::new().fg(BAD)),
    };

    let lastfm = if !app.lastfm_ready {
        Line::from(vec![
            Span::styled("Last.fm  ", Style::new().fg(DIM)),
            Span::styled("API secret missing", Style::new().fg(BAD)),
        ])
    } else if !app.lastfm_authenticated {
        Line::from(vec![
            Span::styled("Last.fm  ", Style::new().fg(DIM)),
            Span::styled("not signed in (a to sign in)", Style::new().fg(ACCENT)),
        ])
    } else if !app.scrobble_enabled {
        Line::from(vec![
            Span::styled("Last.fm  ", Style::new().fg(DIM)),
            Span::styled(
                format!(
                    "{} \u{00b7} scrobbling off (s)",
                    app.lastfm_user.as_deref().unwrap_or("signed in")
                ),
                Style::new().fg(ACCENT),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled("Last.fm  ", Style::new().fg(DIM)),
            Span::styled(
                format!(
                    "{} \u{00b7} scrobbling on \u{00b7} {} this session",
                    app.lastfm_user.as_deref().unwrap_or("signed in"),
                    app.scrobbled_count
                ),
                Style::new().fg(GOOD),
            ),
        ])
    };

    let volume = format!(
        "{} {:.0}%",
        meter((app.volume / 1.5) as f64, 10),
        app.volume * 100.0
    );
    let discord = if !app.discord_enabled {
        Line::from(vec![
            Span::styled("Discord  ", Style::new().fg(DIM)),
            Span::styled("off (d)", Style::new().fg(DIM)),
        ])
    } else if let Some(note) = app.discord_note.as_deref() {
        Line::from(vec![
            Span::styled("Discord  ", Style::new().fg(DIM)),
            Span::styled(note.to_string(), Style::new().fg(ACCENT)),
        ])
    } else if app.discord_online {
        Line::from(vec![
            Span::styled("Discord  ", Style::new().fg(DIM)),
            Span::styled("Rich Presence on", Style::new().fg(GOOD)),
        ])
    } else {
        Line::from(vec![
            Span::styled("Discord  ", Style::new().fg(DIM)),
            Span::styled("connecting\u{2026}", Style::new().fg(DIM)),
        ])
    };
    let lines = vec![
        Line::from(vec![
            Span::styled("Audio    ", Style::new().fg(DIM)),
            Span::styled(state, state_style),
            Span::styled("   Volume ", Style::new().fg(DIM)),
            Span::styled(volume, Style::new().fg(COOL)),
        ]),
        lastfm,
        discord,
        Line::from(Span::styled(
            truncate(&app.message, area.width.saturating_sub(2) as usize),
            Style::new().fg(Color::Gray),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_recent(frame: &mut Frame, recent: &VecDeque<String>, area: Rect) {
    let block = Block::bordered()
        .title(Span::styled(" Session ", Style::new().fg(DIM)))
        .border_style(Style::new().fg(DIM));
    // The list is pushed newest-first and kept far longer than a screen, so the
    // panel fills every row it is given and drops only the oldest airings.
    let visible = block.inner(area).height as usize;
    let lines: Vec<Line> = recent
        .iter()
        .take(visible)
        .map(|item| {
            Line::from(Span::styled(
                truncate(item, area.width.saturating_sub(2) as usize),
                Style::new().fg(Color::Gray),
            ))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block), area);
    // The renderer only writes the cells whose content differs from the last
    // frame, so a character the console kept in a cell this panel leaves blank
    // — the leftovers of an earlier session or of a child process, a console
    // that reflowed its buffer — would sit in the middle of the list forever.
    // The panel is cheap to repaint, so it asks for every one of its cells.
    force_repaint(frame, area);
}

/// Marks every cell of `area` as always changed, so the frame diff writes it
/// even when the panel itself did not change.
fn force_repaint(frame: &mut Frame, area: Rect) {
    let buffer = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buffer.cell_mut((x, y)) {
                cell.set_diff_option(CellDiffOption::AlwaysUpdate);
            }
        }
    }
}

/// Footer hints, widest first. A single full hint is 127 cells, wider than most
/// terminals, and the line is clipped rather than wrapped: the end of the list
/// (`? help`) would silently disappear. Pick the widest hint that fits instead,
/// and keep the complete list in the `?` popup.
const FOOTER_HINTS: &[&str] = &[
    " \u{2191}\u{2193} select \u{00b7} enter play \u{00b7} space pause \u{00b7} x stop \u{00b7} +/- or \u{2190}\u{2192} vol \u{00b7} m mute \u{00b7} s scrobble \u{00b7} a account \u{00b7} r refresh \u{00b7} w site \u{00b7} ? help ",
    " \u{2191}\u{2193} select \u{00b7} enter play \u{00b7} space pause \u{00b7} +/- vol \u{00b7} m mute \u{00b7} s scrobble \u{00b7} a account \u{00b7} ? help ",
    " \u{2191}\u{2193} select \u{00b7} enter play \u{00b7} space pause \u{00b7} \u{2190}\u{2192} vol \u{00b7} ? help ",
];

fn footer_hint(width: u16) -> &'static str {
    let width = width as usize;
    FOOTER_HINTS
        .iter()
        .find(|hint| hint.chars().count() <= width)
        .copied()
        .unwrap_or(FOOTER_HINTS[FOOTER_HINTS.len() - 1])
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let hint = if app.show_help {
        " esc close help "
    } else {
        footer_hint(area.width)
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(hint, Style::new().fg(DIM))))
            .alignment(Alignment::Center),
        area,
    );
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let width = area.width.saturating_sub(8).min(64);
    let height = 18.min(area.height.saturating_sub(2));
    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);

    let keys = [
        ("\u{2191} / k, \u{2193} / j", "move through stations"),
        ("enter", "play the selected station"),
        ("space", "pause / resume"),
        ("x", "stop playback"),
        ("+ / -, \u{2190} / \u{2192}", "volume (1% steps)"),
        ("m", "mute"),
        ("s", "toggle Last.fm scrobbling"),
        ("d", "toggle Discord Rich Presence"),
        ("r", "refresh track information"),
        ("w", "open the station website"),
        ("a", "Last.fm account: sign in or out"),
        ("esc / ctrl-c", "quit"),
    ];
    let mut lines = Vec::new();
    for (key, action) in keys {
        lines.push(Line::from(vec![
            Span::styled(format!(" {key:<18}"), Style::new().fg(ACCENT).bold()),
            Span::styled(action, Style::new().fg(Color::Gray)),
        ]));
    }
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        " Press a, then enter, to sign in to Last.fm in the player.",
        Style::new().fg(DIM),
    )));

    let block = Block::bordered()
        .title(Span::styled(" Keys ", Style::new().fg(ACCENT).bold()))
        .border_style(Style::new().fg(ACCENT));
    frame.render_widget(Paragraph::new(lines).block(block), popup);
}

fn draw_account(frame: &mut Frame, app: &App, area: Rect) {
    let width = area.width.saturating_sub(8).min(62);
    let inner = width.saturating_sub(4) as usize;

    let mut lines: Vec<Line> = Vec::new();
    match app.account {
        AccountDialog::Menu if !app.lastfm_ready => {
            let key_missing = !app.lastfm_key_present;
            let command = if key_missing {
                "patate-fip --set-lastfm-key"
            } else {
                "patate-fip --set-lastfm-secret"
            };
            let env = if key_missing {
                "LASTFM_API_KEY"
            } else {
                "LASTFM_API_SECRET"
            };
            lines.push(Line::from(Span::styled(
                if key_missing {
                    "The Last.fm API key is missing."
                } else {
                    "The Last.fm API secret is missing."
                },
                Style::new().fg(BAD),
            )));
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                format!("Store it with `{command}`, or set {env}."),
                Style::new().fg(Color::Gray),
            )));
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "No credentials ship with the player: see the README.",
                Style::new().fg(DIM),
            )));
            if !key_missing {
                let shown = if app.config.lastfm.api_key.is_empty() {
                    "(from LASTFM_API_KEY)"
                } else {
                    app.config.lastfm.api_key.as_str()
                };
                lines.push(Line::from(Span::styled(
                    truncate(shown, inner),
                    Style::new().fg(DIM),
                )));
            }
        }
        AccountDialog::Menu if app.lastfm_authenticated => {
            lines.push(Line::from(Span::styled(
                format!(
                    "Signed in as {}",
                    app.lastfm_user.as_deref().unwrap_or("(unknown user)")
                ),
                Style::new().fg(GOOD).bold(),
            )));
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(" enter  ", Style::new().fg(ACCENT)),
                Span::styled("sign out", Style::new().fg(Color::Gray)),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" esc    ", Style::new().fg(ACCENT)),
                Span::styled("close", Style::new().fg(Color::Gray)),
            ]));
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "Signing out removes the saved session key.",
                Style::new().fg(DIM),
            )));
        }
        AccountDialog::Menu => {
            lines.push(Line::from(Span::styled(
                "Not signed in to Last.fm.",
                Style::new().fg(Color::Gray),
            )));
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(" enter  ", Style::new().fg(ACCENT)),
                Span::styled("sign in (opens your browser)", Style::new().fg(Color::Gray)),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" esc    ", Style::new().fg(ACCENT)),
                Span::styled("close", Style::new().fg(Color::Gray)),
            ]));
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "Your listening is sent to Last.fm.",
                Style::new().fg(DIM),
            )));
        }
        AccountDialog::Requesting => {
            lines.push(Line::from(Span::styled(
                "Asking Last.fm for an authorisation token…",
                Style::new().fg(Color::Gray),
            )));
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(" esc    ", Style::new().fg(ACCENT)),
                Span::styled("cancel", Style::new().fg(Color::Gray)),
            ]));
        }
        AccountDialog::Finishing => {
            lines.push(Line::from(Span::styled(
                "Exchanging the token for a session…",
                Style::new().fg(Color::Gray),
            )));
        }
        AccountDialog::AwaitingApproval => {
            lines.push(Line::from(Span::styled(
                "Authorise this player in your browser,",
                Style::new().fg(Color::Gray),
            )));
            lines.push(Line::from(Span::styled(
                "then press enter here.",
                Style::new().fg(Color::Gray),
            )));
            if let Some(url) = app.auth_url.as_deref() {
                lines.push(Line::default());
                lines.push(Line::from(Span::styled(
                    "If the browser did not open:",
                    Style::new().fg(DIM),
                )));
                lines.push(Line::from(Span::styled(
                    truncate(url, inner),
                    Style::new().fg(DIM),
                )));
            }
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(" enter  ", Style::new().fg(ACCENT)),
                Span::styled("finish signing in", Style::new().fg(Color::Gray)),
            ]));
            lines.push(Line::from(vec![
                Span::styled(" esc    ", Style::new().fg(ACCENT)),
                Span::styled("cancel", Style::new().fg(Color::Gray)),
            ]));
        }
        AccountDialog::Closed => {}
    }

    let height = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));
    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);

    let block = Block::bordered()
        .title(Span::styled(
            " Last.fm account ",
            Style::new().fg(ACCENT).bold(),
        ))
        .border_style(Style::new().fg(ACCENT));
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
        popup,
    );
}

fn clock(seconds: u64) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn meter(value: f64, width: usize) -> String {
    let filled = ((value.clamp(0.0, 1.0)) * width as f64).round() as usize;
    format!(
        "{}{}",
        "\u{2588}".repeat(filled),
        "\u{2591}".repeat(width.saturating_sub(filled))
    )
}

fn pad(text: &str, width: usize) -> String {
    let length = text.chars().count();
    if length >= width {
        truncate(text, width)
    } else {
        format!("{text}{}", " ".repeat(width - length))
    }
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    if width <= 1 {
        return "\u{2026}".to_string();
    }
    let mut out: String = text.chars().take(width - 1).collect();
    out.push('\u{2026}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_fits_its_reserved_width() {
        let line = logo();
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(text, " ((o))  patate\u{00b7}fip");
        assert_eq!(text.chars().count(), LOGO_WIDTH as usize);
    }

    #[test]
    fn header_pins_the_logo_left_and_the_tagline_right() {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 1)).unwrap();
        terminal
            .draw(|frame| draw_header(frame, frame.area()))
            .unwrap();
        let row: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(row.starts_with(" ((o))  patate\u{00b7}fip"));
        assert!(row.ends_with("la patate douce \u{00b7} fip "));
        assert_eq!(row.chars().count(), 60);
    }

    #[test]
    fn footer_hints_get_narrower() {
        for pair in FOOTER_HINTS.windows(2) {
            assert!(
                pair[0].chars().count() > pair[1].chars().count(),
                "hints must be ordered widest first"
            );
        }
    }

    #[test]
    fn footer_hint_always_fits_and_keeps_help() {
        for width in [56u16, 65, 72, 80, 88, 91, 100, 120, 127, 136, 200] {
            let hint = footer_hint(width);
            assert!(
                hint.chars().count() <= width as usize,
                "{width} columns: {hint}"
            );
            assert!(
                hint.trim_end().ends_with("? help"),
                "{width} columns: {hint}"
            );
        }
        assert_eq!(footer_hint(136), FOOTER_HINTS[0]);
        assert_eq!(footer_hint(100), FOOTER_HINTS[1]);
        assert_eq!(footer_hint(88), FOOTER_HINTS[2]);
    }

    #[test]
    fn clock_formats_minutes() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(65), "01:05");
        assert_eq!(clock(3600), "60:00");
    }

    #[test]
    fn meter_is_fixed_width() {
        assert_eq!(meter(0.0, 5).chars().count(), 5);
        assert_eq!(meter(1.0, 5).chars().count(), 5);
        assert_eq!(meter(0.5, 4), "\u{2588}\u{2588}\u{2591}\u{2591}");
    }

    #[test]
    fn truncate_respects_width() {
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello", 4), "hel\u{2026}");
        assert_eq!(truncate("hello", 1), "\u{2026}");
    }

    #[test]
    fn session_panel_fills_every_row_it_is_given() {
        let recent: VecDeque<String> = (0..30)
            .map(|i| format!("On air: artist {i} \u{2014} title {i}"))
            .collect();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 10)).unwrap();
        terminal
            .draw(|frame| draw_recent(frame, &recent, frame.area()))
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rows: Vec<String> = buffer
            .content()
            .chunks(40)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect();

        // Two borders leave eight inner rows, all of them filled with the
        // newest airings; the oldest are the only ones dropped.
        assert!(
            rows[1].starts_with("\u{2502}On air: artist 0 "),
            "{:?}",
            rows[1]
        );
        assert!(
            rows[8].starts_with("\u{2502}On air: artist 7 "),
            "{:?}",
            rows[8]
        );
        assert!(rows[9].starts_with('\u{2514}'));
    }
    #[test]
    fn session_panel_paints_over_what_the_console_kept() {
        use ratatui::backend::Backend;

        let recent: VecDeque<String> = ["On air: Babak \u{2014} Mon Repos".to_string()].into();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 6)).unwrap();
        terminal
            .draw(|frame| draw_recent(frame, &recent, frame.area()))
            .unwrap();

        // Stand in for a character the console kept in a cell the panel leaves
        // blank (a previous session, a child process, a reflowed buffer): the
        // panel's own content does not change, so only a forced repaint can
        // clear it.
        let mut stray = ratatui::buffer::Cell::default();
        stray.set_symbol(")");
        terminal
            .backend_mut()
            .draw(std::iter::once((30u16, 1u16, &stray)))
            .unwrap();
        assert_eq!(terminal.backend().buffer()[(30, 1)].symbol(), ")");

        terminal
            .draw(|frame| draw_recent(frame, &recent, frame.area()))
            .unwrap();
        assert_eq!(terminal.backend().buffer()[(30, 1)].symbol(), " ");
    }
}
