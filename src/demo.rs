//! `--demo`: an offline backend with invented music, generated artwork and a
//! simulated player, so the interface can be tried without a Spotify account.

use crate::{backend::Backend, lyrics::parse_lrc, model::*};
use anyhow::{Context as _, Result};
use gpui::SharedString;
use rand::seq::SliceRandom as _;
use std::{
    collections::HashSet,
    sync::Mutex,
    time::{Duration, Instant},
};

const ARTISTS: [(&str, &str); 8] = [
    ("Velvet Arcade", "synthpop"),
    ("Juniper Hale", "indie folk"),
    ("Nocturne Motel", "dream pop"),
    ("Oskar Lindqvist Trio", "jazz"),
    ("Paper Satellites", "indie rock"),
    ("Mira Solane", "r&b"),
    ("Low Tide Radio", "ambient"),
    ("Cassia & the Comets", "soul"),
];

const ALBUMS: [(&str, usize, &str, &str); 16] = [
    ("Neon Weather", 0, "2026-09-18", "album"),
    ("Afterimage", 2, "2025-05-02", "album"),
    ("The Orchard Year", 1, "2024-10-11", "album"),
    ("Blue Hour Sessions", 3, "2023-03-24", "album"),
    ("Signal / Noise", 4, "2026-02-06", "album"),
    ("Honey Static", 5, "2025-11-14", "album"),
    ("Shoreline", 6, "2022-06-17", "album"),
    ("Golden Orbit", 7, "2024-07-26", "album"),
    ("Midnight Vending Machine", 0, "2023-08-04", "album"),
    ("Vacancy", 2, "2026-06-12", "album"),
    ("Letters to the Lake", 1, "2022-04-08", "album"),
    ("Apogee", 4, "2023-10-20", "album"),
    ("Slow Dissolve", 5, "2026-10-30", "single"),
    ("Second Sun", 7, "2025-01-17", "single"),
    ("Foghorn Hymns", 6, "2024-12-06", "album"),
    ("Small Rooms", 3, "2025-09-05", "album"),
];

const WORDS: [&str; 40] = [
    "Glass Elevators", "Lanterns", "Static Bloom", "Coastline", "Paper Moon Motel", "Fever Garden",
    "Satellite Heart", "Wildfire Season", "Half Awake", "The Long Way Down", "Mercury", "Quiet Machines",
    "Tangerine", "Overpass", "Everything in Slow Motion", "Silver Linen", "Ghost Notes", "Polaroid Summer",
    "Northbound", "Undertow", "Velour", "Second Story Window", "Daylight Saving", "Firefly Math",
    "Holding Pattern", "Rosewater", "Telescope", "Low Light", "Marigold", "Avalanche Kids", "Soft Focus",
    "Vanishing Point", "Saltwater", "Kaleidoscope", "Echo Park Rain", "Weightless", "Sundial",
    "Copper Sky", "Night Swimming Lessons", "Last Train Home",
];

const PLAYLISTS: [(&str, &str); 6] = [
    ("Late Night Drive", "Neon, tail lights and open road."),
    ("Sunday Slow", "Coffee first."),
    ("Deep Focus", "No words, no distractions."),
    ("Kitchen Dancing", "Turn it up while the pasta boils."),
    ("Rainy Window", "For grey afternoons."),
    ("New Finds", "Recently added favourites."),
];

const LYRICS: &str = "[00:00.00]
[00:05.00]City lights are folding into morning
[00:10.00]Every window keeps a different sky
[00:15.00]You were drawing maps across the ceiling
[00:20.00]I was learning how to say goodbye
[00:25.00]
[00:29.00]And oh, we turn like weather
[00:34.00]Neon in the rain
[00:38.00]Holding on to never
[00:42.00]Letting go again
[00:47.00]
[00:51.00]There's a song the elevators hum to
[00:56.00]Fourteen floors of memory and glass
[01:01.00]If you're somewhere out there in the static
[01:06.00]Leave a light on, I'll be coming past
[01:11.00]
[01:15.00]And oh, we turn like weather
[01:20.00]Neon in the rain
[01:24.00]Holding on to never
[01:28.00]Letting go again
[01:33.00]
[01:38.00]Slowly, slowly
[01:43.00]The skyline learns our names
[01:48.00]Slowly, slowly
[01:53.00]We are not the same
[01:58.00]
[02:03.00]And oh, we turn like weather
[02:08.00]Neon in the rain
[02:12.00]Holding on forever
[02:16.00]Coming home again";

struct Sim {
    queue: Vec<Track>,
    index: usize,
    context: Option<SharedString>,
    base: u64,
    since: Instant,
    playing: bool,
    shuffle: bool,
    repeat: Repeat,
    volume: u8,
    device: usize,
    saved: HashSet<String>,
    extra: Vec<(String, Track)>,
}

pub struct Demo {
    albums: Vec<(Album, Vec<Track>)>,
    sim: Mutex<Sim>,
}

fn aref(i: usize) -> ArtistRef {
    ArtistRef { id: format!("ar{i}").into(), name: ARTISTS[i].0.into() }
}

fn artist(i: usize) -> Artist {
    Artist {
        id: format!("ar{i}").into(),
        uri: format!("demo:artist:ar{i}").into(),
        name: ARTISTS[i].0.into(),
        art: Some(format!("demo:a{i}").into()),
        genres: vec![ARTISTS[i].1.into()],
    }
}

fn playlist(i: usize) -> Playlist {
    Playlist {
        id: format!("pl{i}").into(),
        uri: format!("demo:playlist:pl{i}").into(),
        title: PLAYLISTS[i].0.into(),
        owner: "You".into(),
        owner_id: "demo".into(),
        description: PLAYLISTS[i].1.into(),
        art: Some(format!("demo:p{i}").into()),
        total: 18 + i,
        collaborative: false,
    }
}

impl Demo {
    pub fn new() -> Self {
        let mut albums = Vec::new();
        for (i, (title, ar, date, kind)) in ALBUMS.iter().enumerate() {
            let n = if *kind == "single" { 2 } else { 9 + i % 4 };
            let a = Album {
                id: format!("al{i}").into(),
                uri: format!("demo:album:al{i}").into(),
                title: (*title).into(),
                artists: vec![aref(*ar)],
                art: Some(format!("demo:{i}").into()),
                released: (*date).into(),
                kind: (*kind).into(),
                total: n,
            };
            let tracks = (0..n)
                .map(|t| Track {
                    id: format!("t{i}-{t}").into(),
                    uri: format!("demo:track:t{i}-{t}").into(),
                    title: WORDS[(i * 7 + t * 3) % WORDS.len()].into(),
                    artists: if t % 5 == 3 { vec![aref(*ar), aref((ar + 3) % 8)] } else { vec![aref(*ar)] },
                    album_id: a.id.clone(),
                    album: a.title.clone(),
                    art: a.art.clone(),
                    duration_ms: 150_000 + ((i * 37 + t * 53) % 130) as u64 * 1000,
                    number: t as u32 + 1,
                    disc: 1,
                    explicit: (i + t) % 6 == 5,
                    playable: true,
                })
                .collect::<Vec<_>>();
            albums.push((a, tracks));
        }
        let queue = albums[0].1.clone();
        let saved = ["demo:track:t0-0", "demo:album:al0", "demo:artist:ar0"].map(String::from).into();
        let sim = Sim {
            queue, index: 0, context: Some("demo:album:al0".into()), base: 30_000, since: Instant::now(),
            playing: true, shuffle: false, repeat: Repeat::Off, volume: 65, device: 0, saved, extra: vec![],
        };
        Demo { albums, sim: Mutex::new(sim) }
    }

    fn playlist_list(&self, i: usize) -> Vec<Track> {
        let all: Vec<&Track> = self.albums.iter().flat_map(|a| &a.1).collect();
        (0..18 + i).map(|k| all[(k * 17 + i * 29) % all.len()].clone()).collect()
    }

    fn by_artist(&self, id: &str) -> Vec<Track> {
        self.albums.iter().flat_map(|a| &a.1).filter(|t| t.artists.iter().any(|a| a.id == id)).cloned().collect()
    }
}

impl Sim {
    fn pos(&self) -> u64 {
        self.base + if self.playing { self.since.elapsed().as_millis() as u64 } else { 0 }
    }
    fn set(&mut self, base: u64) {
        self.base = base;
        self.since = Instant::now();
    }
    fn skip(&mut self) {
        if self.index + 1 < self.queue.len() {
            self.index += 1;
        } else {
            self.index = 0;
            self.playing &= self.repeat != Repeat::Off;
        }
        self.set(0);
    }
    fn advance(&mut self) {
        let len = self.queue.get(self.index).map_or(u64::MAX, |t| t.duration_ms);
        if self.pos() >= len {
            if self.repeat == Repeat::Track { self.set(0) } else { self.skip() }
        }
    }
}

const DEVICES: [(&str, &str); 3] = [("This Mac", "Computer"), ("Living Room", "Speaker"), ("Phone", "Smartphone")];

fn device(i: usize, sim: &Sim) -> Device {
    Device {
        id: format!("d{i}").into(),
        name: DEVICES[i].0.into(),
        kind: DEVICES[i].1.into(),
        active: sim.device == i,
        volume: Some(sim.volume),
    }
}

fn all<T>(items: Vec<T>) -> Page<T> {
    Page { total: items.len(), items, next: None }
}

impl Backend for Demo {
    fn me(&self) -> Result<User> {
        Ok(User { id: "demo".into(), name: "Demo Listener".into() })
    }
    fn home(&self) -> Result<Home> {
        std::thread::sleep(Duration::from_millis(250));
        Ok(Home {
            recent_tracks: self.playlist_list(2),
            recent_albums: [0, 5, 9, 2, 12, 7, 14, 3, 11].iter().map(|i| self.albums[*i].0.clone()).collect(),
            top_tracks: self.playlist_list(5),
            top_artists: (0..8).map(artist).collect(),
        })
    }
    fn saved_albums(&self, _: usize) -> Result<Page<Album>> {
        Ok(all(self.albums.iter().map(|a| a.0.clone()).collect()))
    }
    fn saved_tracks(&self, _: usize) -> Result<Page<Track>> {
        Ok(all(self.albums.iter().flat_map(|a| a.1.clone()).collect()))
    }
    fn followed_artists(&self) -> Result<Vec<Artist>> {
        Ok((0..8).map(artist).collect())
    }
    fn playlists(&self) -> Result<Vec<Playlist>> {
        Ok((0..PLAYLISTS.len()).map(playlist).collect())
    }
    fn album(&self, id: &str) -> Result<Album> {
        Ok(self.albums.iter().find(|a| a.0.id == id).context("Album not found")?.0.clone())
    }
    fn album_tracks(&self, album: &Album, _: usize) -> Result<Page<Track>> {
        Ok(all(self.albums.iter().find(|a| a.0.id == album.id).context("Album not found")?.1.clone()))
    }
    fn playlist(&self, id: &str) -> Result<Playlist> {
        let i: usize = id.trim_start_matches("pl").parse()?;
        (i < PLAYLISTS.len()).then(|| playlist(i)).context("Playlist not found")
    }
    fn playlist_tracks(&self, id: &str, _: usize) -> Result<Page<Track>> {
        let mut t = self.playlist_list(id.trim_start_matches("pl").parse()?);
        t.extend(self.sim.lock().unwrap().extra.iter().filter(|e| e.0 == id).map(|e| e.1.clone()));
        Ok(all(t))
    }
    fn artist(&self, id: &str) -> Result<ArtistDetail> {
        let i: usize = id.trim_start_matches("ar").parse()?;
        let mine = |single: bool| {
            self.albums.iter().map(|a| a.0.clone())
                .filter(|a| a.artists[0].id == id && (a.kind == "single") == single).collect()
        };
        Ok(ArtistDetail {
            artist: artist(i),
            top: self.by_artist(id).into_iter().step_by(2).take(9).collect(),
            albums: mine(false),
            singles: mine(true),
        })
    }
    fn search(&self, query: &str) -> Result<SearchResults> {
        std::thread::sleep(Duration::from_millis(120));
        let q = query.to_lowercase();
        let hit = |s: &str| s.to_lowercase().contains(&q);
        Ok(SearchResults {
            tracks: self.albums.iter().flat_map(|a| &a.1).filter(|t| hit(&t.title) || hit(&t.artist_line())).take(10).cloned().collect(),
            albums: self.albums.iter().map(|a| &a.0).filter(|a| hit(&a.title) || hit(&a.artist_line())).take(10).cloned().collect(),
            artists: (0..8).map(artist).filter(|a| hit(&a.name)).collect(),
            playlists: (0..PLAYLISTS.len()).map(playlist).filter(|p| hit(&p.title)).collect(),
        })
    }
    fn playback(&self) -> Result<Option<Playback>> {
        let mut s = self.sim.lock().unwrap();
        s.advance();
        Ok(Some(Playback {
            track: s.queue.get(s.index).cloned(),
            context_uri: s.context.clone(),
            playing: s.playing,
            progress_ms: s.pos(),
            shuffle: s.shuffle,
            repeat: s.repeat,
            device: Some(device(s.device, &s)),
        }))
    }
    fn queue(&self) -> Result<Vec<Track>> {
        let s = self.sim.lock().unwrap();
        Ok(s.queue.iter().skip(s.index + 1).take(20).cloned().collect())
    }
    fn devices(&self) -> Result<Vec<Device>> {
        let s = self.sim.lock().unwrap();
        Ok((0..DEVICES.len()).map(|i| device(i, &s)).collect())
    }
    fn command(&self, command: Command) -> Result<()> {
        let mut s = self.sim.lock().unwrap();
        match command {
            Command::Play(source) => {
                let (tracks, index, context) = match source {
                    PlaySource::Tracks { tracks, index } => (tracks, index, None),
                    PlaySource::Context { uri, track_uri, .. } => {
                        let id = uri.rsplit(':').next().unwrap_or_default();
                        let tracks = if uri.contains("album") {
                            self.albums.iter().find(|a| a.0.id == id).map(|a| a.1.clone()).unwrap_or_default()
                        } else if uri.contains("artist") {
                            self.by_artist(id)
                        } else {
                            self.playlist_list(id.trim_start_matches("pl").parse().unwrap_or(0))
                        };
                        let at = track_uri.and_then(|u| tracks.iter().position(|t| t.uri == u)).unwrap_or(0);
                        (tracks, at, Some(uri))
                    }
                };
                s.queue = tracks;
                s.index = index;
                s.context = context;
                s.playing = true;
                s.set(0);
                if s.shuffle {
                    let from = s.index + 1;
                    if let Some(rest) = s.queue.get_mut(from..) { rest.shuffle(&mut rand::rng()) }
                }
            }
            Command::Resume => { if !s.playing { let b = s.base; s.set(b); s.playing = true } }
            Command::Pause => { let p = s.pos(); s.set(p); s.playing = false }
            Command::Next => s.skip(),
            Command::Previous => {
                if s.pos() < 3000 { s.index = s.index.saturating_sub(1) }
                s.set(0);
            }
            Command::Seek(ms) => s.set(ms),
            Command::Volume(v) => s.volume = v,
            Command::Shuffle(on) => {
                s.shuffle = on;
                let from = s.index + 1;
                if let Some(rest) = s.queue.get_mut(from..) {
                    if on { rest.shuffle(&mut rand::rng()) }
                }
            }
            Command::Repeat(r) => s.repeat = r,
            Command::Enqueue(t) => { let at = (s.index + 1).min(s.queue.len()); s.queue.insert(at, t) }
            Command::Transfer(id) => s.device = id.trim_start_matches('d').parse().unwrap_or(0),
        }
        Ok(())
    }
    fn is_saved(&self, uri: &str) -> Result<bool> {
        Ok(self.sim.lock().unwrap().saved.contains(uri))
    }
    fn set_saved(&self, uri: &str, saved: bool) -> Result<()> {
        let mut s = self.sim.lock().unwrap();
        if saved { s.saved.insert(uri.into()); } else { s.saved.remove(uri); }
        Ok(())
    }
    fn add_to_playlist(&self, playlist_id: &str, track_uri: &str) -> Result<()> {
        let t = self.albums.iter().flat_map(|a| &a.1).find(|t| t.uri == track_uri).context("Song not found")?;
        self.sim.lock().unwrap().extra.push((playlist_id.into(), t.clone()));
        Ok(())
    }
    fn lyrics(&self, track: &Track) -> Result<Lyrics> {
        Ok(match track.id.as_ref() {
            id if id.ends_with("-5") => Lyrics::Instrumental,
            id if id.ends_with("-6") => Lyrics::Missing,
            _ => Lyrics::Synced(parse_lrc(LYRICS)),
        })
    }
    fn art_bytes(&self, url: &str) -> Result<Vec<u8>> {
        paint(url)
    }
    fn poll_interval(&self) -> Duration {
        Duration::from_secs(1)
    }
}

/// Draws abstract cover art, seeded by the URL.
fn paint(seed: &str) -> Result<Vec<u8>> {
    let mut h = seed.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let mut rnd = move || {
        h ^= h << 13;
        h ^= h >> 7;
        h ^= h << 17;
        (h >> 11) as f32 / (1u64 << 53) as f32
    };
    let hue = rnd();
    let (c1, c2) = (hsl(hue, 0.75, 0.5), hsl(hue + 0.12 + rnd() * 0.2, 0.7, 0.22));
    let blobs: Vec<(f32, f32, f32, [f32; 3], bool)> = (0..5)
        .map(|i| (rnd(), rnd(), 0.12 + rnd() * 0.3, hsl(hue + (rnd() - 0.5) * 0.5, 0.8, 0.4 + rnd() * 0.35), i % 2 == 0))
        .collect();
    let bands = 4.0 + rnd() * 8.0;
    const N: u32 = 480;
    let img = image::RgbImage::from_fn(N, N, |x, y| {
        let (u, v) = (x as f32 / N as f32, y as f32 / N as f32);
        let wave = ((u * bands + (v * 5.0).sin()).sin() * 0.5 + 0.5) * 0.18;
        let t = (v + wave).clamp(0.0, 1.0);
        let mut c: [f32; 3] = std::array::from_fn(|i| c1[i] * (1.0 - t) + c2[i] * t);
        for (bx, by, r, bc, hard) in &blobs {
            let d = ((u - bx).powi(2) + (v - by).powi(2)).sqrt();
            let a = if *hard { ((r - d) * 240.0).clamp(0.0, 0.85) } else { (1.0 - d / (r * 1.6)).clamp(0.0, 1.0) * 0.8 };
            for i in 0..3 {
                c[i] = c[i] * (1.0 - a) + bc[i] * a;
            }
        }
        image::Rgb(c.map(|c| (c * 255.0) as u8))
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let a = s * l.min(1.0 - l);
    [0.0, 8.0, 4.0].map(|n| {
        let k = (n + h.rem_euclid(1.0) * 12.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}
