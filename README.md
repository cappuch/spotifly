# spotifly

![](assets/github/music.png)

A native Spotify client for macOS, Linux and Windows in Rust and [GPUI](https://www.gpui.rs).

## Setup (once)

1. At <https://developer.spotify.com/dashboard> create an app, add the redirect URI
   `http://127.0.0.1:8898/callback`, tick Web API, and paste its Client ID into spotifly.
2. Click **Set Up Playback** in the sidebar: download the player, paste your key from
   <https://developer.spotify.com/dashboard/soloist>, then pick "spotifly" from the devices
   list in Spotify on your phone, on the same Wi-Fi.

## Keys

Space play/pause · ⌘←/→ previous/next · ⌘↑/↓ volume · ⌘F search · ⌘[ ⌘] back/forward · ⌘L lyrics ·
⌘U up next · ⌘D love · ⇧⌘F full-screen player · ⌘R reload · Esc close

## Development

```
./scripts/setup-gpui.sh        # prepare the patched GPUI dependency once per checkout
cargo run --release            # sign in with Spotify
cargo run --release -- --demo  # offline, invented music
```

## Showcase
![](assets/github/lyrics.png)

![](assets/github/sidebar-glass.png)
