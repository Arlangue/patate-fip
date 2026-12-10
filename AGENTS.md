# AGENTS.md

Instructions for agents working in this repository.

## What this project is

`patate-fip` is a Rust terminal radio player. It streams:

- **La Patate Douce** (`lapatatedouceradio.com`), a RadioKing-hosted station.
- **FIP** and its webradios (`radiofrance.fr/fip`), hosted by Radio France.

It shows the current track (artist / title / album / cover URL) and scrobbles to
Last.fm, including "now playing" updates.

## Build and run

```sh
cargo build
cargo run
cargo run -- --list
cargo run -- --now fip
cargo run -- --auth        # Last.fm login
cargo run -- --probe fip   # decode 4 s + check audio device
cargo run -- --check-lastfm
```

Always run `cargo fmt` and `cargo clippy --all-targets` before committing.
`cargo test` must pass.

## Architecture

| File | Responsibility |
| --- | --- |
| `src/main.rs` | CLI parsing, command dispatch, terminal setup/teardown |
| `src/stations.rs` | Static station catalogue and stream URLs |
| `src/metadata.rs` | Now-playing fetchers: RadioKing widget API, Radio France `livemeta` |
| `src/audio.rs` | Audio thread: HTTP stream -> buffered reader -> rodio MP3 decoder |
| `src/lastfm.rs` | Last.fm API client, request signing, auth, scrobble/now-playing |
| `src/config.rs` | JSON config in the OS config dir, env overrides, session key |
| `src/app.rs` | TUI state machine, key handling, scrobble policy, tick loop |
| `src/ui.rs` | Pure rendering (ratatui widgets), no I/O |

Threading model:

- The main thread owns the terminal and the event loop.
- `audio::spawn` owns the cpal/rodio output. Commands and events travel over
  `std::sync::mpsc`.
- `metadata::spawn_watcher` polls the current station and sends `Track` updates.
- `lastfm::spawn_worker` performs network calls (auth/scrobble) off the UI
  thread. The UI must never block on Last.fm.

## API notes (do not regress)

- **La Patate Douce** is a RadioKing station with slug `radio-jockey`.
  - Now playing: `https://api.radioking.io/widget/radio/radio-jockey/track/current`
  - Streams: `https://api.radioking.io/widget/radio/radio-jockey/stream`
  - The website embeds a cross-origin player, so page scraping does not work.
  - Filter `forced_title` entries and metadata that is just the station name.
- **FIP** now playing:
  `https://api.radiofrance.fr/livemeta/live/<stationId>/webrf_webradio_player`
  - Station ids: FIP 7, Rock 64, Jazz 65, Groove 66, Monde 69, Nouveautés 70,
    Reggae 71, Electro 74, Metal 77, Pop 78, Hip-Hop 95, Sacré français 96,
    Cultes 709.
  - `now` can be a placeholder ("Le direct", null `songUuid`); treat it as
    "no track" rather than displaying it.
  - Cover art: `https://www.radiofrance.fr/pikapi/images/<coverId>/400x400`
- FIP streams are MP3 at
  `https://icecast.radiofrance.fr/<slug>-midfi.mp3?id=radiofrance`.
  The `id=radiofrance` parameter avoids the Icecast pre-roll advert.
- Only MP3 is used on purpose: rodio is built without AAC/ADTS support.

## Last.fm

- **No API key or secret is shipped in the source.** Since 1 December 2026 a
  Last.fm key only works for the account that owns it, so every user supplies
  their own key and secret. Never hardcode either in the repository.
- Both are read from the config file (`lastfm.api_key`, `lastfm.api_secret`) or
  the environment (`LASTFM_API_KEY`, `LASTFM_API_SECRET`), and both are required:
  **the shared secret signs every write call** (`track.scrobble`,
  `track.updateNowPlaying`, `auth.getSession`).
- They are stored via `patate-fip --set-lastfm-key` and
  `patate-fip --set-lastfm-secret` in `%APPDATA%\patate-fip\config.json` (or the
  platform equivalent), outside the git working tree. `config.json` is
  gitignored.
- Missing credentials must degrade gracefully: the player still starts and
  reports which of the two is missing instead of failing.
- `--check-lastfm` validates the key + secret signature by requesting a token;
  it does not modify the account.
- Sign-in and sign-out are available inside the TUI (`a`): the background
  worker requests the token, the UI opens the auth URL, and `Enter` exchanges it
  for a session key (or clears it on sign-out). `--auth` keeps working for the
  shell. Only the worker performs these calls; the UI loop must never block.
- Signature: sort parameters by key, concatenate `key + value`, append the
  secret, take the MD5 hex digest. `format` is *not* signed.
- The scrobble policy: track must be at least 30 seconds long and must have
  been heard for `min(duration / 2, 240s)` while playing. Pauses do not count.
  Each airing is scrobbled at most once (deduplicate by provider track id).

## Code conventions

- Keep modules focused; UI code stays free of network and audio calls.
- Prefer `anyhow` at binary boundaries and `String` error messages across
  thread channels.
- Do not add blocking network calls to the main TUI loop.
- Do not log to stdout/stderr while the alternate screen is active; push
  messages into the app status line instead.
- Test signature generation and metadata parsing with unit tests. Tests must
  not depend on the network.
