//! TUI state machine: input, playback commands, metadata updates and the
//! scrobble policy.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::audio::{self, AudioCmd, AudioEvent};
use crate::config::Config;
use crate::lastfm::{self, LastFm, ScrobbleCmd, ScrobbleEvent};
use crate::metadata::{self, MetaCmd, MetaEvent, Track};
use crate::stations::{self, STATIONS};
use crate::ui;

const TICK: Duration = Duration::from_millis(120);
const MAX_RECENT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Idle,
    Playing,
    Paused,
    Reconnecting,
    Failed,
}

pub struct App {
    pub config: Config,
    pub selected: usize,
    pub playing: Option<usize>,
    pub track: Option<Track>,
    pub on_air: bool,
    pub playback: Playback,
    pub volume: f32,
    pub scrobble_enabled: bool,
    pub lastfm_ready: bool,
    pub lastfm_authenticated: bool,
    pub lastfm_user: Option<String>,
    pub heard: Duration,
    pub recent: VecDeque<String>,
    pub message: String,
    pub show_help: bool,
    pub scrobbled_count: u32,

    should_quit: bool,
    last_tick: Instant,
    last_volume: f32,
    scrobbled: HashSet<String>,
    audio_tx: std::sync::mpsc::Sender<AudioCmd>,
    audio_rx: std::sync::mpsc::Receiver<AudioEvent>,
    meta_tx: std::sync::mpsc::Sender<MetaCmd>,
    meta_rx: std::sync::mpsc::Receiver<MetaEvent>,
    scrobble_tx: std::sync::mpsc::Sender<ScrobbleCmd>,
    scrobble_rx: std::sync::mpsc::Receiver<ScrobbleEvent>,
}

impl App {
    pub fn new(config: Config) -> Self {
        let (audio_events_tx, audio_rx) = std::sync::mpsc::channel();
        let volume = config.volume.clamp(0.0, 1.5);
        let audio_tx = audio::spawn(volume, audio_events_tx);

        let (meta_events_tx, meta_rx) = std::sync::mpsc::channel();
        let meta_tx = metadata::spawn_worker(meta_events_tx);

        let (scrobble_events_tx, scrobble_rx) = std::sync::mpsc::channel();
        let scrobble_tx = lastfm::spawn_worker(scrobble_events_tx);
        let _ = scrobble_tx.send(ScrobbleCmd::Configure(config.lastfm.clone()));

        let selected = config
            .last_station
            .as_deref()
            .and_then(stations::find)
            .unwrap_or(0);
        let _ = meta_tx.send(MetaCmd::Watch(selected));

        let client = LastFm::new(config.lastfm.clone());
        let lastfm_ready = client.has_credentials();
        let lastfm_authenticated = client.is_authenticated();
        let lastfm_user = config.lastfm.username.clone();

        let message = if !lastfm_ready {
            "Last.fm secret missing: set LASTFM_API_SECRET or lastfm.api_secret".to_string()
        } else if !lastfm_authenticated {
            "Last.fm: run `patate-fip --auth` to log in".to_string()
        } else {
            "Ready".to_string()
        };

        Self {
            scrobble_enabled: config.scrobble_enabled,
            volume,
            last_volume: if volume > 0.0 { volume } else { 0.85 },
            config,
            selected,
            playing: None,
            track: None,
            on_air: false,
            playback: Playback::Idle,
            lastfm_ready,
            lastfm_authenticated,
            lastfm_user,
            heard: Duration::ZERO,
            recent: VecDeque::new(),
            message,
            show_help: false,
            scrobbled_count: 0,
            should_quit: false,
            last_tick: Instant::now(),
            scrobbled: HashSet::new(),
            audio_tx,
            audio_rx,
            meta_tx,
            meta_rx,
            scrobble_tx,
            scrobble_rx,
        }
    }

    pub fn run(mut self, terminal: &mut DefaultTerminal) -> anyhow::Result<()> {
        while !self.should_quit {
            terminal.draw(|frame| ui::draw(frame, &self))?;

            if event::poll(TICK)? {
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => self.on_key(key),
                    Event::Resize(_, _) => {}
                    _ => {}
                }
            }

            self.drain_events();
            self.tick();
        }

        self.shutdown();
        Ok(())
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Esc => {
                if self.show_help {
                    self.show_help = false;
                } else {
                    self.should_quit = true;
                }
            }
            KeyCode::Char('?') | KeyCode::F(1) => self.show_help = !self.show_help,
            KeyCode::Up | KeyCode::Char('k') => self.select_previous(),
            KeyCode::Down | KeyCode::Char('j') => self.select_next(),
            KeyCode::Enter => self.play_selected(),
            KeyCode::Char(' ') => self.toggle_pause(),
            KeyCode::Char('x') => self.stop(),
            KeyCode::Char('+') | KeyCode::Char('=') => self.change_volume(0.05),
            KeyCode::Char('-') => self.change_volume(-0.05),
            KeyCode::Char('m') => self.toggle_mute(),
            KeyCode::Char('s') => self.toggle_scrobbling(),
            KeyCode::Char('r') => self.refresh_metadata(),
            KeyCode::Char('a') => {
                self.set_message(
                    "Run `patate-fip --auth` in another terminal, then restart the player"
                        .to_string(),
                );
            }
            KeyCode::Char('w') => self.open_website(),
            _ => {}
        }
    }

    fn select_previous(&mut self) {
        self.selected = if self.selected == 0 {
            STATIONS.len() - 1
        } else {
            self.selected - 1
        };
        self.preview_selection();
    }

    fn select_next(&mut self) {
        self.selected = (self.selected + 1) % STATIONS.len();
        self.preview_selection();
    }

    fn preview_selection(&mut self) {
        if self.playing.is_none() {
            self.track = None;
            self.on_air = false;
            self.heard = Duration::ZERO;
            let _ = self.meta_tx.send(MetaCmd::Watch(self.selected));
        }
    }

    fn play_selected(&mut self) {
        let station = &STATIONS[self.selected];
        self.playing = Some(self.selected);
        self.track = None;
        self.on_air = false;
        self.heard = Duration::ZERO;
        self.playback = Playback::Playing;
        let _ = self.audio_tx.send(AudioCmd::Play {
            url: station.stream_url.to_string(),
            station: station.name.to_string(),
        });
        let _ = self.meta_tx.send(MetaCmd::Watch(self.selected));
        self.set_message(format!("Tuning in to {}…", station.name));
    }

    fn toggle_pause(&mut self) {
        if self.playing.is_none() {
            self.play_selected();
            return;
        }
        match self.playback {
            Playback::Paused => {
                let _ = self.audio_tx.send(AudioCmd::Resume);
            }
            _ => {
                let _ = self.audio_tx.send(AudioCmd::Pause);
            }
        }
    }

    fn stop(&mut self) {
        let _ = self.audio_tx.send(AudioCmd::Stop);
        self.playing = None;
        self.playback = Playback::Idle;
        self.on_air = false;
        self.track = None;
        self.heard = Duration::ZERO;
        self.set_message("Stopped".to_string());
    }

    fn change_volume(&mut self, delta: f32) {
        let volume = (self.volume + delta).clamp(0.0, 1.5);
        self.set_volume(volume);
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.5);
        if self.volume > 0.0 {
            self.last_volume = self.volume;
        }
        let _ = self.audio_tx.send(AudioCmd::SetVolume(self.volume));
        self.set_message(format!("Volume {:.0}%", self.volume * 100.0));
    }

    fn toggle_mute(&mut self) {
        if self.volume > 0.0 {
            self.last_volume = self.volume;
            self.set_volume(0.0);
            self.set_message("Muted".to_string());
        } else {
            self.set_volume(self.last_volume);
            self.set_message(format!("Volume {:.0}%", self.volume * 100.0));
        }
    }

    fn toggle_scrobbling(&mut self) {
        self.scrobble_enabled = !self.scrobble_enabled;
        self.config.scrobble_enabled = self.scrobble_enabled;
        let state = if self.scrobble_enabled { "on" } else { "off" };
        self.set_message(format!("Last.fm scrobbling {state}"));
        if self.scrobble_enabled {
            self.announce_current();
        }
    }

    fn refresh_metadata(&mut self) {
        let _ = self
            .meta_tx
            .send(MetaCmd::Watch(self.playing.unwrap_or(self.selected)));
        self.set_message("Refreshing track info…".to_string());
    }

    fn open_website(&mut self) {
        let station = &STATIONS[self.playing.unwrap_or(self.selected)];
        if let Err(err) = open_url(station.website) {
            self.set_message(format!("Could not open browser: {err}"));
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let delta = now.saturating_duration_since(self.last_tick);
        self.last_tick = now;

        if self.playback == Playback::Playing && self.on_air && self.track.is_some() {
            self.heard += delta;
            self.maybe_scrobble();
        }
    }

    fn maybe_scrobble(&mut self) {
        if !self.scrobble_enabled || !self.lastfm_authenticated {
            return;
        }
        let Some(track) = self.track.as_ref() else {
            return;
        };
        if !track.is_scrobbleable() {
            return;
        }
        let key = track.dedupe_key();
        if self.scrobbled.contains(&key) {
            return;
        }
        let Some(threshold) = scrobble_threshold(track.duration) else {
            return;
        };
        if self.heard < threshold {
            return;
        }

        let timestamp = unix_now() - self.heard.as_secs() as i64;
        let track = track.clone();
        let _ = self.scrobble_tx.send(ScrobbleCmd::Scrobble {
            track: track.clone(),
            timestamp,
        });
        self.scrobbled.insert(key);
        self.set_message(format!(
            "Scrobbling {} — {}",
            track.display_artist(),
            track.title
        ));
    }

    fn announce_current(&mut self) {
        if !self.scrobble_enabled || !self.lastfm_authenticated {
            return;
        }
        let Some(track) = self.track.as_ref() else {
            return;
        };
        if track.is_scrobbleable() {
            let _ = self
                .scrobble_tx
                .send(ScrobbleCmd::NowPlaying(track.clone()));
        }
    }

    fn drain_events(&mut self) {
        while let Ok(event) = self.audio_rx.try_recv() {
            match event {
                AudioEvent::Ready => {}
                AudioEvent::Started { station } => {
                    self.playback = Playback::Playing;
                    self.set_message(format!("Playing {station}"));
                }
                AudioEvent::Paused => {
                    self.playback = Playback::Paused;
                    self.set_message("Paused (resume returns to the live edge)".to_string());
                }
                AudioEvent::Stopped => {
                    self.playback = Playback::Idle;
                }
                AudioEvent::Reconnecting(station) => {
                    self.playback = Playback::Reconnecting;
                    self.set_message(format!("{station}: stream interrupted, reconnecting…"));
                }
                AudioEvent::Error(err) => {
                    self.playback = Playback::Failed;
                    self.set_message(err);
                }
            }
        }

        while let Ok(event) = self.meta_rx.try_recv() {
            match event {
                MetaEvent::Track(track) => self.on_track(track),
                MetaEvent::NoTrack(_reason) => {
                    self.on_air = false;
                }
            }
        }

        while let Ok(event) = self.scrobble_rx.try_recv() {
            match event {
                ScrobbleEvent::Scrobbled { artist, title } => {
                    self.scrobbled_count += 1;
                    self.set_message(format!("Scrobbled {artist} — {title}"));
                }
                ScrobbleEvent::Error(err) => self.set_message(err),
            }
        }
    }

    fn on_track(&mut self, track: Track) {
        let changed = self.track.as_ref().map(Track::dedupe_key).as_deref()
            != Some(track.dedupe_key().as_str());

        if changed {
            self.heard = Duration::ZERO;
            self.on_air = true;
            let line = format!("On air: {} — {}", track.display_artist(), track.title);
            self.push_recent(line.clone());
            self.set_message(line);
            self.track = Some(track);
            self.announce_current();
        } else {
            // Same airing: refresh fields (duration, cover) without resetting the clock.
            self.track = Some(track);
            self.on_air = true;
        }
    }

    fn set_message(&mut self, message: String) {
        self.message = message;
    }

    fn push_recent(&mut self, line: String) {
        self.recent.push_front(line);
        while self.recent.len() > MAX_RECENT {
            self.recent.pop_back();
        }
    }

    fn shutdown(&mut self) {
        self.config.volume = self.volume;
        self.config.scrobble_enabled = self.scrobble_enabled;
        self.config.last_station = Some(
            STATIONS[self.playing.unwrap_or(self.selected)]
                .key
                .to_string(),
        );
        if let Err(err) = self.config.save() {
            eprintln!("warning: could not save config: {err}");
        }
        let _ = self.audio_tx.send(AudioCmd::Quit);
        let _ = self.meta_tx.send(MetaCmd::Stop);
        let _ = self.scrobble_tx.send(ScrobbleCmd::Stop);
    }

    /// Track progress shown in the UI. Prefers the provider's on-air clock so a
    /// listener joining mid-song sees the real position.
    pub fn elapsed(&self) -> Duration {
        effective_elapsed(
            self.track.as_ref().and_then(|track| track.started_at),
            self.track.as_ref().and_then(|track| track.duration),
            self.heard,
            unix_now(),
        )
    }

    pub fn current_station(&self) -> Option<&'static stations::Station> {
        self.playing.or(Some(self.selected)).map(|i| &STATIONS[i])
    }

    pub fn station_of_track(&self) -> Option<&'static stations::Station> {
        self.track
            .as_ref()
            .and_then(|track| stations::find(&track.station_key))
            .map(|index| &STATIONS[index])
    }
}

pub fn run(config: Config) -> anyhow::Result<()> {
    let mut terminal = ratatui::init();
    let result = App::new(config).run(&mut terminal);
    ratatui::restore();
    result
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Listening time required before a scrobble. Last.fm's radio rule: at least
/// half the track, capped at four minutes. Tracks under 30 seconds never count.
fn scrobble_threshold(duration: Option<u32>) -> Option<Duration> {
    match duration {
        Some(seconds) if seconds < 30 => None,
        Some(seconds) => Some(Duration::from_secs((seconds / 2).clamp(1, 240) as u64)),
        None => Some(Duration::from_secs(240)),
    }
}

/// Prefer the provider's on-air clock, but ignore it when it is implausible
/// (clock skew, stale metadata) and fall back to locally counted listening time.
fn effective_elapsed(
    started_at: Option<i64>,
    duration: Option<u32>,
    heard: Duration,
    now: i64,
) -> Duration {
    if let (Some(start), Some(duration)) = (started_at, duration) {
        let on_air = now - start;
        if on_air >= 0 && on_air <= duration as i64 + 30 {
            return Duration::from_secs(on_air as u64);
        }
    }
    heard
}

pub fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_prefers_a_plausible_on_air_clock() {
        let now = 1_800_000_000;
        assert_eq!(
            effective_elapsed(Some(now - 60), Some(200), Duration::from_secs(5), now),
            Duration::from_secs(60)
        );
        // Started in the future: clock skew, fall back.
        assert_eq!(
            effective_elapsed(Some(now + 30), Some(200), Duration::from_secs(5), now),
            Duration::from_secs(5)
        );
        // Far past the announced end: stale metadata, fall back.
        assert_eq!(
            effective_elapsed(Some(now - 900), Some(200), Duration::from_secs(5), now),
            Duration::from_secs(5)
        );
        // No clock from the provider.
        assert_eq!(
            effective_elapsed(None, Some(200), Duration::from_secs(5), now),
            Duration::from_secs(5)
        );
    }

    #[test]
    fn unix_now_is_plausible() {
        assert!(unix_now() > 1_700_000_000);
    }

    #[test]
    fn scrobble_policy_follows_lastfm_rules() {
        assert_eq!(scrobble_threshold(Some(29)), None);
        assert_eq!(scrobble_threshold(Some(30)), Some(Duration::from_secs(15)));
        assert_eq!(
            scrobble_threshold(Some(200)),
            Some(Duration::from_secs(100))
        );
        assert_eq!(
            scrobble_threshold(Some(600)),
            Some(Duration::from_secs(240))
        );
        assert_eq!(scrobble_threshold(None), Some(Duration::from_secs(240)));
    }
}
