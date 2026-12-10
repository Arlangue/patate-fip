//! Now-playing lookup for both station providers.
//!
//! The fetchers return a [`Track`] only when the provider has real song metadata.
//! Placeholders ("Le direct", forced station titles, jingles) are rejected so the
//! UI and Last.fm never see them.

use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::stations::{Provider, STATIONS, Station};

const RADIOKING_TRACK_URL: &str =
    "https://api.radioking.io/widget/radio/radio-jockey/track/current";
const RADIOFRANCE_LIVE_URL: &str =
    "https://api.radiofrance.fr/livemeta/live/{id}/webrf_webradio_player";
const RADIOFRANCE_IMAGE_URL: &str = "https://www.radiofrance.fr/pikapi/images/{id}/400x400";

/// How often the watcher asks the provider what is on air.
const POLL_INTERVAL: Duration = Duration::from_secs(8);
const WATCH_DEBOUNCE: Duration = Duration::from_millis(250);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub station_key: String,
    /// Provider-side identifier for this airing. Used to deduplicate scrobbles.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub cover: Option<String>,
    /// Track length in seconds, when the provider knows it.
    pub duration: Option<u32>,
    /// Unix timestamp at which the track started on air, when known.
    pub started_at: Option<i64>,
}

impl Track {
    pub fn dedupe_key(&self) -> String {
        format!("{}:{}", self.station_key, self.id)
    }

    /// Artist shown in the TUI (never empty).
    pub fn display_artist(&self) -> &str {
        if self.artist.is_empty() {
            "\u{2014}"
        } else {
            &self.artist
        }
    }

    /// Last.fm requires a non-empty artist and title.
    pub fn is_scrobbleable(&self) -> bool {
        !self.artist.trim().is_empty() && !self.title.trim().is_empty()
    }
}

pub enum MetaCmd {
    Watch(usize),
    Stop,
}

pub enum MetaEvent {
    Track(Track),
    /// The provider answered but has no song on air (jingle, live show, ...).
    NoTrack(String),
}

/// Starts the polling thread. It only ever has one station under watch; the
/// latest [`MetaCmd::Watch`] wins.
pub fn spawn_worker(events: Sender<MetaEvent>) -> Sender<MetaCmd> {
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("now-playing".into())
        .spawn(move || worker(cmd_rx, events))
        .expect("spawn now-playing thread");
    cmd_tx
}

fn worker(cmds: Receiver<MetaCmd>, events: Sender<MetaEvent>) {
    let agent = build_agent();
    let mut watched: Option<usize> = None;
    let mut next_poll = Instant::now();

    loop {
        let wait = next_poll.saturating_duration_since(Instant::now());
        match cmds.recv_timeout(wait) {
            Ok(MetaCmd::Watch(index)) => {
                watched = Some(index);
                // Debounce rapid cursor movement: only the station left under
                // the cursor after a short pause gets fetched.
                next_poll = Instant::now() + WATCH_DEBOUNCE;
            }
            Ok(MetaCmd::Stop) => return,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Some(index) = watched {
                    let station = &STATIONS[index];
                    let event = match fetch_now_playing(&agent, station) {
                        Ok(track) => MetaEvent::Track(track),
                        Err(reason) => MetaEvent::NoTrack(reason),
                    };
                    if events.send(event).is_err() {
                        return;
                    }
                }
                next_poll = Instant::now() + POLL_INTERVAL;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn build_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(concat!("patate-fip/", env!("CARGO_PKG_VERSION")))
        .build();
    ureq::Agent::new_with_config(config)
}

pub fn fetch_now_playing(agent: &ureq::Agent, station: &Station) -> Result<Track, String> {
    let body = get_json(agent, &track_url(station))?;
    match station.provider {
        Provider::RadioKing => parse_radioking(&body, station),
        Provider::RadioFrance => parse_radiofrance(&body, station),
    }
}

/// One-shot lookup used by the `--now` CLI command.
pub fn fetch_once(station: &Station) -> Result<Track, String> {
    fetch_now_playing(&build_agent(), station)
}

fn track_url(station: &Station) -> String {
    match station.provider {
        Provider::RadioKing => RADIOKING_TRACK_URL.to_string(),
        Provider::RadioFrance => RADIOFRANCE_LIVE_URL.replace("{id}", station.provider_id),
    }
}

fn get_json(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut response = agent
        .get(url)
        .header("accept", "application/json")
        .call()
        .map_err(|err| format!("request failed: {err}"))?;
    response
        .body_mut()
        .read_to_string()
        .map_err(|err| format!("could not read response: {err}"))
}

#[derive(Debug, Deserialize)]
struct RadioKingTrack {
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    artist: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    album: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    is_live: Option<bool>,
    #[serde(default)]
    forced_title: Option<bool>,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    default_cover: Option<bool>,
}

fn parse_radioking(body: &str, station: &Station) -> Result<Track, String> {
    let raw: RadioKingTrack =
        serde_json::from_str(body).map_err(|err| format!("invalid RadioKing response: {err}"))?;

    if raw.forced_title.unwrap_or(false) {
        return Err("station announcement".into());
    }

    let artist = clean(raw.artist.as_deref().unwrap_or_default());
    let title = clean(raw.title.as_deref().unwrap_or_default());
    if title.is_empty() || artist.is_empty() {
        return Err("no track metadata".into());
    }
    if is_station_fluff(&title, station) || is_station_fluff(&artist, station) {
        return Err("station metadata".into());
    }

    let duration = raw
        .duration
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d.round().min(u32::MAX as f64) as u32);
    let cover = raw
        .cover
        .filter(|_| !raw.default_cover.unwrap_or(false))
        .filter(|url| url.starts_with("http"));
    let id = match raw.id {
        Some(id) => id.to_string(),
        None => format!("{}:{}:{}", artist, title, raw.is_live.unwrap_or(false)),
    };

    Ok(Track {
        station_key: station.key.to_string(),
        id,
        title,
        artist,
        album: raw.album.map(|a| clean(&a)).filter(|a| !a.is_empty()),
        cover,
        duration,
        started_at: None,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RadioFranceLive {
    #[serde(default)]
    now: Option<RadioFranceItem>,
    #[serde(default)]
    delay_to_refresh: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RadioFranceItem {
    #[serde(default)]
    first_line: String,
    #[serde(default)]
    second_line: Option<String>,
    #[serde(default)]
    song_uuid: Option<String>,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    start_time: Option<i64>,
    #[serde(default)]
    end_time: Option<i64>,
}

fn parse_radiofrance(body: &str, station: &Station) -> Result<Track, String> {
    let live: RadioFranceLive = serde_json::from_str(body)
        .map_err(|err| format!("invalid Radio France response: {err}"))?;
    let _refresh_hint = live.delay_to_refresh;
    let now = live.now.ok_or_else(|| "no track on air".to_string())?;

    let title = clean(&now.first_line);
    let artist = clean(now.second_line.as_deref().unwrap_or_default());
    if title.is_empty() {
        return Err("no track metadata".into());
    }
    if is_station_fluff(&title, station) {
        return Err("station metadata".into());
    }

    // The provider usually identifies an airing with a song UUID, but it does
    // not always do so (some webradios omit it for part of their playlist). A
    // real track also carries an on-air clock, which placeholders never have,
    // so only reject a payload that has neither.
    let uuid = now
        .song_uuid
        .map(|uuid| uuid.trim().to_string())
        .filter(|uuid| !uuid.is_empty());
    let id = match (uuid, now.start_time) {
        (Some(uuid), _) => uuid,
        (None, Some(start)) => format!("start:{start}"),
        (None, None) => return Err("no track on air".into()),
    };

    let duration = match (now.start_time, now.end_time) {
        (Some(start), Some(end)) if end > start => {
            Some((end - start).clamp(0, u32::MAX as i64) as u32)
        }
        _ => None,
    };

    let cover = now.cover.as_deref().and_then(|cover| {
        let cover = cover.trim();
        if cover.is_empty() {
            None
        } else if cover.starts_with("http") {
            Some(cover.to_string())
        } else {
            Some(RADIOFRANCE_IMAGE_URL.replace("{id}", cover))
        }
    });

    Ok(Track {
        station_key: station.key.to_string(),
        id,
        title,
        artist,
        album: None,
        cover,
        duration,
        started_at: now.start_time,
    })
}

fn clean(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_station_fluff(value: &str, station: &Station) -> bool {
    let value = value.trim().to_lowercase();
    if value.is_empty() {
        return false;
    }
    const GENERIC: &[&str] = &[
        "le direct",
        "en direct",
        "live",
        "la radio",
        "radio",
        "publicité",
        "pub",
        "station id",
    ];
    if GENERIC.contains(&value.as_str()) {
        return true;
    }
    let names = [
        station.name.to_lowercase(),
        "la patate douce radio".to_string(),
        "fip".to_string(),
        "radio france".to_string(),
    ];
    names.contains(&value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stations::find;

    fn station(key: &str) -> &'static Station {
        &STATIONS[find(key).unwrap()]
    }

    #[test]
    fn parses_radioking_track() {
        let body = r#"{
            "id": 68010256,
            "artist": "Camille Yarbrough",
            "title": "Take Yo' Praise",
            "album": null,
            "duration": 243.50,
            "is_live": false,
            "forced_title": false,
            "cover": "https://image.radioking.io/radios/285742/cover/id3/x.jpg",
            "default_cover": false
        }"#;
        let track = parse_radioking(body, station("patate")).unwrap();
        assert_eq!(track.artist, "Camille Yarbrough");
        assert_eq!(track.title, "Take Yo' Praise");
        assert_eq!(track.duration, Some(244));
        assert!(track.cover.is_some());
        assert!(track.is_scrobbleable());
    }

    #[test]
    fn rejects_forced_radioking_title() {
        let body = r#"{"artist":"La Patate Douce","title":"Le direct","forced_title":true}"#;
        assert!(parse_radioking(body, station("patate")).is_err());
    }

    #[test]
    fn rejects_radioking_station_name() {
        let body = r#"{"artist":"La Patate Douce Radio","title":"Purée que c'est bon","forced_title":false}"#;
        assert!(parse_radioking(body, station("patate")).is_err());
    }

    #[test]
    fn ignores_radioking_default_cover() {
        let body =
            r#"{"id":1,"artist":"A","title":"B","cover":"https://x/y.jpg","default_cover":true}"#;
        let track = parse_radioking(body, station("patate")).unwrap();
        assert_eq!(track.cover, None);
    }

    #[test]
    fn parses_radiofrance_track() {
        let body = r#"{
            "prev": [],
            "now": {
                "firstLine": "Tonight you might",
                "secondLine": "Synthia",
                "thirdLine": "FIP",
                "songUuid": "c2f0cb47-ec24-477b-9868-5f5b5e0ca780",
                "cover": "9a0b47f7-8635-4033-af32-41f7aae89e0d",
                "startTime": 1796880382,
                "endTime": 1796880605
            },
            "next": [],
            "delayToRefresh": 70000
        }"#;
        let track = parse_radiofrance(body, station("fip")).unwrap();
        assert_eq!(track.artist, "Synthia");
        assert_eq!(track.title, "Tonight you might");
        assert_eq!(track.duration, Some(223));
        assert_eq!(track.started_at, Some(1796880382));
        assert_eq!(
            track.cover.as_deref(),
            Some(
                "https://www.radiofrance.fr/pikapi/images/9a0b47f7-8635-4033-af32-41f7aae89e0d/400x400"
            )
        );
    }

    #[test]
    fn rejects_radiofrance_placeholder() {
        let body = r#"{
            "prev": [],
            "now": {
                "firstLine": "Le direct",
                "secondLine": "La radio la plus éclectique du monde",
                "thirdLine": "FIP",
                "songUuid": null,
                "cover": "34e98566-058b-428f-a39e-d74bdef1cf77",
                "startTime": null,
                "endTime": null
            },
            "next": [],
            "delayToRefresh": 70000
        }"#;
        assert!(parse_radiofrance(body, station("fip")).is_err());
    }

    #[test]
    fn accepts_radiofrance_track_without_uuid() {
        // Some webradios do not stamp every airing with a song UUID; the on-air
        // clock is enough to identify it.
        let body = r#"{
            "prev": [],
            "now": {
                "firstLine": "Too bad",
                "secondLine": "Jean Tonique",
                "thirdLine": "Groove",
                "songUuid": null,
                "cover": "702162fb-ed9f-4635-bc27-5c7f62e05e11",
                "startTime": 1796885695,
                "endTime": 1796885878
            },
            "next": [],
            "delayToRefresh": 120000
        }"#;
        let track = parse_radiofrance(body, station("fip-groove")).unwrap();
        assert_eq!(track.artist, "Jean Tonique");
        assert_eq!(track.title, "Too bad");
        assert_eq!(track.id, "start:1796885695");
        assert_eq!(track.duration, Some(183));
    }

    #[test]
    fn normalises_whitespace() {
        assert_eq!(clean("  A   B \n C "), "A B C");
    }

    #[test]
    fn every_station_has_a_metadata_provider() {
        for station in STATIONS {
            match station.provider {
                Provider::RadioKing => assert_eq!(station.provider_id, "radio-jockey"),
                Provider::RadioFrance => {
                    assert!(station.provider_id.parse::<u32>().is_ok())
                }
            }
        }
    }
}
