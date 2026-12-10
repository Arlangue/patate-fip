//! Persistent configuration.
//!
//! Stored as JSON in the OS config directory. The file contains the Last.fm
//! session key, so it is written with owner-only permissions where the platform
//! supports them.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::window::WindowPosition;

/// No Last.fm API key ships with this player: since 1 December 2026 a key is
/// bound to the Last.fm account that owns it, so every user supplies their own.
/// The key and its shared secret live in the config file, never in the source.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LastFmConfig {
    pub api_key: String,
    pub api_secret: String,
    pub session_key: Option<String>,
    pub username: Option<String>,
}

impl LastFmConfig {
    pub fn has_key(&self) -> bool {
        !self.api_key.trim().is_empty()
    }

    pub fn has_secret(&self) -> bool {
        !self.api_secret.trim().is_empty()
    }

    pub fn has_credentials(&self) -> bool {
        self.has_key() && self.has_secret()
    }

    pub fn is_authenticated(&self) -> bool {
        self.has_credentials()
            && self
                .session_key
                .as_deref()
                .is_some_and(|key| !key.is_empty())
    }

    /// Public key plus secret, with the environment taking precedence.
    pub fn resolved(&self) -> Self {
        let mut resolved = self.clone();
        if let Some(key) = env_non_empty("LASTFM_API_KEY") {
            resolved.api_key = key;
        }
        if let Some(secret) = env_non_empty("LASTFM_API_SECRET") {
            resolved.api_secret = secret;
        }
        if let Some(session) = env_non_empty("LASTFM_SESSION_KEY") {
            resolved.session_key = Some(session);
        }
        resolved
    }
}

/// Public Discord application id the presence is published under by default.
/// It only names the application shown in Discord ("Listening to …"); it is not
/// a secret. `discord.client_id` or `DISCORD_CLIENT_ID` overrides it.
pub const DISCORD_CLIENT_ID: &str = "1580497056504746107";

/// Discord Rich Presence settings.
///
/// Off by default. A public application id ships with the player so turning the
/// presence on only takes `d`; a listener who wants their own application can
/// replace it with `--set-discord-client-id`, `discord.client_id` or
/// `DISCORD_CLIENT_ID`. When the Discord desktop app is running, the player
/// shares the current station and track over the local IPC socket; nothing is
/// sent to a remote server by the player itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordConfig {
    pub enabled: bool,
    pub client_id: String,
}

impl Default for DiscordConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            client_id: DISCORD_CLIENT_ID.to_string(),
        }
    }
}

impl DiscordConfig {
    /// Environment overrides, so a run can be tweaked without touching the file.
    pub fn resolved(&self) -> Self {
        let mut resolved = self.clone();
        if let Some(id) = env_non_empty("DISCORD_CLIENT_ID") {
            resolved.client_id = id;
        }
        if let Some(enabled) = env_flag("PATATE_FIP_DISCORD") {
            resolved.enabled = enabled;
        }
        resolved
    }

    /// Discord client ids are snowflakes: digits only. Refuse anything else
    /// before opening a socket, so a typo degrades to a status line.
    pub fn has_client_id(&self) -> bool {
        let id = self.client_id.trim();
        (15..=21).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub lastfm: LastFmConfig,
    pub discord: DiscordConfig,
    pub volume: f32,
    pub scrobble_enabled: bool,
    pub last_station: Option<String>,
    /// Where the console window was at the end of the last run. `None` means
    /// the next launch centres it; see `window::place`.
    pub window: Option<WindowPosition>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            lastfm: LastFmConfig::default(),
            discord: DiscordConfig::default(),
            volume: 0.85,
            scrobble_enabled: true,
            last_station: None,
            window: None,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("patate-fip")
            .join("config.json")
    }

    pub fn load() -> Self {
        match Self::try_load() {
            Ok(config) => config,
            Err(err) => {
                eprintln!("warning: could not load config ({}); using defaults", err);
                Self::default()
            }
        }
    }

    pub fn try_load() -> Result<Self> {
        let path = Self::path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let content =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let config: Self = serde_json::from_str(&content)
            .with_context(|| format!("parsing {}", path.display()))?;
        Ok(config)
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let content = serde_json::to_string_pretty(self)?;
        fs::write(&path, content).with_context(|| format!("writing {}", path.display()))?;
        restrict_permissions(&path)?;
        Ok(())
    }
}

fn env_non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_flag(name: &str) -> Option<bool> {
    let value = std::env::var(name).ok()?.trim().to_ascii_lowercase();
    match value.as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("securing {}", path.display()))
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &std::path::Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_credentials_are_shipped() {
        let config = Config::default();
        assert!(config.lastfm.api_key.is_empty());
        assert!(config.lastfm.api_secret.is_empty());
        assert!(!config.lastfm.has_key());
        assert!(!config.lastfm.has_credentials());
        assert!(!config.lastfm.is_authenticated());
        assert!(config.scrobble_enabled);
        assert!((0.0..=1.5).contains(&config.volume));
    }

    #[test]
    fn discord_presence_is_off_by_default_but_has_a_public_app_id() {
        let config = Config::default();
        assert!(!config.discord.enabled);
        assert!(config.discord.has_client_id());
        assert_eq!(config.discord.client_id, DISCORD_CLIENT_ID);
    }

    #[test]
    fn discord_client_ids_are_validated() {
        let mut discord = DiscordConfig::default();
        assert!(discord.has_client_id());
        discord.client_id = "  ".into();
        assert!(!discord.has_client_id());
        discord.client_id = "not-a-snowflake".into();
        assert!(!discord.has_client_id());
        discord.client_id = "1580497056504746107".into();
        assert!(discord.has_client_id());
    }

    #[test]
    fn credentials_come_from_the_config_file() {
        let parsed: Config = serde_json::from_str(
            r#"{"lastfm":{"api_key":"key","api_secret":"secret","session_key":"sk"}}"#,
        )
        .unwrap();
        assert!(parsed.lastfm.has_credentials());
        assert!(parsed.lastfm.is_authenticated());
    }

    #[test]
    fn config_round_trips() {
        let mut config = Config {
            volume: 0.5,
            ..Config::default()
        };
        config.lastfm.api_key = "key".into();
        config.lastfm.session_key = Some("abc".into());
        config.lastfm.api_secret = "secret".into();
        let json = serde_json::to_string(&config).unwrap();
        let parsed: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.volume, 0.5);
        assert_eq!(parsed.lastfm.session_key.as_deref(), Some("abc"));
        assert!(parsed.lastfm.is_authenticated());
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let parsed: Config = serde_json::from_str(r#"{"volume":0.25}"#).unwrap();
        assert_eq!(parsed.volume, 0.25);
        assert!(parsed.lastfm.api_key.is_empty());
        assert!(parsed.scrobble_enabled);
        assert!(parsed.window.is_none());
        assert!(!parsed.discord.enabled);
        assert!(parsed.discord.has_client_id());
        assert_eq!(parsed.discord.client_id, DISCORD_CLIENT_ID);
    }

    #[test]
    fn window_position_round_trips() {
        let config = Config {
            window: Some(WindowPosition { x: -120, y: 40 }),
            ..Config::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        let parsed: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.window, Some(WindowPosition { x: -120, y: 40 }));
    }

    #[test]
    fn discord_presence_can_be_enabled_from_the_file() {
        let parsed: Config = serde_json::from_str(
            r#"{"discord":{"enabled":true,"client_id":"1580497056504746107"}}"#,
        )
        .unwrap();
        assert!(parsed.discord.enabled);
        assert!(parsed.discord.has_client_id());
    }
}
