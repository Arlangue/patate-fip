//! Discord Rich Presence over the local Discord IPC socket.
//!
//! Discord exposes a small JSON protocol on a named pipe (Windows) or a Unix
//! socket named `discord-ipc-N`: every message is a little-endian `u32` opcode,
//! a little-endian `u32` payload length, then UTF-8 JSON. The handshake names
//! the Discord application, and `SET_ACTIVITY` carries what is on air.
//!
//! The worker thread owns the socket, so the TUI never blocks when Discord is
//! not running, restarts, or is busy. When the connection drops, the next
//! update reconnects on its own.

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::config::DiscordConfig;

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;

/// Discord rejects more than five activity updates per twenty seconds, and the
/// player only changes presence on track or playback changes anyway.
const MIN_UPDATE_INTERVAL: Duration = Duration::from_secs(5);
/// Resend an unchanged activity now and then. Discord forgets the presence when
/// its client restarts, and a periodic write is also how a dead socket is
/// noticed while the track stays the same.
const REFRESH_INTERVAL: Duration = Duration::from_secs(15);
/// No IPC socket at all (Discord closed) or a rejected handshake: polling every
/// few seconds would be wasted work.
const RETRY_UNAVAILABLE: Duration = Duration::from_secs(30);
/// How often an enabled worker checks its timers (reconnect, periodic resend).
/// A disabled worker blocks on its channel instead of waking.
const TICK: Duration = Duration::from_secs(1);

/// Text length limits enforced by Discord's activity object.
const DETAILS_LIMIT: usize = 128;
const ASSET_URL_LIMIT: usize = 300;
const BUTTON_LABEL_LIMIT: usize = 32;
const BUTTON_URL_LIMIT: usize = 512;

/// What the user's Discord profile should show. Built by the app from the
/// current station, track and playback state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presence {
    /// Printed right after "Listening to" on the profile. The track title when
    /// one is on air, so the profile names the song instead of the player app.
    pub name: String,
    /// Artist, or the station tagline when nothing is on air.
    pub details: String,
    pub state: String,
    pub large_image: Option<String>,
    /// Cover caption and hover text. Discord prints it as a line under `state`
    /// as well as on hover, so it must never repeat what `state` already says.
    pub large_text: Option<String>,
    /// Unix seconds. Discord activity timestamps are milliseconds.
    pub started_at: Option<i64>,
    pub ends_at: Option<i64>,
    pub button_label: String,
    pub button_url: String,
}

impl Presence {
    /// The `activity` object of a `SET_ACTIVITY` call. Empty optional fields are
    /// omitted: Discord validates lengths and rejects an empty `state`.
    fn activity_json(&self) -> Value {
        let mut activity = Map::new();
        // 2 is "Listening to <name>" by default; `name` overrides what follows
        // "Listening to", so the song title replaces the application name.
        activity.insert("type".into(), json!(2));
        // 0 = NAME: the member list status also shows `name`, so the title is
        // visible at the bottom of Discord, not just in the profile card.
        activity.insert("status_display_type".into(), json!(0));
        if !self.name.trim().is_empty() {
            activity.insert("name".into(), json!(clip(&self.name, DETAILS_LIMIT)));
        }
        if !self.details.trim().is_empty() {
            activity.insert("details".into(), json!(clip(&self.details, DETAILS_LIMIT)));
        }
        if !self.state.trim().is_empty() {
            activity.insert("state".into(), json!(clip(&self.state, DETAILS_LIMIT)));
        }

        let mut timestamps = Map::new();
        if let Some(start) = self.started_at {
            timestamps.insert("start".into(), json!(start.saturating_mul(1000)));
        }
        if let Some(end) = self.ends_at {
            timestamps.insert("end".into(), json!(end.saturating_mul(1000)));
        }
        if !timestamps.is_empty() {
            activity.insert("timestamps".into(), Value::Object(timestamps));
        }

        let mut assets = Map::new();
        if let Some(url) = self
            .large_image
            .as_deref()
            .filter(|url| url.starts_with("https://"))
        {
            assets.insert("large_image".into(), json!(clip(url, ASSET_URL_LIMIT)));
        }
        if let Some(text) = self
            .large_text
            .as_deref()
            .filter(|text| !text.trim().is_empty())
        {
            assets.insert("large_text".into(), json!(clip(text, DETAILS_LIMIT)));
        }
        if !assets.is_empty() {
            activity.insert("assets".into(), Value::Object(assets));
        }

        if !self.button_label.trim().is_empty() && self.button_url.starts_with("https://") {
            activity.insert(
                "buttons".into(),
                json!([{
                    "label": clip(&self.button_label, BUTTON_LABEL_LIMIT),
                    "url": clip(&self.button_url, BUTTON_URL_LIMIT),
                }]),
            );
        }

        Value::Object(activity)
    }
}

pub enum DiscordCmd {
    /// Toggle the presence without restarting the worker.
    Enabled(bool),
    /// Push the current activity, or clear it with `None`.
    Presence(Option<Presence>),
    Stop,
}

pub enum DiscordEvent {
    Connected,
    /// Enabled but not connected; the payload is a short status note.
    Disconnected(String),
}

/// Starts the IPC worker. The caller passes the resolved configuration (see
/// [`DiscordConfig::resolved`]); the worker stays idle and connected to nothing
/// while the presence is disabled.
pub fn spawn(events: Sender<DiscordEvent>, config: DiscordConfig) -> Sender<DiscordCmd> {
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("discord-rpc".into())
        .spawn(move || worker(cmd_rx, events, config))
        .expect("spawn discord-rpc thread");
    cmd_tx
}

fn worker(cmds: Receiver<DiscordCmd>, events: Sender<DiscordEvent>, config: DiscordConfig) {
    let mut worker = Worker {
        client_id: config.client_id.trim().to_string(),
        enabled: config.enabled,
        desired: None,
        sent: None,
        conn: None,
        next_attempt: Instant::now(),
        next_update: Instant::now(),
        last_sent: Instant::now(),
        reported: None,
    };

    loop {
        // Off by default: with no presence to publish, sleep until a key press
        // or shutdown wakes the worker instead of ticking every second.
        let command = if worker.enabled {
            match cmds.recv_timeout(TICK) {
                Ok(command) => Some(command),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    worker.clear();
                    return;
                }
            }
        } else {
            match cmds.recv() {
                Ok(command) => Some(command),
                Err(_) => {
                    worker.clear();
                    return;
                }
            }
        };

        match command {
            Some(DiscordCmd::Enabled(enabled)) => worker.set_enabled(enabled),
            Some(DiscordCmd::Presence(presence)) => worker.desired = presence,
            Some(DiscordCmd::Stop) => {
                worker.clear();
                return;
            }
            None => {}
        }
        worker.flush(&events);
    }
}

struct Worker {
    client_id: String,
    enabled: bool,
    desired: Option<Presence>,
    /// What Discord currently displays, so unchanged state is not resent.
    sent: Option<Presence>,
    conn: Option<Conn>,
    next_attempt: Instant,
    next_update: Instant,
    /// When the current activity last reached Discord, for the periodic resend.
    last_sent: Instant,
    /// Last state pushed to the app, so events only fire on transitions.
    reported: Option<(bool, String)>,
}

impl Worker {
    fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        self.reported = None;
        if enabled {
            self.next_attempt = Instant::now();
            self.next_update = Instant::now();
        } else {
            self.clear();
        }
    }

    fn flush(&mut self, events: &Sender<DiscordEvent>) {
        if !self.enabled {
            return;
        }
        if !client_id_is_valid(&self.client_id) {
            self.report(events, false, "set discord.client_id");
            return;
        }

        if self.conn.is_none() {
            if Instant::now() < self.next_attempt {
                return;
            }
            self.connect(events);
            if self.conn.is_none() {
                return;
            }
        }

        if self.desired == self.sent
            && (self.desired.is_none() || self.last_sent.elapsed() < REFRESH_INTERVAL)
        {
            return;
        }
        if Instant::now() < self.next_update {
            return;
        }
        self.send(events);
    }

    fn connect(&mut self, events: &Sender<DiscordEvent>) {
        match Conn::open(&self.client_id) {
            Ok(conn) => {
                self.conn = Some(conn);
                // Connected even before the first activity: the status line can
                // say so instead of sitting on "connecting…" until playback.
                self.report(events, true, "");
            }
            Err(err) => {
                self.next_attempt = Instant::now() + RETRY_UNAVAILABLE;
                let note = if err.kind() == io::ErrorKind::NotFound {
                    "not running, retrying"
                } else {
                    "unavailable, retrying"
                };
                self.report(events, false, note);
            }
        }
    }

    fn send(&mut self, events: &Sender<DiscordEvent>) {
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        match conn.set_activity(self.desired.as_ref()) {
            Ok(()) => {
                self.sent = self.desired.clone();
                self.last_sent = Instant::now();
                self.next_update = Instant::now() + MIN_UPDATE_INTERVAL;
                self.report(events, true, "");
            }
            Err(_) => {
                // A rejected handshake, a restarted Discord or a closed pipe all
                // look the same here: drop the socket and try again on the next
                // tick. If Discord is really gone, `connect` backs off for
                // longer.
                self.conn = None;
                self.sent = None;
                self.next_attempt = Instant::now();
                self.report(events, false, "connection lost, retrying");
            }
        }
    }

    /// Clears the profile entry and closes the socket. Best effort: Discord is
    /// allowed to be gone already.
    fn clear(&mut self) {
        if let Some(mut conn) = self.conn.take() {
            let _ = conn.set_activity(None);
            let _ = conn.close();
        }
        self.sent = None;
        self.last_sent = Instant::now();
    }

    fn report(&mut self, events: &Sender<DiscordEvent>, online: bool, note: &str) {
        let state = (online, note.to_string());
        if self.reported.as_ref() == Some(&state) {
            return;
        }
        self.reported = Some(state);
        let event = if online {
            DiscordEvent::Connected
        } else {
            DiscordEvent::Disconnected(note.to_string())
        };
        let _ = events.send(event);
    }
}

fn client_id_is_valid(client_id: &str) -> bool {
    (15..=21).contains(&client_id.len()) && client_id.bytes().all(|byte| byte.is_ascii_digit())
}

/// One Discord IPC connection. Apart from the handshake reply, reads are never
/// issued: Discord tolerates a client that only writes, and a dead socket is
/// detected by the next write, after which the worker reconnects.
struct Conn {
    #[cfg(windows)]
    pipe: std::fs::File,
    #[cfg(unix)]
    stream: std::os::unix::net::UnixStream,
}

impl Conn {
    fn open(client_id: &str) -> io::Result<Self> {
        let mut last_error =
            io::Error::new(io::ErrorKind::NotFound, "Discord IPC socket not found");
        for path in socket_paths() {
            match Self::connect(&path) {
                Ok(mut conn) => match conn.handshake(client_id) {
                    Ok(()) => return Ok(conn),
                    Err(err) => last_error = err,
                },
                Err(err) => last_error = err,
            }
        }
        Err(last_error)
    }

    /// Sends the handshake and waits for Discord's READY frame. Waiting matters:
    /// frames written before Discord has answered the handshake are dropped, so
    /// an activity sent immediately after `connect` would silently never show.
    fn handshake(&mut self, client_id: &str) -> io::Result<()> {
        let payload = json!({ "v": 1, "client_id": client_id }).to_string();
        self.write_frame(OP_HANDSHAKE, &payload)?;

        let (opcode, payload) = self.read_frame()?;
        let reply: Value = serde_json::from_str(&payload).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Discord sent an unreadable handshake reply",
            )
        })?;
        let ready = opcode == OP_FRAME && reply.get("evt").and_then(Value::as_str) == Some("READY");
        if !ready {
            let message = reply
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Discord refused the IPC handshake (check discord.client_id)");
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, message));
        }
        Ok(())
    }

    fn read_frame(&mut self) -> io::Result<(u32, String)> {
        #[cfg(windows)]
        {
            read_frame(&mut self.pipe)
        }
        #[cfg(unix)]
        {
            read_frame(&mut self.stream)
        }
    }

    #[cfg(windows)]
    fn connect(path: &std::path::Path) -> io::Result<Self> {
        let pipe = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?;
        Ok(Self { pipe })
    }

    #[cfg(unix)]
    fn connect(path: &std::path::Path) -> io::Result<Self> {
        Ok(Self {
            stream: std::os::unix::net::UnixStream::connect(path)?,
        })
    }

    fn set_activity(&mut self, activity: Option<&Presence>) -> io::Result<()> {
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity.map(Presence::activity_json),
            },
            "nonce": nonce(),
        });
        self.write_frame(OP_FRAME, &payload.to_string())
    }

    fn close(&mut self) -> io::Result<()> {
        self.write_frame(OP_CLOSE, "{}")
    }

    fn write_frame(&mut self, opcode: u32, payload: &str) -> io::Result<()> {
        self.write_all(&frame(opcode, payload.as_bytes()))
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        #[cfg(windows)]
        {
            // No `flush` here: `File::flush` calls `FlushFileBuffers`, which on a
            // named pipe blocks until the Discord server drains it. Writes are
            // unbuffered anyway.
            self.pipe.write_all(bytes)
        }
        #[cfg(unix)]
        {
            // `UnixStream` is unbuffered too.
            self.stream.write_all(bytes)
        }
    }
}

/// Header for one protocol frame. Split from the socket so it is testable.
fn frame(opcode: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(8 + payload.len());
    bytes.extend_from_slice(&opcode.to_le_bytes());
    bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

fn nonce() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    format!("patate-fip-{}-{nanos}-{count}", std::process::id())
}

#[cfg(windows)]
fn socket_candidates() -> Vec<std::path::PathBuf> {
    (0..10)
        .map(|index| std::path::PathBuf::from(format!(r"\\.\pipe\discord-ipc-{index}")))
        .collect()
}

#[cfg(unix)]
fn socket_candidates() -> Vec<std::path::PathBuf> {
    // Discord runs natively, in Flatpak, in Snap, or as a community client such
    // as Vesktop; each puts `discord-ipc-N` in a different runtime directory.
    const SUBPATHS: [&str; 8] = [
        "",
        "app/com.discordapp.Discord/",
        "app/dev.vencord.Vesktop/",
        ".flatpak/com.discordapp.Discord/xdg-run/",
        ".flatpak/dev.vencord.Vesktop/xdg-run/",
        "snap.discord/",
        "snap.discord-canary/",
        "snap.vesktop/",
    ];

    let mut bases: Vec<std::path::PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .filter(|value| !value.trim().is_empty())
        .map(std::path::PathBuf::from)
        .collect();
    bases.push(std::path::PathBuf::from("/tmp"));

    let mut paths = Vec::new();
    for base in bases {
        for index in 0..10 {
            let name = format!("discord-ipc-{index}");
            for subpath in SUBPATHS {
                paths.push(base.join(subpath).join(&name));
            }
        }
    }
    paths.dedup();
    paths
}

/// Candidates that currently exist. The socket may appear after startup, so
/// `Conn::open` is retried and this is recomputed each time.
fn socket_paths() -> Vec<std::path::PathBuf> {
    socket_candidates()
        .into_iter()
        .filter(|path| path.exists())
        .collect()
}

/// Discord rejects over-long fields; count characters, not bytes.
fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(limit.saturating_sub(1)).collect();
    clipped.push('\u{2026}');
    clipped
}

/// Reads one frame. Discord answers the handshake with a READY frame; the
/// activity replies are never read.
fn read_frame(stream: &mut impl Read) -> io::Result<(u32, String)> {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header)?;
    let opcode = u32::from_le_bytes(header[0..4].try_into().expect("four bytes"));
    let length = u32::from_le_bytes(header[4..8].try_into().expect("four bytes"));
    let mut payload = vec![0u8; length as usize];
    stream.read_exact(&mut payload)?;
    Ok((opcode, String::from_utf8_lossy(&payload).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presence() -> Presence {
        Presence {
            name: "Tonight you might".into(),
            details: "Synthia".into(),
            state: "FIP".into(),
            large_image: Some("https://www.radiofrance.fr/pikapi/images/abc/400x400".into()),
            large_text: Some("FIP".into()),
            started_at: Some(1_796_880_382),
            ends_at: Some(1_796_880_605),
            button_label: "Listen on FIP".into(),
            button_url: "https://www.radiofrance.fr/fip".into(),
        }
    }

    #[test]
    fn frame_is_opcode_length_payload() {
        let bytes = frame(OP_HANDSHAKE, br#"{"v":1}"#);
        assert_eq!(&bytes[0..4], &0u32.to_le_bytes());
        assert_eq!(&bytes[4..8], &7u32.to_le_bytes());
        assert_eq!(&bytes[8..], br#"{"v":1}"#);
    }

    #[test]
    fn activity_names_the_song_and_uses_millisecond_timestamps() {
        let activity = presence().activity_json();
        assert_eq!(activity["type"], 2);
        assert_eq!(activity["status_display_type"], 0);
        assert_eq!(activity["name"], "Tonight you might");
        assert_eq!(activity["details"], "Synthia");
        assert_eq!(activity["state"], "FIP");
        assert_eq!(activity["timestamps"]["start"], 1_796_880_382_000i64);
        assert_eq!(activity["timestamps"]["end"], 1_796_880_605_000i64);
        assert_eq!(activity["assets"]["large_text"], "FIP");
        assert_eq!(activity["buttons"][0]["label"], "Listen on FIP");
    }

    #[test]
    fn activity_omits_empty_or_insecure_fields() {
        let minimal = Presence {
            name: "FIP".into(),
            details: String::new(),
            state: String::new(),
            large_image: Some("http://insecure.invalid/cover.jpg".into()),
            large_text: None,
            started_at: None,
            ends_at: None,
            button_label: String::new(),
            button_url: String::new(),
        };
        let activity = minimal.activity_json();
        assert_eq!(activity["name"], "FIP");
        assert!(activity.get("details").is_none());
        assert!(activity.get("state").is_none());
        assert!(activity.get("timestamps").is_none());
        assert!(activity.get("assets").is_none());
        assert!(activity.get("buttons").is_none());
    }

    #[test]
    fn activity_clips_long_fields_by_characters() {
        let long = "é".repeat(200);
        let mut value = presence();
        value.name = long.clone();
        value.details = long;
        let activity = value.activity_json();
        assert_eq!(activity["name"].as_str().unwrap().chars().count(), 128);
        assert_eq!(activity["details"].as_str().unwrap().chars().count(), 128);
    }

    #[test]
    fn clip_never_splits_a_character() {
        assert_eq!(clip("abc", 5), "abc");
        assert_eq!(clip("abcde", 4), "abc\u{2026}");
        assert_eq!(clip("ééé", 2), "é\u{2026}");
    }

    #[test]
    fn client_ids_look_like_snowflakes() {
        assert!(client_id_is_valid("1580497056504746107"));
        assert!(!client_id_is_valid(""));
        assert!(!client_id_is_valid("1234"));
        assert!(!client_id_is_valid("1580497056504746107x"));
    }

    #[test]
    fn socket_candidates_are_named_like_discord_ipc() {
        let candidates = socket_candidates();
        assert!(candidates.len() >= 10);
        for path in candidates {
            let name = path.file_name().expect("candidate has a file name");
            assert!(
                name.to_string_lossy().starts_with("discord-ipc-"),
                "unexpected candidate: {}",
                path.display()
            );
        }
    }

    #[test]
    fn nonces_differ() {
        assert_ne!(nonce(), nonce());
    }

    #[test]
    fn read_frame_round_trips() {
        let bytes = frame(OP_FRAME, br#"{"cmd":"SET_ACTIVITY"}"#);
        let (opcode, payload) = read_frame(&mut bytes.as_slice()).unwrap();
        assert_eq!(opcode, OP_FRAME);
        assert_eq!(payload, r#"{"cmd":"SET_ACTIVITY"}"#);
    }
}
