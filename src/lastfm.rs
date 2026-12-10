//! Minimal Last.fm client: signed calls, desktop auth, now-playing and scrobbling.
//!
//! Only `artist`, `track`, `album` and `duration` are sent. Radio streams rarely
//! expose more, and Last.fm fills the rest from its catalogue.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use anyhow::{Result, anyhow};
use serde_json::Value;

use crate::config::LastFmConfig;
use crate::metadata::Track;

const API_URL: &str = "https://ws.audioscrobbler.com/2.0/";
const AUTH_URL: &str = "https://www.last.fm/api/auth/";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

pub struct LastFm {
    config: LastFmConfig,
    agent: ureq::Agent,
}

impl LastFm {
    pub fn new(config: LastFmConfig) -> Self {
        let config = config.resolved();
        let agent_config = ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .user_agent(concat!("patate-fip/", env!("CARGO_PKG_VERSION")))
            // Last.fm returns useful JSON errors on 4xx statuses.
            .http_status_as_error(false)
            .build();
        Self {
            config,
            agent: ureq::Agent::new_with_config(agent_config),
        }
    }

    pub fn has_credentials(&self) -> bool {
        self.config.has_credentials()
    }

    pub fn is_authenticated(&self) -> bool {
        self.config.is_authenticated()
    }

    /// Remember a newly obtained session so later calls sign with it.
    pub fn store_session(&mut self, username: &str, session_key: &str) {
        self.config.username = Some(username.to_string());
        self.config.session_key = Some(session_key.to_string());
    }

    /// Forget the session: subsequent calls are anonymous (and refused).
    pub fn clear_session(&mut self) {
        self.config.username = None;
        self.config.session_key = None;
    }

    /// Step 1 of desktop auth: ask Last.fm for a request token.
    pub fn request_token(&self) -> Result<String> {
        let response = self.call("auth.getToken", Vec::new(), false)?;
        response
            .get("token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| anyhow!("Last.fm did not return a token"))
    }

    /// URL the user must open to approve the token.
    pub fn auth_url(&self, token: &str) -> String {
        format!(
            "{AUTH_URL}?api_key={}&token={}",
            urlencoding::encode(self.config.api_key.trim()),
            urlencoding::encode(token)
        )
    }

    /// Step 2: exchange the approved token for a long-lived session key.
    pub fn create_session(&self, token: &str) -> Result<(String, String)> {
        let response = self.call(
            "auth.getSession",
            vec![("token".to_string(), token.to_string())],
            false,
        )?;
        let session = response
            .get("session")
            .ok_or_else(|| anyhow!("Last.fm did not return a session"))?;
        let name = session
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("Last.fm session has no user name"))?;
        let key = session
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("Last.fm session has no key"))?;
        Ok((name.to_string(), key.to_string()))
    }

    pub fn update_now_playing(&self, track: &Track) -> Result<()> {
        self.call("track.updateNowPlaying", track_params(track), true)?;
        Ok(())
    }

    pub fn scrobble(&self, track: &Track, timestamp: i64) -> Result<()> {
        let mut params = track_params(track);
        params.push(("timestamp".to_string(), timestamp.to_string()));
        let response = self.call("track.scrobble", params, true)?;
        let accepted = response
            .pointer("/scrobbles/@attr/accepted")
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(1);
        if accepted == 0 {
            let ignored = response
                .pointer("/scrobbles/@attr/ignored")
                .and_then(Value::as_str)
                .unwrap_or("?");
            return Err(anyhow!("Last.fm ignored the scrobble ({ignored} ignored)"));
        }
        Ok(())
    }

    fn call(
        &self,
        method: &str,
        extra: Vec<(String, String)>,
        authenticated: bool,
    ) -> Result<Value> {
        if !self.has_credentials() {
            return Err(anyhow!(
                "Last.fm API key or secret is missing (set lastfm.api_key and lastfm.api_secret in the config, or LASTFM_API_KEY and LASTFM_API_SECRET)"
            ));
        }

        let mut params: BTreeMap<String, String> = BTreeMap::new();
        params.insert("api_key".into(), self.config.api_key.trim().to_string());
        params.insert("method".into(), method.to_string());
        if authenticated {
            let session = self
                .config
                .session_key
                .as_deref()
                .filter(|key| !key.is_empty())
                .ok_or_else(|| anyhow!("not logged in to Last.fm (press `a` in the player)"))?;
            params.insert("sk".into(), session.to_string());
        }
        for (key, value) in extra {
            params.insert(key, value);
        }

        let signature = signature(&self.config.api_secret, &params);
        let mut form: Vec<(String, String)> = params.into_iter().collect();
        form.push(("api_sig".into(), signature));
        form.push(("format".into(), "json".into()));

        let response = self
            .agent
            .post(API_URL)
            .send_form(form)
            .map_err(|err| anyhow!("request failed: {err}"))?;
        let status = response.status();
        let mut body = response.into_body();
        let text = body
            .read_to_string()
            .map_err(|err| anyhow!("could not read Last.fm response: {err}"))?;
        let value: Value = serde_json::from_str(&text).map_err(|_| {
            anyhow!(
                "Last.fm returned HTTP {} and a non-JSON body",
                status.as_u16()
            )
        })?;

        if let Some(code) = value.get("error").and_then(Value::as_i64) {
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(anyhow!("Last.fm error {code}: {message}"));
        }
        if !status.is_success() {
            return Err(anyhow!("Last.fm returned HTTP {}", status.as_u16()));
        }
        Ok(value)
    }
}

fn track_params(track: &Track) -> Vec<(String, String)> {
    let mut params = vec![
        ("artist".to_string(), track.artist.trim().to_string()),
        ("track".to_string(), track.title.trim().to_string()),
    ];
    if let Some(album) = track
        .album
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        params.push(("album".to_string(), album.to_string()));
    }
    if let Some(duration) = track.duration.filter(|d| *d > 0) {
        params.push(("duration".to_string(), duration.to_string()));
    }
    params
}

/// Last.fm signature: sorted `key + value` pairs, then the shared secret, MD5 hex.
pub fn signature(api_secret: &str, params: &BTreeMap<String, String>) -> String {
    let mut input = String::new();
    for (key, value) in params {
        input.push_str(key);
        input.push_str(value);
    }
    input.push_str(api_secret);
    format!("{:x}", md5::compute(input.as_bytes()))
}

// ---------------------------------------------------------------------------
// Background worker used by the TUI
// ---------------------------------------------------------------------------

pub enum ScrobbleCmd {
    Configure(LastFmConfig),
    NowPlaying(Track),
    Scrobble {
        track: Track,
        timestamp: i64,
    },
    /// Ask Last.fm for a request token; the worker answers with `SignInUrl`.
    BeginSignIn,
    /// Exchange the pending token for a session key.
    CompleteSignIn,
    /// Drop a pending token that has not been exchanged yet.
    CancelSignIn,
    SignOut,
    Stop,
}

pub enum ScrobbleEvent {
    Scrobbled {
        artist: String,
        title: String,
    },
    Error(String),
    SignInUrl(String),
    SignedIn {
        username: String,
        session_key: String,
    },
    SignedOut,
    SignInFailed(String),
}

pub fn spawn_worker(events: Sender<ScrobbleEvent>) -> Sender<ScrobbleCmd> {
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("lastfm".into())
        .spawn(move || worker(cmd_rx, events))
        .expect("spawn lastfm thread");
    cmd_tx
}

fn worker(cmds: Receiver<ScrobbleCmd>, events: Sender<ScrobbleEvent>) {
    let mut client: Option<LastFm> = None;
    let mut pending_token: Option<String> = None;

    while let Ok(cmd) = cmds.recv() {
        match cmd {
            ScrobbleCmd::Configure(config) => {
                client = Some(LastFm::new(config));
            }
            ScrobbleCmd::BeginSignIn => {
                let Some(client) = client.as_ref() else {
                    let _ = events.send(ScrobbleEvent::SignInFailed(
                        "Last.fm is not configured".into(),
                    ));
                    continue;
                };
                match client.request_token() {
                    Ok(token) => {
                        let url = client.auth_url(&token);
                        pending_token = Some(token);
                        let _ = events.send(ScrobbleEvent::SignInUrl(url));
                    }
                    Err(err) => {
                        let _ = events.send(ScrobbleEvent::SignInFailed(format!("{err}")));
                    }
                }
            }
            ScrobbleCmd::CompleteSignIn => {
                let Some(client) = client.as_mut() else {
                    let _ = events.send(ScrobbleEvent::SignInFailed(
                        "Last.fm is not configured".into(),
                    ));
                    continue;
                };
                let Some(token) = pending_token.clone() else {
                    let _ = events.send(ScrobbleEvent::SignInFailed(
                        "no sign-in is in progress".into(),
                    ));
                    continue;
                };
                match client.create_session(&token) {
                    Ok((username, session_key)) => {
                        pending_token = None;
                        client.store_session(&username, &session_key);
                        let _ = events.send(ScrobbleEvent::SignedIn {
                            username,
                            session_key,
                        });
                    }
                    Err(err) => {
                        // Keep the token: the usual cause is approving too late,
                        // so the user can simply press enter again.
                        let _ = events.send(ScrobbleEvent::SignInFailed(format!(
                            "{err} (approve the request in your browser first)"
                        )));
                    }
                }
            }
            ScrobbleCmd::CancelSignIn => {
                pending_token = None;
            }
            ScrobbleCmd::SignOut => {
                pending_token = None;
                if let Some(client) = client.as_mut() {
                    client.clear_session();
                }
                let _ = events.send(ScrobbleEvent::SignedOut);
            }
            ScrobbleCmd::NowPlaying(track) => {
                if let Some(client) = client.as_ref()
                    && client.is_authenticated()
                    && let Err(err) = client.update_now_playing(&track)
                {
                    let _ = events.send(ScrobbleEvent::Error(format!("now playing: {err}")));
                }
            }
            ScrobbleCmd::Scrobble { track, timestamp } => {
                let Some(client) = client.as_ref() else {
                    let _ = events.send(ScrobbleEvent::Error("Last.fm is not configured".into()));
                    continue;
                };
                match client.scrobble(&track, timestamp) {
                    Ok(()) => {
                        let _ = events.send(ScrobbleEvent::Scrobbled {
                            artist: track.artist.clone(),
                            title: track.title.clone(),
                        });
                    }
                    Err(err) => {
                        let _ = events.send(ScrobbleEvent::Error(format!("scrobble: {err}")));
                    }
                }
            }
            ScrobbleCmd::Stop => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn signature_sorts_keys_and_appends_secret() {
        // md5("api_keyabcmethodauth.getTokensecret")
        let value = signature(
            "secret",
            &params(&[("method", "auth.getToken"), ("api_key", "abc")]),
        );
        assert_eq!(value, "f86444211049e605f18c05a5964aabfc");
    }

    #[test]
    fn signature_is_order_independent() {
        let a = signature(
            "s3cr3t",
            &params(&[("artist", "A"), ("track", "B"), ("api_key", "k")]),
        );
        let b = signature(
            "s3cr3t",
            &params(&[("api_key", "k"), ("track", "B"), ("artist", "A")]),
        );
        assert_eq!(a, b);
    }

    #[test]
    fn signature_changes_with_secret() {
        let params = params(&[("api_key", "abc"), ("method", "auth.getToken")]);
        assert_ne!(signature("one", &params), signature("two", &params));
    }

    #[test]
    fn track_params_omit_empty_values() {
        let track = Track {
            station_key: "fip".into(),
            id: "1".into(),
            title: "Title".into(),
            artist: "Artist".into(),
            album: Some("  ".into()),
            cover: None,
            duration: Some(0),
            started_at: None,
        };
        let params = track_params(&track);
        assert!(params.contains(&("artist".into(), "Artist".into())));
        assert!(params.contains(&("track".into(), "Title".into())));
        assert!(!params.iter().any(|(key, _)| key == "album"));
        assert!(!params.iter().any(|(key, _)| key == "duration"));
    }
}
