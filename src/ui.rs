//! Rendering only. Nothing in this module performs I/O.

use ratatui::Frame;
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

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let outer = Layout::vertical([Constraint::Min(8), Constraint::Length(1)]).split(area);
    let left_width = if area.width >= 86 { 31 } else { 25 };
    let columns =
        Layout::horizontal([Constraint::Length(left_width), Constraint::Min(24)]).split(outer[0]);

    draw_stations(frame, app, columns[0]);
    draw_now_playing(frame, app, columns[1]);
    draw_footer(frame, app, outer[1]);

    if app.show_help {
        draw_help(frame, area);
    }

    if app.account != AccountDialog::Closed {
        draw_account(frame, app, area);
    }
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

            let marker = if playing {
                "\u{25b6}"
            } else if selected {
                "\u{25b8}"
            } else {
                " "
            };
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
        Constraint::Length(5),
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
        lines.push(Line::from(Span::styled(
            if app.playing.is_some() {
                "Waiting for track information\u{2026}"
            } else {
                "Press Enter to tune in"
            },
            Style::new().fg(DIM).italic(),
        )));
        lines.push(Line::from(""));
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), parts[0]);

    draw_progress(frame, app, parts[1]);
    draw_status(frame, app, parts[2]);
    draw_recent(frame, app, parts[3]);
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
    let lines = vec![
        Line::from(vec![
            Span::styled("Audio    ", Style::new().fg(DIM)),
            Span::styled(state, state_style),
            Span::styled("   Volume ", Style::new().fg(DIM)),
            Span::styled(volume, Style::new().fg(COOL)),
        ]),
        lastfm,
        Line::from(Span::styled(
            truncate(&app.message, area.width.saturating_sub(2) as usize),
            Style::new().fg(Color::Gray),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_recent(frame: &mut Frame, app: &App, area: Rect) {
    let mut lines: Vec<Line> = Vec::new();
    for item in &app.recent {
        lines.push(Line::from(Span::styled(
            truncate(item, area.width.saturating_sub(2) as usize),
            Style::new().fg(Color::Gray),
        )));
    }

    let block = Block::bordered()
        .title(Span::styled(" Session ", Style::new().fg(DIM)))
        .border_style(Style::new().fg(DIM));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let hint = if app.show_help {
        " esc close help "
    } else {
        " \u{2191}\u{2193} select \u{00b7} enter play \u{00b7} space pause \u{00b7} x stop \u{00b7} +/- vol \u{00b7} m mute \u{00b7} s scrobble \u{00b7} a account \u{00b7} r refresh \u{00b7} w site \u{00b7} ? help \u{00b7} q quit "
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(hint, Style::new().fg(DIM))))
            .alignment(Alignment::Center),
        area,
    );
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let width = area.width.saturating_sub(8).min(64);
    let height = 17.min(area.height.saturating_sub(2));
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
        ("+ / -", "volume"),
        ("m", "mute"),
        ("s", "toggle Last.fm scrobbling"),
        ("r", "refresh track information"),
        ("w", "open the station website"),
        ("a", "Last.fm account: sign in or out"),
        ("q / esc", "quit"),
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
            lines.push(Line::from(Span::styled(
                "The Last.fm API secret is missing.",
                Style::new().fg(BAD),
            )));
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "Store it with `patate-fip --set-lastfm-secret`, or set",
                Style::new().fg(Color::Gray),
            )));
            lines.push(Line::from(Span::styled(
                "LASTFM_API_SECRET, for this API key:",
                Style::new().fg(Color::Gray),
            )));
            lines.push(Line::from(Span::styled(
                truncate(&app.config.lastfm.api_key, inner),
                Style::new().fg(DIM),
            )));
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
}
