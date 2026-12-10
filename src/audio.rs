//! Audio playback.
//!
//! A dedicated thread owns the output device and one [`rodio::Player`]. The
//! HTTP response is pumped into a bounded buffer by another thread, so network
//! jitter never blocks the audio callback and memory use stays bounded.

use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rodio::mixer::Mixer;
use rodio::{Decoder, DeviceSinkBuilder, Player, Source};

/// A little over 20 seconds at 192 kbit/s. Enough to ride out hiccups without
/// letting a paused stream grow without bound.
const BUFFER_CAPACITY: usize = 512 * 1024;
/// Do not hand data to the decoder before this much is buffered (~2.5 s).
const PREBUFFER: usize = 64 * 1024;
const READ_CHUNK: usize = 16 * 1024;
const NETWORK_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub enum AudioCmd {
    Play { url: String, station: String },
    Pause,
    Resume,
    SetVolume(f32),
    Stop,
    Quit,
}

pub enum AudioEvent {
    Ready,
    Started { station: String },
    Paused,
    Stopped,
    Reconnecting(String),
    Error(String),
}

pub fn spawn(volume: f32, events: Sender<AudioEvent>) -> Sender<AudioCmd> {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || worker(cmd_rx, events, volume))
        .expect("spawn audio thread");
    cmd_tx
}

fn worker(commands: Receiver<AudioCmd>, events: Sender<AudioEvent>, initial_volume: f32) {
    let mut sink = match DeviceSinkBuilder::open_default_sink() {
        Ok(sink) => sink,
        Err(err) => {
            let _ = events.send(AudioEvent::Error(format!(
                "could not open audio output: {err}"
            )));
            return;
        }
    };
    sink.log_on_drop(false);
    let mixer = sink.mixer().clone();
    let _ = events.send(AudioEvent::Ready);

    let mut player: Option<Player> = None;
    let mut current: Option<(String, String)> = None;
    let mut volume = initial_volume.clamp(0.0, 1.5);
    let mut paused = false;
    let mut started_at = Instant::now();
    let mut retry_at: Option<Instant> = None;
    let mut empty_since: Option<Instant> = None;

    loop {
        match commands.recv_timeout(Duration::from_millis(250)) {
            Ok(AudioCmd::Play { url, station }) => {
                if let Some(old) = player.take() {
                    old.stop();
                }
                current = Some((url, station.clone()));
                paused = false;
                retry_at = None;
                empty_since = None;
                started_at = Instant::now();
                match start_stream(&mixer, current.as_ref().unwrap(), volume) {
                    Ok(new_player) => {
                        player = Some(new_player);
                        let _ = events.send(AudioEvent::Started { station });
                    }
                    Err(err) => {
                        let _ = events.send(AudioEvent::Error(err));
                        retry_at = Some(Instant::now() + Duration::from_secs(3));
                    }
                }
            }
            Ok(AudioCmd::Pause) => {
                // Drop the connection instead of pausing mid-buffer, so that
                // resuming always returns to the live edge.
                if let Some(player) = player.take() {
                    player.stop();
                }
                paused = true;
                let _ = events.send(AudioEvent::Paused);
            }
            Ok(AudioCmd::Resume) => {
                paused = false;
                retry_at = Some(Instant::now());
                empty_since = None;
            }
            Ok(AudioCmd::SetVolume(value)) => {
                volume = value.clamp(0.0, 1.5);
                if let Some(player) = player.as_ref() {
                    player.set_volume(volume);
                }
            }
            Ok(AudioCmd::Stop) => {
                if let Some(old) = player.take() {
                    old.stop();
                }
                current = None;
                paused = false;
                retry_at = None;
                let _ = events.send(AudioEvent::Stopped);
            }
            Ok(AudioCmd::Quit) => {
                if let Some(old) = player.take() {
                    old.stop();
                }
                return;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        let Some((url, station)) = current.clone() else {
            continue;
        };

        if player.is_none() {
            if paused {
                continue;
            }
            if retry_at.is_none_or(|at| Instant::now() >= at) {
                let _ = events.send(AudioEvent::Reconnecting(station.clone()));
                match start_stream(&mixer, &(url, station.clone()), volume) {
                    Ok(new_player) => {
                        player = Some(new_player);
                        paused = false;
                        empty_since = None;
                        started_at = Instant::now();
                        let _ = events.send(AudioEvent::Started { station });
                    }
                    Err(err) => {
                        let _ = events.send(AudioEvent::Error(err));
                        retry_at = Some(Instant::now() + Duration::from_secs(3));
                    }
                }
            }
            continue;
        }

        let is_empty = player.as_ref().is_some_and(Player::empty);
        if is_empty && !paused && started_at.elapsed() > Duration::from_secs(1) {
            let since = *empty_since.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(2) {
                if let Some(old) = player.take() {
                    old.stop();
                }
                empty_since = None;
                retry_at = Some(Instant::now() + Duration::from_secs(2));
                let _ = events.send(AudioEvent::Reconnecting(station));
            }
        } else {
            empty_since = None;
        }
    }
}

fn start_stream(
    mixer: &Mixer,
    (url, _station): &(String, String),
    volume: f32,
) -> Result<Player, String> {
    let decoder = build_decoder(url)?;
    let player = Player::connect_new(mixer);
    player.set_volume(volume);
    player.append(decoder);
    player.play();
    Ok(player)
}

fn build_decoder(url: &str) -> Result<Decoder<HttpStream>, String> {
    let stream = HttpStream::connect(url)?;
    Decoder::builder()
        .with_data(stream)
        .with_hint("mp3")
        .with_seekable(false)
        .build()
        .map_err(|err| format!("could not start decoder: {err}"))
}

/// Diagnostic used by `--probe`: opens the output device, then decodes a few
/// seconds of the live stream to prove that the whole pipeline works.
pub struct ProbeReport {
    pub samples: u64,
    pub sample_rate: u32,
    pub channels: u16,
    pub device: Result<(), String>,
}

pub fn probe(url: &str, duration: Duration) -> Result<ProbeReport, String> {
    let mut decoder = build_decoder(url)?;
    let sample_rate = decoder.sample_rate().get();
    let channels = decoder.channels().get();

    let started = Instant::now();
    let mut samples = 0u64;
    while started.elapsed() < duration {
        match decoder.next() {
            Some(_) => samples += 1,
            None => break,
        }
    }

    let device = match DeviceSinkBuilder::open_default_sink() {
        Ok(mut sink) => {
            sink.log_on_drop(false);
            Ok(())
        }
        Err(err) => Err(format!("{err}")),
    };

    Ok(ProbeReport {
        samples,
        sample_rate,
        channels,
        device,
    })
}

// ---------------------------------------------------------------------------
// Bounded HTTP stream reader
// ---------------------------------------------------------------------------

struct Shared {
    state: Mutex<State>,
    ready: Condvar,
    stop: AtomicBool,
}

struct State {
    data: VecDeque<u8>,
    eof: bool,
    error: Option<String>,
}

struct HttpStream {
    shared: Arc<Shared>,
    position: u64,
    prebuffered: bool,
}

impl HttpStream {
    fn connect(url: &str) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                data: VecDeque::with_capacity(BUFFER_CAPACITY),
                eof: false,
                error: None,
            }),
            ready: Condvar::new(),
            stop: AtomicBool::new(false),
        });

        let pump_shared = Arc::clone(&shared);
        let url = url.to_string();
        std::thread::Builder::new()
            .name("stream-pump".into())
            .spawn(move || pump(&url, &pump_shared))
            .map_err(|err| format!("could not start stream reader: {err}"))?;

        Ok(Self {
            shared,
            position: 0,
            prebuffered: false,
        })
    }
}

fn pump(url: &str, shared: &Arc<Shared>) {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(NETWORK_TIMEOUT))
        .timeout_global(None)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(concat!("patate-fip/", env!("CARGO_PKG_VERSION")))
        .build();
    let agent = ureq::Agent::new_with_config(config);

    let response = match agent
        .get(url)
        .header("Icy-MetaData", "0")
        .header("accept", "audio/mpeg")
        .call()
    {
        Ok(response) => response,
        Err(err) => return fail(shared, format!("stream request failed: {err}")),
    };

    let mut reader = response.into_body().into_reader();
    let mut chunk = vec![0u8; READ_CHUNK];

    loop {
        if shared.stop.load(Ordering::Relaxed) {
            return;
        }
        match reader.read(&mut chunk) {
            Ok(0) => return finish(shared),
            Ok(n) => {
                let mut state = lock(&shared.state);
                while state.data.len() >= BUFFER_CAPACITY && !shared.stop.load(Ordering::Relaxed) {
                    let (guard, _) = shared
                        .ready
                        .wait_timeout(state, Duration::from_millis(150))
                        .unwrap_or_else(|poison| poison.into_inner());
                    state = guard;
                }
                if shared.stop.load(Ordering::Relaxed) {
                    return;
                }
                state.data.extend(&chunk[..n]);
                drop(state);
                shared.ready.notify_all();
            }
            Err(err) => return fail(shared, format!("stream interrupted: {err}")),
        }
    }
}

fn finish(shared: &Arc<Shared>) {
    let mut state = lock(&shared.state);
    state.eof = true;
    drop(state);
    shared.ready.notify_all();
}

fn fail(shared: &Arc<Shared>, message: String) {
    if shared.stop.load(Ordering::Relaxed) {
        return;
    }
    let mut state = lock(&shared.state);
    state.error = Some(message);
    state.eof = true;
    drop(state);
    shared.ready.notify_all();
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Read for HttpStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut state = lock(&self.shared.state);

        if !self.prebuffered {
            while state.data.len() < PREBUFFER && !state.eof && state.error.is_none() {
                state = self
                    .shared
                    .ready
                    .wait(state)
                    .unwrap_or_else(|poison| poison.into_inner());
            }
            self.prebuffered = true;
        }

        loop {
            if !state.data.is_empty() {
                let count = buffer.len().min(state.data.len());
                for slot in buffer.iter_mut().take(count) {
                    *slot = state.data.pop_front().expect("length checked");
                }
                self.position += count as u64;
                drop(state);
                self.shared.ready.notify_all();
                return Ok(count);
            }
            if let Some(error) = state.error.take() {
                return Err(io::Error::new(io::ErrorKind::ConnectionReset, error));
            }
            if state.eof {
                return Ok(0);
            }
            state = self
                .shared
                .ready
                .wait(state)
                .unwrap_or_else(|poison| poison.into_inner());
        }
    }
}

impl Seek for HttpStream {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        match position {
            SeekFrom::Current(0) => Ok(self.position),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "live streams are not seekable",
            )),
        }
    }
}

impl Drop for HttpStream {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_stream_is_not_seekable() {
        let stream = HttpStream {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    data: VecDeque::new(),
                    eof: true,
                    error: None,
                }),
                ready: Condvar::new(),
                stop: AtomicBool::new(false),
            }),
            position: 0,
            prebuffered: true,
        };
        let mut stream = stream;
        assert_eq!(stream.stream_position().unwrap(), 0);
        assert!(stream.seek(SeekFrom::Start(10)).is_err());
    }

    #[test]
    fn read_returns_eof_after_buffered_bytes() {
        let mut stream = HttpStream {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    data: VecDeque::from(vec![1, 2, 3]),
                    eof: true,
                    error: None,
                }),
                ready: Condvar::new(),
                stop: AtomicBool::new(false),
            }),
            position: 0,
            prebuffered: true,
        };
        let mut buffer = [0u8; 8];
        assert_eq!(stream.read(&mut buffer).unwrap(), 3);
        assert_eq!(&buffer[..3], &[1, 2, 3]);
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.position, 3);
    }
}
