//! TUI state machine: input, playback commands, metadata updates and the
//! scrobble policy.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::audio::{self, AudioCmd, AudioEvent};
use crate::config::Config;
use crate::discord::{self, DiscordCmd, DiscordEvent, Presence};
use crate::lastfm::{self, LastFm, ScrobbleCmd, ScrobbleEvent};
use crate::metadata::{self, MetaCmd, MetaEvent, Track};
use crate::stations::{self, STATIONS};
use crate::ui;
use crate::window;

/// The on-air clock is displayed in whole seconds, so redrawing once per second
/// is all the display can show. Everything else redraws on change only.
const CLOCK_REFRESH: Duration = Duration::from_secs(1);
/// Upper bound on how long the loop sleeps: worker threads push their events
/// into channels, which cannot wake up `event::poll`.
const EVENT_POLL: Duration = Duration::from_millis(200);
/// Volume and station changes are written a moment after the last keystroke, so
/// holding a key does not rewrite the file on every repeat. Deferring the write
/// also means an abrupt exit loses at most the last second of changes.
const CONFIG_SAVE_DELAY: Duration = Duration::from_millis(800);
const MAX_RECENT: usize = 4;
/// Fine enough to pick any whole percent, coarse enough that one keystroke is
/// still a clear change.
const VOLUME_STEP_PERCENT: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Idle,
    Playing,
    Paused,
    Reconnecting,
    Failed,
}

/// State of the Last.fm account popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountDialog {
    Closed,
    /// Showing the current account and the sign-in/sign-out action.
    Menu,
    /// Token requested, waiting for Last.fm to answer.
    Requesting,
    /// Browser opened; the user must approve, then confirm here.
    AwaitingApproval,
    /// Token sent; the session exchange is in flight and cannot be cancelled.
    Finishing,
}

/// Command-line overrides that apply to this run only. They are deliberately
/// kept out of [`Config`], so quitting never writes them to disk.
#[derive(Clone, Copy, Debug, Default)]
pub struct Overrides {
    pub no_scrobble: bool,
    pub no_discord: bool,
}

pub struct App {
    pub config: Config,
    pub selected: usize,
    pub playing: Option<usize>,
    pub track: Option<Track>,
    /// Reason the provider gave when it had no track to show, if any.
    pub meta_note: Option<String>,
    pub on_air: bool,
    pub playback: Playback,
    pub volume: f32,
    pub scrobble_enabled: bool,
    pub lastfm_ready: bool,
    pub lastfm_key_present: bool,
    pub lastfm_authenticated: bool,
    pub lastfm_user: Option<String>,
    pub heard: Duration,
    pub recent: VecDeque<String>,
    pub message: String,
    pub show_help: bool,
    pub scrobbled_count: u32,
    pub account: AccountDialog,
    pub auth_url: Option<String>,
    pub discord_enabled: bool,
    pub discord_online: bool,
    /// Why the presence is enabled but not showing, if it is not.
    pub discord_note: Option<String>,

    should_quit: bool,
    last_tick: Instant,
    last_volume: f32,
    /// When to write pending preference changes to disk, if any.
    config_save_at: Option<Instant>,
    scrobbled: HashSet<String>,
    /// Resolved at startup: the client id can come from the environment.
    discord_client_id_valid: bool,
    /// Local start of the current airing, for providers without an on-air clock.
    discord_start: Option<i64>,
    /// Last activity handed to the Discord worker.
    discord_pushed: Option<Presence>,
    audio_tx: std::sync::mpsc::Sender<AudioCmd>,
    audio_rx: std::sync::mpsc::Receiver<AudioEvent>,
    meta_tx: std::sync::mpsc::Sender<MetaCmd>,
    meta_rx: std::sync::mpsc::Receiver<MetaEvent>,
    scrobble_tx: std::sync::mpsc::Sender<ScrobbleCmd>,
    scrobble_rx: std::sync::mpsc::Receiver<ScrobbleEvent>,
    discord_tx: std::sync::mpsc::Sender<DiscordCmd>,
    discord_rx: std::sync::mpsc::Receiver<DiscordEvent>,
}

impl App {
    pub fn new(config: Config, overrides: Overrides) -> Self {
        let (audio_events_tx, audio_rx) = std::sync::mpsc::channel();
        let volume = config.volume.clamp(0.0, 1.5);
        let audio_tx = audio::spawn(volume, audio_events_tx);

        let (meta_events_tx, meta_rx) = std::sync::mpsc::channel();
        let meta_tx = metadata::spawn_worker(meta_events_tx);

        let (scrobble_events_tx, scrobble_rx) = std::sync::mpsc::channel();
        let scrobble_tx = lastfm::spawn_worker(scrobble_events_tx);
        let _ = scrobble_tx.send(ScrobbleCmd::Configure(config.lastfm.clone()));

        let (discord_events_tx, discord_rx) = std::sync::mpsc::channel();
        let mut discord_config = config.discord.resolved();
        if overrides.no_discord {
            discord_config.enabled = false;
        }
        let discord_enabled = discord_config.enabled;
        let discord_client_id_valid = discord_config.has_client_id();
        let discord_note = (discord_enabled && !discord_client_id_valid)
            .then(|| "set discord.client_id".to_string());
        let discord_tx = discord::spawn(discord_events_tx, discord_config);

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
        let lastfm = config.lastfm.resolved();
        let lastfm_key_present = lastfm.has_key();
        let lastfm_secret_present = lastfm.has_secret();

        let message = if !lastfm_key_present {
            "Last.fm key missing: run `patate-fip --set-lastfm-key`".to_string()
        } else if !lastfm_secret_present {
            "Last.fm secret missing: run `patate-fip --set-lastfm-secret`".to_string()
        } else if !lastfm_authenticated {
            "Last.fm: press `a` to sign in".to_string()
        } else {
            "Ready".to_string()
        };

        Self {
            scrobble_enabled: config.scrobble_enabled && !overrides.no_scrobble,
            volume,
            last_volume: if volume > 0.0 { volume } else { 0.85 },
            config,
            selected,
            playing: None,
            track: None,
            meta_note: None,
            on_air: false,
            playback: Playback::Idle,
            lastfm_ready,
            lastfm_key_present,
            lastfm_authenticated,
            lastfm_user,
            heard: Duration::ZERO,
            recent: VecDeque::new(),
            message,
            show_help: false,
            scrobbled_count: 0,
            account: AccountDialog::Closed,
            auth_url: None,
            discord_enabled,
            discord_online: false,
            discord_note,
            should_quit: false,
            last_tick: Instant::now(),
            config_save_at: None,
            scrobbled: HashSet::new(),
            discord_client_id_valid,
            discord_start: None,
            discord_pushed: None,
            audio_tx,
            audio_rx,
            meta_tx,
            meta_rx,
            scrobble_tx,
            scrobble_rx,
            discord_tx,
            discord_rx,
        }
    }

    /// Runs the event loop until the listener quits. The returned string is the
    /// warning `shutdown` could not print: the alternate screen is still up
    /// while the loop runs, so the caller reports it once the terminal is back.
    pub fn run(mut self, terminal: &mut DefaultTerminal) -> anyhow::Result<Option<String>> {
        // Drawing on every tick costs a visible slice of a core, and a terminal
        // frame is far more expensive than the state update. Only redraw when
        // something changed, plus once per second while a clock is on screen.
        let mut dirty = true;
        let mut clock_at = Instant::now();

        while !self.should_quit {
            if dirty {
                terminal.draw(|frame| ui::draw(frame, &self))?;
                dirty = false;
                clock_at = Instant::now() + CLOCK_REFRESH;
            }

            let wait = if self.clock_visible() {
                clock_at.saturating_duration_since(Instant::now())
            } else {
                EVENT_POLL
            };
            if event::poll(wait.min(EVENT_POLL))? {
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        self.on_key(key);
                        dirty = true;
                    }
                    Event::Resize(_, _) => dirty = true,
                    _ => {}
                }
            }

            dirty |= self.drain_events();
            self.tick();
            if self.clock_visible() && Instant::now() >= clock_at {
                dirty = true;
            }
        }

        Ok(self.shutdown())
    }

    /// Whether the UI is showing a clock that advances on its own. Nothing else
    /// depends on the wall clock, so a stopped player can stay quiet.
    fn clock_visible(&self) -> bool {
        self.playing.is_some() || self.track.is_some()
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        // The account popup owns the keyboard while it is open.
        if self.account != AccountDialog::Closed {
            match key.code {
                // An exchange already sent to Last.fm cannot be cancelled.
                KeyCode::Esc if self.account != AccountDialog::Finishing => self.close_account(),
                KeyCode::Enter => self.account_action(),
                _ => {}
            }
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
            KeyCode::Char('+') | KeyCode::Char('=') | KeyCode::Right => {
                self.change_volume(VOLUME_STEP_PERCENT)
            }
            KeyCode::Char('-') | KeyCode::Left => self.change_volume(-VOLUME_STEP_PERCENT),
            KeyCode::Char('m') => self.toggle_mute(),
            KeyCode::Char('s') => self.toggle_scrobbling(),
            KeyCode::Char('d') => self.toggle_discord(),
            KeyCode::Char('r') => self.refresh_metadata(),
            KeyCode::Char('a') => self.open_account(),
            KeyCode::Char('w') => self.open_website(),
            _ => {}
        }
    }

    fn open_account(&mut self) {
        self.show_help = false;
        self.account = AccountDialog::Menu;
    }

    fn close_account(&mut self) {
        if matches!(
            self.account,
            AccountDialog::Requesting | AccountDialog::AwaitingApproval
        ) {
            let _ = self.scrobble_tx.send(ScrobbleCmd::CancelSignIn);
        }
        self.account = AccountDialog::Closed;
        self.auth_url = None;
    }

    /// Enter in the account popup: sign in when signed out, sign out when
    /// signed in, finish the handshake while waiting for approval.
    fn account_action(&mut self) {
        if !self.lastfm_ready {
            self.account = AccountDialog::Menu;
            let message = if !self.lastfm_key_present {
                "Last.fm API key missing: run `patate-fip --set-lastfm-key`"
            } else {
                "Last.fm API secret missing: run `patate-fip --set-lastfm-secret`"
            };
            self.set_message(message.to_string());
            return;
        }

        match self.account {
            AccountDialog::Menu if self.lastfm_authenticated => {
                self.close_account();
                let _ = self.scrobble_tx.send(ScrobbleCmd::SignOut);
            }
            AccountDialog::Menu => {
                self.account = AccountDialog::Requesting;
                self.set_message("Requesting a Last.fm authorisation token…".to_string());
                let _ = self.scrobble_tx.send(ScrobbleCmd::BeginSignIn);
            }
            AccountDialog::AwaitingApproval => {
                self.account = AccountDialog::Finishing;
                self.set_message("Finishing Last.fm sign-in…".to_string());
                let _ = self.scrobble_tx.send(ScrobbleCmd::CompleteSignIn);
            }
            AccountDialog::Requesting | AccountDialog::Finishing | AccountDialog::Closed => {}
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
            self.meta_note = None;
            self.on_air = false;
            self.heard = Duration::ZERO;
            let _ = self.meta_tx.send(MetaCmd::Watch(self.selected));
        }
    }

    fn play_selected(&mut self) {
        let station = &STATIONS[self.selected];
        self.playing = Some(self.selected);
        self.track = None;
        self.meta_note = None;
        self.on_air = false;
        self.heard = Duration::ZERO;
        self.playback = Playback::Playing;
        let _ = self.audio_tx.send(AudioCmd::Play {
            url: station.stream_url.to_string(),
            station: station.name.to_string(),
        });
        let _ = self.meta_tx.send(MetaCmd::Watch(self.selected));
        self.config.last_station = Some(station.key.to_string());
        self.schedule_config_save();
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
        self.meta_note = None;
        self.heard = Duration::ZERO;
        self.discord_start = None;
        self.set_message("Stopped".to_string());
    }

    /// Moves the volume by whole percentage points. Working in percent keeps
    /// repeated 1% steps from drifting on f32 rounding and keeps the message in
    /// step with the value that is actually applied.
    fn change_volume(&mut self, delta_percent: i32) {
        self.set_volume(stepped_volume(self.volume, delta_percent));
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.5);
        if self.volume > 0.0 {
            self.last_volume = self.volume;
        }
        let _ = self.audio_tx.send(AudioCmd::SetVolume(self.volume));
        self.set_message(format!("Volume {}%", volume_percent(self.volume)));
        self.schedule_config_save();
    }

    fn toggle_mute(&mut self) {
        if self.volume > 0.0 {
            self.last_volume = self.volume;
            self.set_volume(0.0);
            self.set_message("Muted".to_string());
        } else {
            self.set_volume(self.last_volume);
            self.set_message(format!("Volume {}%", volume_percent(self.volume)));
        }
    }

    fn toggle_scrobbling(&mut self) {
        self.scrobble_enabled = !self.scrobble_enabled;
        self.config.scrobble_enabled = self.scrobble_enabled;
        let state = if self.scrobble_enabled { "on" } else { "off" };
        self.set_message(format!("Last.fm scrobbling {state}"));
        self.schedule_config_save();
        if self.scrobble_enabled {
            self.announce_current();
        }
    }

    fn toggle_discord(&mut self) {
        self.discord_enabled = !self.discord_enabled;
        self.config.discord.enabled = self.discord_enabled;
        self.discord_online = false;
        self.discord_pushed = None;
        self.discord_note = (self.discord_enabled && !self.discord_client_id_valid)
            .then(|| "set discord.client_id".to_string());
        let _ = self
            .discord_tx
            .send(DiscordCmd::Enabled(self.discord_enabled));
        self.update_discord();
        let state = if self.discord_enabled { "on" } else { "off" };
        self.set_message(format!("Discord Rich Presence {state}"));
        self.schedule_config_save();
    }

    /// Pushes the activity when it differs from what Discord already shows.
    /// Called from the event drain, so a track, pause or station change is
    /// enough to refresh it.
    fn update_discord(&mut self) {
        let desired = self.desired_presence();
        if desired == self.discord_pushed {
            return;
        }
        self.discord_pushed = desired.clone();
        let _ = self.discord_tx.send(DiscordCmd::Presence(desired));
    }

    fn desired_presence(&self) -> Option<Presence> {
        if !self.discord_enabled {
            return None;
        }
        let station = &STATIONS[self.playing?];
        let paused = self.playback == Playback::Paused;
        let button_label = format!("Listen on {}", station.name);
        let button_url = station.website.to_string();

        let Some(track) = self.track.as_ref() else {
            return Some(Presence {
                name: station.name.to_string(),
                details: station.tagline.to_string(),
                state: if paused {
                    "paused".to_string()
                } else {
                    String::new()
                },
                large_image: None,
                large_text: None,
                started_at: None,
                ends_at: None,
                button_label,
                button_url,
            });
        };

        // The title is the headline Discord prints after "Listening to", the
        // artist sits on the details line, and the album on the cover caption.
        // The station is not named: the song, the artist and the album are what
        // the profile shows, and the button opens the station.
        let artist = track.display_artist();
        let (mut state, large_text) =
            presence_lines(track.cover.as_deref(), track.album.as_deref());
        if paused {
            if state.is_empty() {
                state = "paused".to_string();
            } else {
                state.push_str(" \u{00b7} paused");
            }
        }

        // FIP publishes the real on-air clock; RadioKing does not, so fall back
        // to when the player first saw this airing. Nothing counts while paused.
        let start = track.started_at.or(self.discord_start);
        let (started_at, ends_at) = if paused {
            (None, None)
        } else {
            (
                start,
                track
                    .duration
                    .and_then(|duration| start.map(|start| start + duration as i64)),
            )
        };

        Some(Presence {
            name: track.title.clone(),
            details: artist.to_string(),
            state,
            large_image: track.cover.clone(),
            large_text,
            started_at,
            ends_at,
            button_label,
            button_url,
        })
    }

    /// Marks the user preferences as changed and defers the write, so a burst of
    /// key repeats (volume) costs one file write instead of dozens. The
    /// scrobbling and Discord switches are written by their own toggles: a
    /// `--no-*` override must never leak into the file.
    fn schedule_config_save(&mut self) {
        // A muted player stores the volume to come back to, so the next start
        // is not silent.
        self.config.volume = if self.volume > 0.0 {
            self.volume
        } else {
            self.last_volume
        };
        self.config_save_at = Some(Instant::now() + CONFIG_SAVE_DELAY);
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

        if self.config_save_at.is_some_and(|at| now >= at) {
            self.config_save_at = None;
            self.persist_config();
        }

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

    /// Drains the worker channels. Returns whether anything arrived, which is
    /// also what decides whether the UI needs a redraw.
    fn drain_events(&mut self) -> bool {
        let mut dirty = false;

        while let Ok(event) = self.audio_rx.try_recv() {
            dirty = true;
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
            dirty = true;
            match event {
                MetaEvent::Track(track) => self.on_track(track),
                MetaEvent::NoTrack(reason) => {
                    self.on_air = false;
                    self.meta_note = Some(reason);
                }
            }
        }

        while let Ok(event) = self.scrobble_rx.try_recv() {
            dirty = true;
            match event {
                ScrobbleEvent::Scrobbled { artist, title } => {
                    self.scrobbled_count += 1;
                    self.set_message(format!("Scrobbled {artist} — {title}"));
                }
                ScrobbleEvent::Error(err) => self.set_message(err),
                ScrobbleEvent::SignInUrl(url) => {
                    // A late answer to a cancelled request must not reopen the popup.
                    if self.account != AccountDialog::Requesting {
                        continue;
                    }
                    self.account = AccountDialog::AwaitingApproval;
                    self.auth_url = Some(url.clone());
                    match open_url(&url) {
                        Ok(()) => self.set_message(
                            "Approve the player in your browser, then press enter".to_string(),
                        ),
                        Err(err) => {
                            self.set_message(format!(
                                "Open {url} to authorise Last.fm ({err}), then press enter"
                            ));
                        }
                    }
                }
                ScrobbleEvent::SignedIn {
                    username,
                    session_key,
                } => {
                    self.config.lastfm.username = Some(username.clone());
                    self.config.lastfm.session_key = Some(session_key);
                    self.lastfm_authenticated = true;
                    self.lastfm_user = Some(username.clone());
                    self.scrobbled.clear();
                    self.close_account();
                    self.set_message(format!("Signed in to Last.fm as {username}"));
                    self.persist_config();
                    self.announce_current();
                }
                ScrobbleEvent::SignedOut => {
                    self.config.lastfm.username = None;
                    self.config.lastfm.session_key = None;
                    self.lastfm_authenticated = false;
                    self.lastfm_user = None;
                    self.scrobbled.clear();
                    self.close_account();
                    self.set_message("Signed out of Last.fm".to_string());
                    self.persist_config();
                }
                ScrobbleEvent::SignInFailed(err) => {
                    if self.account == AccountDialog::Closed {
                        continue;
                    }
                    if self.account == AccountDialog::Finishing {
                        // The token is still valid, so let the user confirm again.
                        self.account = AccountDialog::AwaitingApproval;
                        self.set_message(format!(
                            "Last.fm sign-in: {err} — approve it, then press enter"
                        ));
                        continue;
                    }
                    self.close_account();
                    self.set_message(format!("Last.fm sign-in: {err}"));
                }
            }
        }

        while let Ok(event) = self.discord_rx.try_recv() {
            dirty = true;
            match event {
                DiscordEvent::Connected => {
                    self.discord_online = true;
                    self.discord_note = None;
                }
                DiscordEvent::Disconnected(note) => {
                    self.discord_online = false;
                    self.discord_note = Some(note);
                }
            }
        }

        self.update_discord();
        dirty
    }

    /// Save preference or credential changes. Failures stay in the status line
    /// rather than interrupting playback.
    fn persist_config(&mut self) {
        if let Err(err) = self.config.save() {
            let warning = format!("could not save the config: {err}");
            self.set_message(format!("{} ({warning})", self.message));
        }
    }

    fn on_track(&mut self, track: Track) {
        self.meta_note = None;
        let changed = self.track.as_ref().map(Track::dedupe_key).as_deref()
            != Some(track.dedupe_key().as_str());

        if changed {
            self.heard = Duration::ZERO;
            self.on_air = true;
            self.discord_start = Some(unix_now());
            let line = format!("On air: {} — {}", track.display_artist(), track.title);
            // The track is also shown before playback starts (while the cursor
            // moves over the station list), so only log what is actually being
            // listened to; otherwise the first track appears twice.
            if self.playing.is_some() {
                self.push_recent(line.clone());
            }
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
        // Providers occasionally hand out a new airing id for the song that is
        // already on air; that must not add a second identical line.
        if self.recent.front() == Some(&line) {
            return;
        }
        self.recent.push_front(line);
        while self.recent.len() > MAX_RECENT {
            self.recent.pop_back();
        }
    }

    /// Applies the last preferences and stops the workers. A config write
    /// failure is returned rather than printed: `eprintln!` would land in the
    /// alternate screen, at the cursor, and vanish with it when the terminal is
    /// restored.
    fn shutdown(&mut self) -> Option<String> {
        self.schedule_config_save();
        self.config.last_station = Some(
            STATIONS[self.playing.unwrap_or(self.selected)]
                .key
                .to_string(),
        );
        // Keep the previous corner when the window cannot be asked (Windows
        // Terminal, or a minimised/maximised window): it is still the best
        // guess for the next run.
        if let Some(position) = window::position() {
            self.config.window = Some(position);
        }
        let warning = self
            .config
            .save()
            .err()
            .map(|err| format!("warning: could not save config: {err}"));
        let _ = self.audio_tx.send(AudioCmd::Quit);
        let _ = self.meta_tx.send(MetaCmd::Stop);
        let _ = self.scrobble_tx.send(ScrobbleCmd::Stop);
        let _ = self.discord_tx.send(DiscordCmd::Stop);
        warning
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

pub fn run(config: Config, overrides: Overrides) -> anyhow::Result<()> {
    let mut terminal = ratatui::init();
    let result = run_in(&mut terminal, config, overrides);
    ratatui::restore();
    // Anything the loop could not say while the alternate screen was up is
    // reported here, on the restored terminal.
    if let Some(warning) = result? {
        eprintln!("{warning}");
    }
    Ok(())
}

fn run_in(
    terminal: &mut DefaultTerminal,
    config: Config,
    overrides: Overrides,
) -> anyhow::Result<Option<String>> {
    // `init` enters the alternate screen but never clears it, and the renderer
    // only writes the cells whose content differs from its own buffers, which
    // start blank. Whatever the screen already shows in a cell the layout
    // leaves empty — the leftovers of an earlier session, a character a child
    // process printed — would therefore stay visible in the middle of a panel.
    // One clear before the first frame makes the player start from an empty
    // screen instead of from whatever the console host kept.
    terminal.clear()?;
    // Move the window once, before the first frame: the console window already
    // has its final size, so centring it here needs no second resize.
    window::place(config.window);
    App::new(config, overrides).run(terminal)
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
    // A URL can contain `&`, which the shell would treat as a command
    // separator. Refuse anything that could break out of the quotes instead of
    // trying to escape it.
    if url.contains('"') || url.chars().any(char::is_control) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the URL contains characters that cannot be passed to the browser",
        ));
    }

    #[cfg(target_os = "windows")]
    {
        // `cmd /C start "" <url>` is the portable way to reach the default
        // handler, but `cmd` needs the URL quoted: `Command::arg` escapes for
        // `CommandLineToArgvW`, not for cmd.exe, so pass the quotes verbatim.
        use std::os::windows::process::CommandExt;
        spawn_detached(
            std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .raw_arg(format!("\"{url}\"")),
        )?;
    }
    #[cfg(target_os = "macos")]
    {
        spawn_detached(std::process::Command::new("open").arg(url))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        spawn_detached(std::process::Command::new("xdg-open").arg(url))?;
    }
    Ok(())
}

/// Spawns the launcher without giving it our console. A child inherits the
/// three standard streams by default, and anything it writes (`cmd` complaining
/// about a URL, for one) would land at the cursor in the middle of the
/// alternate screen, where the renderer never repaints a cell it considers
/// empty: the text would stay there, in the middle of a panel.
fn spawn_detached(command: &mut std::process::Command) -> std::io::Result<()> {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
}

/// The two Discord lines that follow the track title: `state`, then the cover
/// caption (`assets.large_text`), which is also the image's hover text.
///
/// Discord prints `large_text` as a line under `state`, not only as the hover
/// text the API documentation describes, so the album only goes there when a
/// cover is on screen: it reads once as the caption line and once on hover.
/// Without a cover there is nothing to hover, and the album stays on the state
/// line so it is not lost. Nothing fills either line when the provider knows no
/// album: the station is deliberately absent, since the profile is about the
/// song and the button already opens the station.
fn presence_lines(cover: Option<&str>, album: Option<&str>) -> (String, Option<String>) {
    let album = album.map(str::trim).filter(|album| !album.is_empty());
    match album {
        Some(album) if cover.is_some_and(|cover| cover.starts_with("https://")) => {
            (String::new(), Some(album.to_string()))
        }
        Some(album) => (album.to_string(), None),
        None => (String::new(), None),
    }
}

/// The volume as a whole percent, matching the value the UI and the status line
/// show for a stored `f32` gain.
fn volume_percent(volume: f32) -> i32 {
    (volume * 100.0).round() as i32
}

/// Applies `delta_percent` whole-point steps to a gain, clamped to the range the
/// mixer accepts: silence up to the 150% boost.
fn stepped_volume(volume: f32, delta_percent: i32) -> f32 {
    ((volume_percent(volume) + delta_percent) as f32 / 100.0).clamp(0.0, 1.5)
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
    fn discord_puts_the_album_on_the_cover_caption() {
        const COVER: Option<&str> = Some("https://www.radiofrance.fr/pikapi/images/abc/400x400");
        const ALBUM: &str = "Now That's What I Call Music! 39";

        // A cover carries the album as its hover text and caption line; the
        // state stays empty so Discord does not print the album twice.
        assert_eq!(
            presence_lines(COVER, Some(ALBUM)),
            (String::new(), Some(ALBUM.to_string()))
        );
        // Without a cover there is nothing to hover: the album goes on the
        // state line.
        assert_eq!(presence_lines(None, Some(ALBUM)), (ALBUM.to_string(), None));
        // FIP publishes no album: no line at all, and never the station name.
        assert_eq!(presence_lines(COVER, None), (String::new(), None));
        assert_eq!(presence_lines(COVER, Some("   ")), (String::new(), None));
        // A cover that `discord.rs` would refuse is not a caption.
        assert_eq!(
            presence_lines(Some("http://insecure.invalid/x.jpg"), Some(ALBUM)),
            (ALBUM.to_string(), None)
        );
    }

    #[test]
    fn open_url_rejects_unescapable_urls() {
        assert!(open_url("https://example.invalid/?a=1&b=2\"&calc").is_err());
        assert!(open_url("https://example.invalid/\nwhoami").is_err());
    }

    #[test]
    fn volume_steps_by_whole_percent() {
        // One step is 1%, and the value lands on an exact percent.
        assert_eq!(volume_percent(stepped_volume(0.50, 1)), 51);
        assert_eq!(volume_percent(stepped_volume(0.51, -1)), 50);
        // Stepping up then down returns to the same gain.
        assert_eq!(stepped_volume(stepped_volume(0.42, 1), -1), 0.42);
        // A hundred steps from 0.85 saturate at the 150% ceiling instead of
        // overshooting, and stepping down from silence stays at silence.
        let mut volume: f32 = 0.85;
        for _ in 0..100 {
            volume = stepped_volume(volume, VOLUME_STEP_PERCENT);
        }
        assert_eq!(volume, 1.5);
        assert_eq!(stepped_volume(0.0, -VOLUME_STEP_PERCENT), 0.0);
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
