mod app;
mod audio;
mod config;
mod console;
mod discord;
mod icon;
mod lastfm;
mod metadata;
mod stations;
mod ui;
mod window;

use std::io::Write;

use anyhow::{Context, Result, bail};
use clap::Parser;

use crate::config::Config;
use crate::lastfm::LastFm;
use crate::stations::{STATIONS, find, grouped};

#[derive(Parser, Debug)]
#[command(
    name = "patate-fip",
    version,
    about = "Terminal radio player for La Patate Douce and the FIP webradios, with Last.fm scrobbling",
    long_about = None
)]
struct Cli {
    /// List the available stations and exit.
    #[arg(long)]
    list: bool,

    /// Print the current track of a station and exit (use a key from --list).
    #[arg(long, value_name = "STATION")]
    now: Option<String>,

    /// Log in to Last.fm (opens the authorisation page in a browser).
    #[arg(long)]
    auth: bool,

    /// Save the Last.fm API key, read from stdin, into the config file.
    #[arg(long)]
    set_lastfm_key: bool,

    /// Save the Last.fm API secret, read from stdin, into the config file.
    #[arg(long)]
    set_lastfm_secret: bool,

    /// Save your Discord application id, read from stdin, into the config file.
    #[arg(long)]
    set_discord_client_id: bool,

    /// Station key to start with.
    #[arg(long, value_name = "STATION")]
    station: Option<String>,

    /// Start with scrobbling disabled for this run.
    #[arg(long)]
    no_scrobble: bool,

    /// Force Discord Rich Presence off for this run.
    #[arg(long)]
    no_discord: bool,

    /// Print the configuration file path and its non-secret contents.
    #[arg(long)]
    show_config: bool,

    /// Decode a few seconds of a station and check the audio output device.
    #[arg(long, value_name = "STATION")]
    probe: Option<String>,

    /// Verify the Last.fm key/secret and request signature without logging in.
    #[arg(long)]
    check_lastfm: bool,
}

fn main() -> Result<()> {
    icon::apply();
    // Hold the guard for the whole run: `--now` and the TUI both write UTF-8.
    let _console = console::utf8();
    let cli = Cli::parse();
    let mut config = Config::load();

    if cli.list {
        list_stations();
        return Ok(());
    }

    if cli.set_lastfm_key {
        save_lastfm_key(&mut config)?;
        return Ok(());
    }

    if cli.set_lastfm_secret {
        save_lastfm_secret(&mut config)?;
        return Ok(());
    }

    if cli.set_discord_client_id {
        save_discord_client_id(&mut config)?;
        return Ok(());
    }

    if cli.show_config {
        show_config(&config);
        return Ok(());
    }

    if let Some(key) = cli.probe.as_deref() {
        return run_probe(key);
    }

    if cli.check_lastfm {
        return check_lastfm(&config);
    }

    if let Some(key) = cli.now.as_deref() {
        print_now_playing(key)?;
        return Ok(());
    }

    if cli.auth {
        return run_auth(&mut config);
    }

    if let Some(key) = cli.station.as_deref() {
        if find(key).is_none() {
            bail!("unknown station `{key}` (see `patate-fip --list`)");
        }
        config.last_station = Some(key.to_string());
    }

    app::run(
        config,
        app::Overrides {
            no_scrobble: cli.no_scrobble,
            no_discord: cli.no_discord,
        },
    )
}

fn list_stations() {
    for (group, indexes) in grouped() {
        println!("{group}");
        for index in indexes {
            let station = &STATIONS[index];
            println!(
                "  {:<14} {:<20} {}",
                station.key, station.name, station.tagline
            );
        }
    }
}

fn print_now_playing(key: &str) -> Result<()> {
    let index =
        find(key).with_context(|| format!("unknown station `{key}` (see `patate-fip --list`)"))?;
    let station = &STATIONS[index];
    match metadata::fetch_once(station) {
        Ok(track) => {
            println!("{}", station.name);
            println!("  artist: {}", track.display_artist());
            println!("  title:  {}", track.title);
            if let Some(album) = track.album.as_deref() {
                println!("  album:  {album}");
            }
            if let Some(duration) = track.duration {
                println!("  length: {}:{:02}", duration / 60, duration % 60);
            }
            if let Some(cover) = track.cover.as_deref() {
                println!("  cover:  {cover}");
            }
            Ok(())
        }
        Err(reason) => {
            println!("{}: no track information ({reason})", station.name);
            Ok(())
        }
    }
}

fn save_lastfm_key(config: &mut Config) -> Result<()> {
    println!("No Last.fm API key ships with patate-fip: paste your own.");
    print!("key> ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let key = line.trim();
    if key.is_empty() {
        bail!("no API key provided");
    }
    config.lastfm.api_key = key.to_string();
    config.save()?;
    println!("Saved to {}", Config::path().display());
    println!("The key is stored outside the repository.");
    Ok(())
}

fn save_lastfm_secret(config: &mut Config) -> Result<()> {
    if !config.lastfm.has_key() {
        bail!(
            "set the Last.fm API key first (`patate-fip --set-lastfm-key`); \
             the secret belongs to that key"
        );
    }
    println!(
        "Paste the Last.fm API secret for key {}:",
        config.lastfm.api_key
    );
    print!("secret> ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let secret = line.trim();
    if secret.is_empty() {
        bail!("no secret provided");
    }
    config.lastfm.api_secret = secret.to_string();
    config.save()?;
    println!("Saved to {}", Config::path().display());
    println!("The secret is stored outside the repository.");
    Ok(())
}

fn save_discord_client_id(config: &mut Config) -> Result<()> {
    println!("patate-fip ships a public Discord application id; this replaces it.");
    println!("Create your own at https://discord.com/developers/applications (New Application),");
    println!("then copy its Application ID (a public id, not a secret).");
    print!("application id> ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let id = line.trim();
    if id.is_empty() {
        bail!("no application id provided");
    }
    let mut discord = config.discord.clone();
    discord.client_id = id.to_string();
    if !discord.has_client_id() {
        bail!("`{id}` is not a Discord application id (15 to 21 digits)");
    }
    config.discord.client_id = id.to_string();
    config.save()?;
    println!("Saved to {}", Config::path().display());
    println!("Rich Presence uses it once enabled (`d` in the player, or discord.enabled).");
    Ok(())
}

fn require_lastfm_credentials(config: &Config) -> Result<()> {
    if !config.lastfm.has_key() {
        bail!(
            "the Last.fm API key is missing.\n\
             No key ships with patate-fip: run `patate-fip --set-lastfm-key`, \
             or set LASTFM_API_KEY.\n\
             See the Last.fm section of the README."
        );
    }
    if !config.lastfm.has_secret() {
        bail!(
            "the Last.fm API secret is missing.\n\
             Run `patate-fip --set-lastfm-secret` first, or set LASTFM_API_SECRET."
        );
    }
    Ok(())
}

fn show_config(config: &Config) {
    println!("config: {}", Config::path().display());
    println!("volume: {}", config.volume);
    println!("scrobble_enabled: {}", config.scrobble_enabled);
    println!("discord.enabled: {}", config.discord.enabled);
    println!(
        "discord.client_id: {}",
        if config.discord.has_client_id() {
            config.discord.client_id.as_str()
        } else {
            "(unset)"
        }
    );
    println!("last_station: {:?}", config.last_station);
    match config.window {
        Some(position) => println!("window: {},{}", position.x, position.y),
        None => println!("window: (centre it on the next launch)"),
    }
    println!(
        "lastfm.api_key: {}",
        if config.lastfm.has_key() {
            config.lastfm.api_key.as_str()
        } else {
            "(unset)"
        }
    );
    println!(
        "lastfm.api_secret: {}",
        if config.lastfm.api_secret.is_empty() {
            "(unset)"
        } else {
            "(set)"
        }
    );
    println!(
        "lastfm.session_key: {}",
        if config.lastfm.session_key.is_some() {
            "(set)"
        } else {
            "(unset)"
        }
    );
    println!("lastfm.username: {:?}", config.lastfm.username);
}

fn check_lastfm(config: &Config) -> Result<()> {
    require_lastfm_credentials(config)?;
    let client = LastFm::new(config.lastfm.clone());
    let token = client
        .request_token()
        .context("requesting a Last.fm token")?;
    let shown: String = token.chars().take(8).collect();
    println!("Last.fm signature accepted (request token {shown}…).");
    println!("No account was modified. Use --auth (or press `a` in the player) to authorise it.");
    Ok(())
}

fn run_probe(key: &str) -> Result<()> {
    let index =
        find(key).with_context(|| format!("unknown station `{key}` (see `patate-fip --list`)"))?;
    let station = &STATIONS[index];
    println!(
        "Probing {} ({}) for 4 seconds…",
        station.name, station.stream_url
    );
    let report = audio::probe(station.stream_url, std::time::Duration::from_secs(4))
        .map_err(anyhow::Error::msg)?;
    println!(
        "decoded {} samples ({:.1}s of audio) at {} Hz, {} channel(s)",
        report.samples,
        report.samples as f64 / (report.sample_rate as f64 * report.channels as f64),
        report.sample_rate,
        report.channels
    );
    match report.device {
        Ok(()) => println!("audio output: available"),
        Err(err) => println!("audio output: unavailable ({err})"),
    }
    if report.samples == 0 {
        bail!("the stream produced no audio samples");
    }
    Ok(())
}

fn run_auth(config: &mut Config) -> Result<()> {
    require_lastfm_credentials(config)?;
    let client = LastFm::new(config.lastfm.clone());

    let token = client
        .request_token()
        .context("requesting a Last.fm token")?;
    let url = client.auth_url(&token);
    println!("Authorise this player in your browser:");
    println!("  {url}");
    if let Err(err) = app::open_url(&url) {
        println!("(could not open the browser automatically: {err})");
    }
    println!();
    print!("Press Enter once you have approved the application... ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;

    let (username, session) = client
        .create_session(&token)
        .context("exchanging the token for a session")?;
    config.lastfm.username = Some(username.clone());
    config.lastfm.session_key = Some(session);
    config.save()?;

    println!("Logged in as {username}.");
    if config.lastfm.api_secret.is_empty() {
        println!(
            "Note: the secret came from the environment; set it in {} to keep using it.",
            Config::path().display()
        );
    }
    Ok(())
}
