# spotifly

A native Spotify client for macOS, Linux and Windows in Rust and [GPUI](https://www.gpui.rs), laid out like Apple Music.
It plays music itself; the Spotify app doesn't need to be running or installed.

    ./scripts/setup-gpui.sh        # prepare the patched GPUI dependency once per checkout
    cargo run --release            # sign in with Spotify
    cargo run --release -- --demo  # offline, invented music

Run `sh scripts/setup-gpui.sh` first (Git Bash on Windows). Needs Spotify Premium, and one of:

- macOS: Apple Silicon with Xcode's Metal toolchain.
- Linux (x86_64, aarch64): a Vulkan driver, PipeWire or PulseAudio, and the packages listed in
  `.github/workflows/build.yml`. Visualizers use `parec` (pulseaudio-utils).
- Windows (x86_64): the MSVC toolchain and Windows SDK.

Blur is macOS only; elsewhere glass is solid. Output device and sample-rate settings are macOS only.
Shortcuts use Ctrl instead of ⌘ outside macOS. On Linux the player isn't signed, so its download is
trusted on HTTPS alone; macOS and Windows verify Spotify's signature.

## Setup (once)

1. At <https://developer.spotify.com/dashboard> create an app, add the redirect URI
   `http://127.0.0.1:8898/callback`, tick Web API, and paste its Client ID into spotifly.
2. Click **Set Up Playback** in the sidebar: download the player, paste your key from
   <https://developer.spotify.com/dashboard/soloist>, then pick "spotifly" from the devices
   list in Spotify on your phone, on the same Wi-Fi.

## How it works

- `engine.rs` runs [Soloist](https://developer.spotify.com/documentation/soloist), Spotify's headless
  player, as a hidden child process and drives it over a loopback WebSocket. It is downloaded from
  Spotify, never bundled (its terms forbid that), and only run if signed by Spotify (macOS, Windows).
- `api.rs` uses the Web API for browsing, library and starting playback mid-album.
- `lyrics.rs` looks lyrics up on [LRCLIB](https://lrclib.net), which receives the title, artist, album
  and length of each song you play.

Files: `~/spotifly` (macOS, Linux) or `%APPDATA%\spotifly` (Windows) holds the session, settings and player;
artwork is in the system cache folder. A folder from when this was called gpui-spot is moved over on first launch.

## Spotify's limits

Development-mode apps can't list songs in playlists you don't own (they can still be played), search
returns 10 results per type, and there is no top-tracks endpoint, so artist "Top Songs" come from search.

## Keys

Space play/pause · ⌘←/→ previous/next · ⌘↑/↓ volume · ⌘F search · ⌘[ ⌘] back/forward · ⌘L lyrics ·
⌘U up next · ⌘D love · ⇧⌘F full-screen player · ⌘R reload · Esc close

## Visualizers and quality

Settings (⌘,) has output device, 44.1 kHz matching, song cache, artwork, visualizers and look.
Spotify chooses the streaming quality itself; its player has no setting for it.

Visualizers listen to the player through a macOS 14.2+ process tap, without touching its sound. That needs
the "System Audio Recording" permission, which macOS only offers to an app bundle:

    ./scripts/bundle.sh && open target/spotifly.app

Also: ⌘\ sidebar · ⇧⌘V visualizer.

## Packages

`.github/workflows/build.yml` builds a zipped `.app` (Apple Silicon), an `.exe` and an x86_64 AppImage on every
push; they are attached to the run. None are signed with a developer certificate, so macOS and Windows warn on
first open. Locally: `scripts/bundle.sh` (macOS), `scripts/appimage.sh` (Linux).

## Tests

`cargo test`. `ENGINE_TEST_DIR=$(mktemp -d) cargo test real_player -- --ignored` also downloads and runs the real player.
