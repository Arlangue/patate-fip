<p align="center">
  <img src="assets/patate-fip.png" width="112"
       alt="patate-fip: a sweet potato broadcasting radio waves">
</p>

# patate-fip

A terminal radio player for **La Patate Douce** and every **FIP** webradio, with
live track information and **Last.fm** scrobbling.

A 100×22 terminal, drawn with the same widgets the player uses:

```
 ((o))  patate·fip                                                            la patate douce · fip 
┌ Stations ───────────────────┐┌ Now playing ──────────────────────────────────────────────────────┐
│ La Patate Douce             ││FIP                                                                │
│   La Patate Douce           ││La radio la plus éclectique du monde                               │
│                             ││                                                                   │
│ FIP                         ││Tonight you might                                                  │
│ > FIP                       ││Synthia                                                            │
│   FIP Rock                  │┌ On air ───────────────────────────────────────────────────────────┐
│   FIP Jazz                  ││███████████████████████████02:14 / 03:43░░░░░░░░░░░░░░░░░░░░░░░░░░░│
│   FIP Groove                │└───────────────────────────────────────────────────────────────────┘
│   FIP Monde                 ││Audio    playing   Volume █████░░░░░ 80%                           │
│   FIP Nouveautés            ││Last.fm  alice · scrobbling on · 3 this session                    │
│   FIP Reggae                ││Ready                                                              │
│   FIP Electro               ││                                                                   │
│   FIP Metal                 ││                                                                   │
│   FIP Pop                   │┌ Session ──────────────────────────────────────────────────────────┐
│   FIP Hip-Hop               ││On air: Synthia — Tonight you might                                │
│   FIP Sacré français        ││On air: L'Impératrice — Pulsar                                     │
│   FIP Cultes                ││On air: Bibi Club — Le feu                                         │
│                             │└───────────────────────────────────────────────────────────────────┘
└─────────────────────────────┘└───────────────────────────────────────────────────────────────────┘
 ↑↓ select · enter play · space pause · +/- vol · m mute · s scrobble · a account · ? help 
```

## Features

- All 13 FIP stations (FIP, Rock, Jazz, Groove, Monde, Nouveautés, Reggae,
  Electro, Metal, Pop, Hip-Hop, Sacré français, Cultes) plus La Patate Douce.
- Now playing: title, artist, album, cover URL, track length and live progress.
- Automatic reconnection at the live edge after a network drop or a pause.
- Last.fm "now playing" updates and scrobbles following Last.fm's radio rules
  (track ≥ 30 s, listened for at least half its length or 4 minutes).
- Discord Rich Presence, **off by default**: a public application id ships, so
  `d` is enough to show the song title as “Listening to `<title>`”, with the
  artist, album, elapsed time, cover art and a button to open the station. Your
  own application id can replace the bundled one.
- Sign in and out of Last.fm without leaving the player (`a`).
- Titles in any script (Thai, CJK, Arabic, …) are shown as the provider sends
  them: on Windows the player switches the console to UTF-8 so the bytes decode
  correctly. The window's font still needs the glyphs — Windows Terminal falls
  back to the installed fonts, the legacy console does not.
- No Last.fm key or secret ships with the player, and the bundled Discord
  application id is public and replaceable; credentials stay in your config
  file, outside the repository.

## Requirements

- Rust 1.85 or newer (edition 2024).
- A working audio output.
- Linux only: ALSA and OpenSSL development headers, for example
  `sudo apt install libasound2-dev libssl-dev pkg-config`.

## Build

```sh
cargo build --release
./target/release/patate-fip
```

On Windows the `.exe` also gets the icon and version metadata: `build.rs` hands
`assets/patate-fip.ico` to `rc.exe` from the Windows SDK (installed with the
MSVC build tools). If the resource compiler is missing the build still succeeds,
just without the icon. The icon is generated, not hand-drawn — redraw it with:

```powershell
powershell -ExecutionPolicy Bypass -File assets/make-icon.ps1
```

Add `-PreviewDir out` to also get a PNG per size. `assets/patate-fip.png` is the
256 px preview used as the logo at the top of this README.

At startup the player also puts that icon on its console window (`src/icon.rs`),
so Task Manager, the taskbar and Alt-Tab show the sweet potato instead of the
generic console icon. Windows Terminal draws its tabs with its own profile icon,
so there the tab keeps the Windows Terminal icon.

The window is also put back where you left it: `src/window.rs` saves the
top-left corner in the config file when the player quits and moves the console
window there on the next run. The first launch — or a saved spot on a screen
that is no longer plugged in — opens centred on the current monitor. Only the
position is remembered, not the size, and Windows Terminal owns its own window
so it ignores both.

## Releases

Prebuilt binaries are published on
[Releases](https://github.com/Arlangue/patate-fip/releases), one file per
platform and nothing else:

| Platform | File |
| --- | --- |
| Windows x86_64 | `patate-fip-vX.Y.Z-windows-x86_64.exe` |
| Linux x86_64 | `patate-fip-vX.Y.Z-linux-x86_64` |
| macOS arm64 | `patate-fip-vX.Y.Z-macos-arm64` |
| macOS x86_64 | `patate-fip-vX.Y.Z-macos-x86_64` |

Download the one for your machine, rename it `patate-fip` (`.exe` on Windows)
and run it. Linux and macOS need `chmod +x` first: release assets are plain
bytes and do not carry the executable bit. `SHA256SUMS` covers every file of the
release. The Linux binary is built on the latest Ubuntu LTS, so it wants a
fairly recent glibc, and the macOS ones are unsigned:
`xattr -d com.apple.quarantine ./patate-fip` lets Gatekeeper run them.

Releases are cut by `.github/workflows/release.yml`, in three ways:

- **From GitHub, no checkout**: *Actions* -> **release** -> *Run workflow*, with
  `bump` set to `patch`, `minor`, `major` or an explicit version such as `0.2.0`.
  The workflow bumps `Cargo.toml`, refreshes `Cargo.lock`, runs fmt and the
  tests, commits `Release v0.2.0`, tags it, then builds and publishes.
- **From a Windows checkout**: `scripts/release.ps1` does that half locally
  (plus clippy) and pushes the tag, which starts the build.
- **From any checkout, by hand**: the four commands below.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/release.ps1 -Version 0.2.0
```

The tag must name the version in `Cargo.toml`, otherwise the build stops before
producing a binary that would lie about `patate-fip --version`. A pre-release
suffix (`0.2.0-rc.1`) publishes a pre-release.

By hand:

```sh
# edit `version` under [package] in Cargo.toml
cargo update --workspace          # refreshes the crate version in Cargo.lock
git commit -am "Release v0.2.0"
git tag -a v0.2.0 -m "patate-fip v0.2.0"
git push origin main --follow-tags
```

## Usage

```sh
patate-fip                     # open the player
patate-fip --station fip-jazz  # start on a given station
patate-fip --list              # list station keys
patate-fip --now fip           # print what is on air and exit
patate-fip --no-scrobble       # disable scrobbling for this run
patate-fip --no-discord        # disable Discord Rich Presence for this run
patate-fip --probe fip         # decode 4 s and test the audio device
patate-fip --set-lastfm-key    # store your own Last.fm API key
patate-fip --set-lastfm-secret # store the matching API secret
patate-fip --set-discord-client-id # store your own Discord application id
```

Keys: `↑`/`↓` (or `k`/`j`) select, `Enter` play, `Space` pause/resume, `x` stop,
`+`/`-` (or `→`/`←`) volume, `m` mute, `s` toggle scrobbling, `d` toggle Discord
Rich Presence, `a` Last.fm account (sign in or out), `r` refresh track info,
`w` open the station website, `?` help, `Esc` quit (or `Ctrl+C`).

## Stations

| Key | Station |
| --- | --- |
| `patate` | La Patate Douce — disco, funk, afro-soul & house |
| `fip` | FIP |
| `fip-rock` | FIP Rock |
| `fip-jazz` | FIP Jazz |
| `fip-groove` | FIP Groove |
| `fip-monde` | FIP Monde |
| `fip-nouveautes` | FIP Nouveautés |
| `fip-reggae` | FIP Reggae |
| `fip-electro` | FIP Electro |
| `fip-metal` | FIP Metal |
| `fip-pop` | FIP Pop |
| `fip-hiphop` | FIP Hip-Hop |
| `fip-sacre` | FIP Sacré français |
| `fip-cultes` | FIP Cultes |

## Last.fm

Scrobbling is optional. **patate-fip ships no Last.fm API key and no secret**:
since 1 December 2026 a key only works for the Last.fm account that owns it, so
every user has to provide their own pair. They are stored in your config file,
outside the repository, and are never committed.

You need an API **key** *and* its API **secret** (the secret is required to sign
every write call). Two ways to get them:

1. **Subscribe to Last.fm Pro** — [Last.fm Pro](https://www.last.fm/pro)
   (€4.99/month or €49.99/year) is what Last.fm now asks from anyone who holds a
   key. Create your own at <https://www.last.fm/api/account/create>; the key
   comes with the secret on the same page.
2. **Reuse a key from another large open-source scrobbler** — some projects
   still publish their key *and* secret in their source. A key on its own is not
   enough here: signing needs the secret too. This works because Last.fm keeps
   the scrobbling methods (`auth.getToken`, `auth.getSession`,
   `track.updateNowPlaying`, `track.scrobble`) free of the Pro requirement, so
   an existing key keeps scrobbling. Remember that such a key belongs to that
   project: it can be revoked or throttled at any moment, and Last.fm's terms
   expect each application to use its own key.

Store them once:

```sh
patate-fip --set-lastfm-key
# paste the key, press Enter
patate-fip --set-lastfm-secret
# paste the secret, press Enter
```

Then authorise the player, either from inside the player or from a shell:

- In the player: press `a`, then `Enter`. The authorisation page opens in your
  browser; approve the application and press `Enter` again. To sign out, press
  `a` and confirm. Signing out deletes the saved session key.
- From a shell: run `patate-fip --auth`. This opens the Last.fm authorisation
  page with a request token. Approve the application, come back to the terminal
  and press Enter. The session key is saved in the config file.

In-app sign-in and sign-out happen on the background Last.fm worker, so playback
never stalls on the network. The config file is rewritten as soon as the session
changes.

Useful diagnostics:

```sh
patate-fip --check-lastfm   # checks key + secret + signature, changes nothing
patate-fip --show-config    # config path and settings (secrets masked)
```

Environment variables override the config file, which is handy for a one-off run
without writing anything to disk:

- `LASTFM_API_KEY`
- `LASTFM_API_SECRET`
- `LASTFM_SESSION_KEY`

Values from the environment take precedence over the config file, including
over a sign-out done in the player: if `LASTFM_SESSION_KEY` is exported, the
player is signed in again at the next start. Unset it to stay signed out.

Config location:

- Windows: `%APPDATA%\patate-fip\config.json`
- macOS: `~/Library/Application Support/patate-fip/config.json`
- Linux: `~/.config/patate-fip/config.json`

On Unix the file is written with mode `0600`.

### Scrobble policy

A track is scrobbled once per airing when it is at least 30 seconds long and has
been heard for `min(duration / 2, 240 s)` while playing. Pausing stops the
counter. Tracks shorter than 30 seconds, adverts, jingles and station
announcements are never scrobbled.

## Discord Rich Presence

Discord Rich Presence is **off by default**, but a **public Discord application
id ships with patate-fip**: it only names the application shown in Discord, it is
not a secret, and it makes the feature usable without any setup. Turn it on with
`d` in the player (the choice is remembered) or with `"enabled": true` in
`config.json`.

You can still use your own Discord application. Create one at
<https://discord.com/developers/applications> (**New Application**; no bot,
server or token is needed), copy its **Application ID** and replace the bundled
one:

```sh
patate-fip --set-discord-client-id
```

or write it to `config.json`:

```json
{ "discord": { "enabled": true, "client_id": "YOUR_APPLICATION_ID" } }
```

`DISCORD_CLIENT_ID` overrides the stored id for one run, and
`PATATE_FIP_DISCORD=1` (`on`) / `0` (`off`) overrides the switch, like the
Last.fm variables. `patate-fip --no-discord` forces it off for one run.

While the Discord desktop app is running, your profile reads **“Listening to
`<track title>`”**; the artist sits on the next line, then the album (or the
station), the elapsed time and the cover art, plus a button that opens the
station website. The same title is used for the status line at the bottom of
Discord's member list. If Discord is not running, or the id is invalid, the
player says so in its own bottom status line and keeps playing; it retries every
30 seconds. `--show-config` prints the stored setting.

Only the local Discord IPC socket is used: the player sends your listening to no
server of its own, needs no Discord account or token, and does the work on a
background thread so playback never waits for Discord. Browsers do not expose
that socket, so the Discord **desktop** app must be running (community clients
such as Vesktop work too). Some of them do not render external cover images even
though the text is correct.

## How it works

- **La Patate Douce** is hosted by RadioKing. The website embeds a cross-origin
  player, so the player uses RadioKing's public widget API:
  `api.radioking.io/widget/radio/radio-jockey/track/current`. The station slug is
  `radio-jockey`. Forced titles and station-name metadata are filtered.
- **FIP** metadata comes from Radio France's own player API:
  `api.radiofrance.fr/livemeta/live/<id>/webrf_webradio_player`. Placeholders
  such as "Le direct" (null `songUuid`) are treated as "no track on air".
- **Streams**: FIP uses the MP3 Icecast mounts on `icecast.radiofrance.fr` with
  the `?id=radiofrance` parameter, which avoids the pre-roll advert. La Patate
  Douce uses the 192 kbit/s RadioKing stream. All streams are MP3, decoded by
  rodio/symphonia; no external player is required.
- **Audio pipeline**: a bounded in-memory buffer (512 KiB) is filled by a
  network thread, so playback survives jitter and memory stays bounded. Audio
  is decoded and played by rodio through the OS output device.

## Project layout

```
src/
  main.rs        CLI, auth flow, diagnostics
  app.rs         TUI state machine and scrobble policy
  ui.rs          ratatui rendering
  stations.rs    station catalogue and stream URLs
  metadata.rs    RadioKing / Radio France now-playing clients
  audio.rs       buffered HTTP -> MP3 decoder -> rodio
  lastfm.rs      signed Last.fm API client and background worker
  discord.rs     Discord Rich Presence over the local IPC socket
  config.rs      JSON config, env overrides, permissions
```

## Troubleshooting

- **"API key missing"** — patate-fip does not carry a key: run
  `patate-fip --set-lastfm-key` or export `LASTFM_API_KEY` (see
  [Last.fm](#lastfm)).
- **"API secret missing"** — run `patate-fip --set-lastfm-secret` or export
  `LASTFM_API_SECRET`.
- **"Invalid API key"** on the authorisation page — the key is not valid any
  more (revoked, or the owning account lost Pro for non-scrobbling methods). Use
  another key.
- **No track info** — the station may be between songs or broadcasting a live
  show. The player retries every 8 seconds; `r` forces a refresh.
- **Discord shows nothing** — it is off by default: press `d`, then check the
  player's `Discord` status line. `not running, retrying` means the Discord
  desktop app is closed or uses a socket the player cannot reach;
  `unavailable, retrying` means it refused the connection (a wrong overridden id
  is the usual cause); `set discord.client_id` means the configured id is not a
  snowflake. The bundled public id needs no setup, but the presence still needs a
  running Discord client; the browser is not enough. `--show-config` prints the
  stored setting.
- **Audio errors** — run `patate-fip --probe fip` to check the output device and
  the stream decoding path.
- **Behind live after a long pause** — this is deliberate: pausing closes the
  connection and resuming reconnects to the live edge.

## License

MIT. See [LICENSE](LICENSE).
