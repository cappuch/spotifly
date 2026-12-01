# gpui-spot

A native macOS Spotify client in Rust and [GPUI](https://www.gpui.rs), laid out like Apple Music.
It plays music itself; the Spotify app doesn't need to be running or installed.

    ./scripts/setup-gpui.sh        # prepare the patched GPUI dependency once per checkout
    cargo run --release            # sign in with Spotify
    cargo run --release -- --demo  # offline, invented music

Requires an Apple Silicon Mac, Xcode's Metal toolchain and Spotify Premium.

## Setup (once)

1. At <https://developer.spotify.com/dashboard> create an app, add the redirect URI
   `http://127.0.0.1:8898/callback`, tick Web API, and paste its Client ID into gpui-spot.
2. Click **Set Up Playback** in the sidebar: download the player, paste your key from
   <https://developer.spotify.com/dashboard/soloist>, then pick "gpui-spot" from the devices
   list in Spotify on your phone, on the same Wi-Fi.

## How it works

- `engine.rs` runs [Soloist](https://developer.spotify.com/documentation/soloist), Spotify's headless
  player, as a hidden child process and drives it over a loopback WebSocket. It is downloaded from
  Spotify, never bundled (its terms forbid that), and only run if signed by Spotify.
- `api.rs` uses the Web API for browsing, library and starting playback mid-album.
- `lyrics.rs` looks lyrics up on [LRCLIB](https://lrclib.net), which receives the title, artist, album
  and length of each song you play.

Files: `~/Library/Application Support/gpui-spot` (session, player) and `~/Library/Caches/gpui-spot` (artwork).

## Spotify's limits

Development-mode apps can't list songs in playlists you don't own (they can still be played), search
returns 10 results per type, and there is no top-tracks endpoint, so artist "Top Songs" come from search.

## Keys

Space play/pause · ⌘←/→ previous/next · ⌘↑/↓ volume · ⌘F search · ⌘[ ⌘] back/forward · ⌘L lyrics ·
⌘U up next · ⌘D love · ⇧⌘F full-screen player · ⌘R reload · Esc close

## Equalizer, visualizers and quality

Settings (⌘,) has a ten-band equalizer, output device, 44.1 kHz matching, song cache, artwork and look.
Spotify chooses the streaming quality itself; its player has no setting for it.

The equalizer and visualizers use a macOS 14.2+ process tap on the player, which needs the
"System Audio Recording" permission, and macOS only offers that to an app bundle:

    ./scripts/bundle.sh && open target/gpui-spot.app

With both off, the tap doesn't exist and sound goes straight to the hardware.
Also: ⌘\\ sidebar · ⇧⌘V visualizer.

## Tests

`cargo test`. `ENGINE_TEST_DIR=$(mktemp -d) cargo test real_player -- --ignored` also downloads and runs the real player.
