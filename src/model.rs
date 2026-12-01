//! Plain data types shared by every backend and the UI.

use gpui::SharedString;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistRef {
    pub id: SharedString,
    pub name: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub id: SharedString,
    pub uri: SharedString,
    pub title: SharedString,
    pub artists: Vec<ArtistRef>,
    pub album_id: SharedString,
    pub album: SharedString,
    pub art: Option<SharedString>,
    pub duration_ms: u64,
    pub number: u32,
    pub disc: u32,
    pub explicit: bool,
    pub playable: bool,
}

impl Track {
    pub fn artist_line(&self) -> SharedString {
        join_artists(&self.artists)
    }
}

pub fn join_artists(artists: &[ArtistRef]) -> SharedString {
    artists.iter().map(|a| a.name.as_ref()).collect::<Vec<_>>().join(", ").into()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Album {
    pub id: SharedString,
    pub uri: SharedString,
    pub title: SharedString,
    pub artists: Vec<ArtistRef>,
    pub art: Option<SharedString>,
    /// `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    pub released: SharedString,
    /// "album", "single" or "compilation".
    pub kind: SharedString,
    pub total: usize,
}

impl Album {
    pub fn artist_line(&self) -> SharedString {
        join_artists(&self.artists)
    }
    pub fn year(&self) -> SharedString {
        self.released.split('-').next().unwrap_or_default().to_string().into()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Artist {
    pub id: SharedString,
    pub uri: SharedString,
    pub name: SharedString,
    pub art: Option<SharedString>,
    pub genres: Vec<SharedString>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    pub id: SharedString,
    pub uri: SharedString,
    pub title: SharedString,
    pub owner: SharedString,
    pub owner_id: SharedString,
    pub description: SharedString,
    pub art: Option<SharedString>,
    pub total: usize,
    pub collaborative: bool,
}

#[derive(Clone, Debug)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
    /// Offset of the next page, `None` once everything has been read. Kept
    /// separately from `items.len()` because unplayable rows are filtered out.
    pub next: Option<usize>,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Page { items: Vec::new(), total: 0, next: None }
    }
}

#[derive(Clone, Debug, Default)]
pub struct User {
    pub id: SharedString,
    pub name: SharedString,
}

#[derive(Clone, Debug, Default)]
pub struct Home {
    pub recent_tracks: Vec<Track>,
    pub recent_albums: Vec<Album>,
    pub top_tracks: Vec<Track>,
    pub top_artists: Vec<Artist>,
}

#[derive(Clone, Debug, Default)]
pub struct ArtistDetail {
    pub artist: Artist,
    pub top: Vec<Track>,
    pub albums: Vec<Album>,
    pub singles: Vec<Album>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchResults {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    Context,
    Track,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Repeat::Off => Repeat::Context,
            Repeat::Context => Repeat::Track,
            Repeat::Track => Repeat::Off,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Repeat::Off => "off",
            Repeat::Context => "context",
            Repeat::Track => "track",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Device {
    pub id: SharedString,
    pub name: SharedString,
    pub kind: SharedString,
    pub active: bool,
    pub volume: Option<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Playback {
    pub track: Option<Track>,
    pub context_uri: Option<SharedString>,
    pub playing: bool,
    pub progress_ms: u64,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub device: Option<Device>,
}

/// What to start playing.
#[derive(Clone, Debug)]
pub enum PlaySource {
    /// An album, artist or playlist, optionally starting on a particular track.
    /// `upcoming` is that track and the ones after it, for players that can't
    /// start part-way through a context.
    Context { uri: SharedString, track_uri: Option<SharedString>, upcoming: Vec<Track> },
    /// An ad-hoc list of tracks.
    Tracks { tracks: Vec<Track>, index: usize },
}

#[derive(Clone, Debug)]
pub enum Command {
    Play(PlaySource),
    Resume,
    Pause,
    Next,
    Previous,
    Seek(u64),
    Volume(u8),
    Shuffle(bool),
    Repeat(Repeat),
    Enqueue(Track),
    Transfer(SharedString),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub at_ms: u64,
    pub text: SharedString,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Lyrics {
    Synced(Vec<LyricLine>),
    Plain(Vec<SharedString>),
    Instrumental,
    Missing,
}

pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn fmt_total(ms: u64) -> String {
    let m = ms / 60_000;
    let plural = |n: u64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    match (m / 60, m % 60) {
        (0, m) => plural(m, "minute"),
        (h, 0) => plural(h, "hour"),
        (h, m) => format!("{}, {}", plural(h, "hour"), plural(m, "minute")),
    }
}

/// "2024-03-08" -> "8 March 2024"
pub fn fmt_date(d: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    let p: Vec<&str> = d.split('-').collect();
    let month = p.get(1).and_then(|m| m.parse::<usize>().ok()).and_then(|m| MONTHS.get(m.wrapping_sub(1)));
    match (p.first(), month, p.get(2).and_then(|d| d.parse::<u32>().ok())) {
        (Some(y), Some(m), Some(d)) => format!("{d} {m} {y}"),
        (Some(y), Some(m), None) => format!("{m} {y}"),
        (Some(y), _, _) => y.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formatting() {
        assert_eq!(fmt_time(61_900), "1:01");
        assert_eq!(fmt_time(3_661_000), "1:01:01");
        assert_eq!(fmt_total(3_660_000), "1 hour, 1 minute");
        assert_eq!(fmt_date("2024-03-08"), "8 March 2024");
        assert_eq!(fmt_date("1999"), "1999");
    }
}
