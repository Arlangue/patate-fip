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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub lastfm: LastFmConfig,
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
}
