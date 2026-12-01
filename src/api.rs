//! Spotify Web API client, limited to endpoints still open to development-mode
//! apps after the February 2026 changes.

use crate::{auth::{self, Session}, backend::Backend, engine::Engine, lyrics, model::*};
use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Read as _,
    sync::Mutex,
    time::{Duration, Instant},
};

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(concat!("gpui-spot/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .build()
}

pub struct Spotify {
    agent: ureq::Agent,
    base: String,
    session: Mutex<Session>,
    /// Set by a 429; until then calls fail fast instead of piling on.
    blocked_until: Mutex<Option<Instant>>,
    /// The device playing elsewhere, if any, as last reported by Spotify.
    device: Mutex<Option<String>>,
    engine: Option<std::sync::Arc<Engine>>,
    albums: Mutex<HashMap<String, Album>>,
}

#[derive(Debug)]
struct ApiError {
    status: u16,
    reason: String,
    message: String,
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.status, self.reason.as_str()) {
            (_, "QUOTA_EXCEEDED") => f.write_str("Spotify API quota exceeded for this app; try again later"),
            (_, "PREMIUM_REQUIRED") => f.write_str("Spotify Premium is required for playback control"),
            (_, "NO_ACTIVE_DEVICE") => f.write_str("No Spotify device is available"),
            (429, _) => f.write_str("Spotify is rate limiting requests; try again shortly"),
            _ => write!(f, "{} ({})", self.message, self.status),
        }
    }
}
impl std::error::Error for ApiError {}

fn status_of(e: &anyhow::Error) -> Option<u16> {
    e.downcast_ref::<ApiError>().map(|e| e.status)
}

impl Spotify {
    pub fn new(session: Session, engine: Option<std::sync::Arc<Engine>>) -> Self {
        Spotify {
            agent: agent(),
            base: auth::endpoint("GPUI_SPOT_API_BASE", "https://api.spotify.com/v1"),
            session: Mutex::new(session),
            blocked_until: Mutex::new(None),
            device: Mutex::new(None),
            engine,
            albums: Mutex::new(HashMap::new()),
        }
    }

    /// Returns a valid access token. Holding the lock across the refresh means
    /// concurrent callers share one refresh; the token rotates on use.
    fn token(&self, rejected: Option<&str>) -> Result<String> {
        let mut s = self.session.lock().unwrap();
        if s.expires_at < auth::now() + 60 || rejected == Some(s.access_token.as_str()) {
            s.refresh(&self.agent)?;
        }
        Ok(s.access_token.clone())
    }

    fn call(&self, method: &str, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value> {
        let until = *self.blocked_until.lock().unwrap();
        if let Some(wait) = until.and_then(|u| u.checked_duration_since(Instant::now())) {
            if wait > Duration::from_secs(5) {
                bail!(ApiError { status: 429, reason: String::new(), message: String::new() });
            }
            std::thread::sleep(wait);
        }
        let mut rejected: Option<String> = None;
        for attempt in 0..3 {
            let token = self.token(rejected.as_deref())?;
            let mut req = self
                .agent
                .request(method, &format!("{}{path}", self.base))
                .set("Authorization", &format!("Bearer {token}"));
            for (k, v) in query {
                req = req.query(k, v);
            }
            let res = match &body {
                Some(b) => req.send_json(b),
                None if method == "GET" => req.call(),
                None => req.send_bytes(&[]),
            };
            match res {
                Ok(r) => {
                    let text = r.into_string()?;
                    // Player commands reply with nothing, or a bare non-JSON id.
                    return Ok(match serde_json::from_str(&text) {
                        Ok(v) => v,
                        Err(e) if method == "GET" && !text.trim().is_empty() => return Err(e.into()),
                        Err(_) => Value::Null,
                    });
                }
                Err(ureq::Error::Status(401, _)) if attempt == 0 => rejected = Some(token),
                Err(ureq::Error::Status(429, r)) => {
                    let wait = r.header("Retry-After").and_then(|h| h.parse().ok()).unwrap_or(2u64);
                    *self.blocked_until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(wait));
                    if wait > 5 || attempt == 2 {
                        return Err(api_error(429, r).into());
                    }
                    std::thread::sleep(Duration::from_secs(wait));
                }
                Err(ureq::Error::Status(code, _)) if code >= 500 && method == "GET" && attempt < 2 => {
                    std::thread::sleep(Duration::from_millis(400 << attempt));
                }
                Err(ureq::Error::Status(code, r)) => return Err(api_error(code, r).into()),
                Err(e) => return Err(anyhow!("Can't reach Spotify: {}", transport(e))),
            }
        }
        bail!("Spotify did not respond")
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.call("GET", path, query, None)
    }

    /// GET a page, retrying with the smaller page size if the app's quota tier
    /// rejects the larger one.
    fn get_page(&self, path: &str, offset: usize, extra: &[(&str, &str)]) -> Result<Value> {
        let offset = offset.to_string();
        let query = |limit: &'static str| {
            let mut q = vec![("limit", limit), ("offset", offset.as_str())];
            q.extend_from_slice(extra);
            q
        };
        match self.get(path, &query("50")) {
            Err(e) if status_of(&e) == Some(400) => self.get(path, &query("10")),
            r => r,
        }
    }

    fn player(&self, method: &str, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<()> {
        let send = |device: Option<&str>| {
            let mut q = query.to_vec();
            if let Some(d) = device {
                q.push(("device_id", d));
            }
            self.call(method, path, &q, body.clone()).map(|_| ())
        };
        let known = self.device.lock().unwrap().clone();
        match send(known.as_deref()) {
            Err(e) if status_of(&e) == Some(404) => {
                let id = self.wake_device()?;
                let result = send(Some(&id));
                *self.device.lock().unwrap() = Some(id);
                result
            }
            r => r,
        }
    }

    /// Finds something to play on, preferring this Mac.
    fn wake_device(&self) -> Result<String> {
        let devices = self.devices()?;
        let usable = || devices.iter().filter(|d| !d.id.is_empty());
        let pick = usable().find(|d| d.active).or_else(|| usable().find(|d| self.is_engine(d))).or_else(|| usable().next());
        match pick {
            Some(d) => Ok(d.id.to_string()),
            None => bail!("Nothing to play on yet. Click “Set Up Playback” in the sidebar."),
        }
    }

    fn is_engine(&self, d: &Device) -> bool {
        self.engine.as_ref().is_some_and(|e| {
            e.device_id().as_deref() == Some(d.id.as_ref()) || d.name == crate::engine::DEVICE_NAME
        })
    }

    /// The built-in player, when it should handle playback: it's already
    /// playing, or nothing else is.
    fn local(&self) -> Option<&Engine> {
        let e = self.engine.as_deref().filter(|e| e.ready())?;
        (e.active() || self.device.lock().unwrap().is_none()).then_some(e)
    }

    fn play_local(&self, engine: &Engine, source: PlaySource) -> Result<()> {
        match source {
            PlaySource::Context { uri, track_uri: None, .. } if !uri.starts_with("spotify:artist:") => engine.play_uri(&uri),
            // Soloist can't start inside a context, play an artist, or take a
            // list, so ask Spotify to do it on this device; failing that, queue.
            source => {
                engine.activate()?;
                let (body, fallback) = play_body(&source);
                let remote = self.engine_device().and_then(|id| {
                    self.call("PUT", "/me/player/play", &[("device_id", &id)], Some(body))
                });
                match remote {
                    Ok(_) => Ok(()),
                    Err(e) if fallback.is_empty() => Err(e),
                    Err(_) => engine.play_list(&fallback.iter().map(|u| u.as_ref()).collect::<Vec<_>>()),
                }
            }
        }
    }

    /// The id Spotify's servers use for the built-in player.
    fn engine_device(&self) -> Result<String> {
        let v = self.get("/me/player/devices", &[])?;
        let devices: Vec<Device> = arr(&v["devices"]).iter().map(device).collect();
        let found = devices.iter().find(|d| !d.id.is_empty() && self.is_engine(d));
        Ok(found.context("The built-in player isn't listed by Spotify yet")?.id.to_string())
    }
}

/// The request body for a play command, and the songs it amounts to.
fn play_body(source: &PlaySource) -> (Value, Vec<gpui::SharedString>) {
    match source {
        PlaySource::Context { uri, track_uri, upcoming } => {
            let mut body = json!({ "context_uri": uri.as_ref() });
            if let Some(t) = track_uri {
                body["offset"] = json!({ "uri": t.as_ref() });
            }
            (body, upcoming.iter().map(|t| t.uri.clone()).collect())
        }
        PlaySource::Tracks { tracks, index } => {
            // Keep the request bounded by sending a window from the chosen song on.
            let uris: Vec<_> = tracks.iter().skip(*index).take(100).map(|t| t.uri.clone()).collect();
            (json!({ "uris": uris.iter().map(|u| u.as_ref()).collect::<Vec<&str>>() }), uris)
        }
    }
}

fn transport(e: ureq::Error) -> String {
    match e {
        ureq::Error::Transport(t) => t.message().map(str::to_string).unwrap_or_else(|| t.kind().to_string()),
        e => e.to_string(),
    }
}

fn api_error(status: u16, r: ureq::Response) -> ApiError {
    let text = r.into_string().unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let message = v["error"]["message"].as_str().unwrap_or(text.trim());
    ApiError {
        status,
        reason: v["error"]["reason"].as_str().unwrap_or_default().to_string(),
        message: if message.is_empty() { "Spotify request failed".into() } else { message.chars().take(200).collect() },
    }
}

// ---- JSON -> model ---------------------------------------------------------

fn s(v: &Value) -> gpui::SharedString {
    v.as_str().unwrap_or_default().to_string().into()
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Picks the smallest image of at least 300px, else the largest available.
fn art(v: &Value) -> Option<gpui::SharedString> {
    let w = |i: &&Value| i["width"].as_u64().unwrap_or(0);
    let images = arr(&v["images"]);
    images
        .iter()
        .filter(|i| w(i) >= 300)
        .min_by_key(w)
        .or_else(|| images.iter().max_by_key(w))
        .and_then(|i| i["url"].as_str())
        .map(|u| u.to_string().into())
}

fn artists(v: &Value) -> Vec<ArtistRef> {
    arr(v).iter().map(|a| ArtistRef { id: s(&a["id"]), name: s(&a["name"]) }).collect()
}

fn album(v: &Value) -> Option<Album> {
    v["id"].as_str()?;
    Some(Album {
        id: s(&v["id"]),
        uri: s(&v["uri"]),
        title: s(&v["name"]),
        artists: artists(&v["artists"]),
        art: art(v),
        released: s(&v["release_date"]),
        kind: s(&v["album_type"]),
        total: v["total_tracks"].as_u64().unwrap_or(0) as usize,
    })
}

/// `None` for local files, podcast episodes and the nulls Spotify leaves where
/// a track was withdrawn.
fn track(v: &Value) -> Option<Track> {
    v["id"].as_str()?;
    if v["type"].as_str().is_some_and(|t| t != "track") {
        return None;
    }
    Some(Track {
        id: s(&v["id"]),
        uri: s(&v["uri"]),
        title: s(&v["name"]),
        artists: artists(&v["artists"]),
        album_id: s(&v["album"]["id"]),
        album: s(&v["album"]["name"]),
        art: art(&v["album"]),
        duration_ms: v["duration_ms"].as_u64().unwrap_or(0),
        number: v["track_number"].as_u64().unwrap_or(0) as u32,
        disc: v["disc_number"].as_u64().unwrap_or(1) as u32,
        explicit: v["explicit"].as_bool().unwrap_or(false),
        playable: v["is_playable"].as_bool().unwrap_or(true),
    })
}

fn artist(v: &Value) -> Option<Artist> {
    v["id"].as_str()?;
    Some(Artist {
        id: s(&v["id"]),
        uri: s(&v["uri"]),
        name: s(&v["name"]),
        art: art(v),
        genres: arr(&v["genres"]).iter().map(s).collect(),
    })
}

fn playlist(v: &Value) -> Option<Playlist> {
    v["id"].as_str()?;
    // Renamed from `tracks` to `items` in February 2026.
    let items = if v["items"].is_object() { &v["items"] } else { &v["tracks"] };
    Some(Playlist {
        id: s(&v["id"]),
        uri: s(&v["uri"]),
        title: s(&v["name"]),
        owner: s(&v["owner"]["display_name"]),
        owner_id: s(&v["owner"]["id"]),
        description: strip_html(v["description"].as_str().unwrap_or_default()).into(),
        art: art(v),
        total: items["total"].as_u64().unwrap_or(0) as usize,
        collaborative: v["collaborative"].as_bool().unwrap_or(false),
    })
}

/// Playlist descriptions contain anchors and escaped entities.
fn strip_html(src: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in src.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    for (a, b) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#x27;", "'"), ("&#39;", "'"), ("&#x2F;", "/"), ("&amp;", "&")] {
        out = out.replace(a, b);
    }
    out
}

fn page<T>(v: &Value, offset: usize, f: impl Fn(&Value) -> Option<T>) -> Page<T> {
    let raw = arr(&v["items"]);
    let total = v["total"].as_u64().unwrap_or(0) as usize;
    let end = offset + raw.len();
    Page {
        items: raw.iter().filter_map(f).collect(),
        total,
        next: (!raw.is_empty() && end < total).then_some(end),
    }
}

fn device(v: &Value) -> Device {
    Device {
        id: s(&v["id"]),
        name: s(&v["name"]),
        kind: s(&v["type"]),
        active: v["is_active"].as_bool().unwrap_or(false),
        volume: v["supports_volume"].as_bool().unwrap_or(true)
            .then(|| v["volume_percent"].as_u64().map(|p| p.min(100) as u8)).flatten(),
    }
}

fn playback(v: &Value) -> Option<Playback> {
    if !v.is_object() {
        return None;
    }
    Some(Playback {
        track: track(&v["item"]),
        context_uri: v["context"]["uri"].as_str().map(|u| u.to_string().into()),
        playing: v["is_playing"].as_bool().unwrap_or(false),
        progress_ms: v["progress_ms"].as_u64().unwrap_or(0),
        shuffle: v["shuffle_state"].as_bool().unwrap_or(false),
        repeat: match v["repeat_state"].as_str() {
            Some("track") => Repeat::Track,
            Some("context") => Repeat::Context,
            _ => Repeat::Off,
        },
        device: v["device"].is_object().then(|| device(&v["device"])),
    })
}

impl Backend for Spotify {
    fn me(&self) -> Result<User> {
        let v = self.get("/me", &[])?;
        let id = s(&v["id"]);
        let name = v["display_name"].as_str().map(|n| n.to_string().into()).unwrap_or_else(|| id.clone());
        Ok(User { id, name })
    }

    fn home(&self) -> Result<Home> {
        // Independent requests: one failing shouldn't blank the page unless all do.
        let (recent, tracks, top_artists) = std::thread::scope(|sc| {
            let a = sc.spawn(|| self.get("/me/player/recently-played", &[("limit", "50")]));
            let b = sc.spawn(|| self.get("/me/top/tracks", &[("limit", "24"), ("time_range", "short_term")]));
            let c = sc.spawn(|| self.get("/me/top/artists", &[("limit", "20"), ("time_range", "medium_term")]));
            (a.join().unwrap(), b.join().unwrap(), c.join().unwrap())
        });
        if recent.is_err() && tracks.is_err() && top_artists.is_err() {
            recent?;
            unreachable!();
        }
        let mut home = Home::default();
        let (mut seen_t, mut seen_a) = (HashSet::new(), HashSet::new());
        for item in arr(&recent.unwrap_or_default()["items"]) {
            if let Some(t) = track(&item["track"]) {
                if seen_t.insert(t.id.clone()) {
                    home.recent_tracks.push(t);
                }
            }
            if let Some(a) = album(&item["track"]["album"]) {
                if seen_a.insert(a.id.clone()) {
                    home.recent_albums.push(a);
                }
            }
        }
        home.top_tracks = arr(&tracks.unwrap_or_default()["items"]).iter().filter_map(track).collect();
        home.top_artists = arr(&top_artists.unwrap_or_default()["items"]).iter().filter_map(artist).collect();
        Ok(home)
    }

    fn saved_albums(&self, offset: usize) -> Result<Page<Album>> {
        Ok(page(&self.get_page("/me/albums", offset, &[])?, offset, |v| album(&v["album"])))
    }

    fn saved_tracks(&self, offset: usize) -> Result<Page<Track>> {
        Ok(page(&self.get_page("/me/tracks", offset, &[])?, offset, |v| track(&v["track"])))
    }

    fn followed_artists(&self) -> Result<Vec<Artist>> {
        let mut out = Vec::new();
        let mut after = String::new();
        for _ in 0..10 {
            let mut q = vec![("type", "artist"), ("limit", "50")];
            if !after.is_empty() {
                q.push(("after", &after));
            }
            let v = self.get("/me/following", &q)?;
            out.extend(arr(&v["artists"]["items"]).iter().filter_map(artist));
            match v["artists"]["cursors"]["after"].as_str() {
                Some(a) => after = a.to_string(),
                None => break,
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        Ok(out)
    }

    fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut out = Vec::new();
        let mut offset = Some(0);
        while let Some(o) = offset.filter(|o| *o < 1000) {
            let p = page(&self.get_page("/me/playlists", o, &[])?, o, playlist);
            out.extend(p.items);
            offset = p.next;
        }
        Ok(out)
    }

    fn album(&self, id: &str) -> Result<Album> {
        if let Some(a) = self.albums.lock().unwrap().get(id) {
            return Ok(a.clone());
        }
        let a = album(&self.get(&format!("/albums/{id}"), &[])?).context("Album not found")?;
        self.albums.lock().unwrap().insert(id.to_string(), a.clone());
        Ok(a)
    }

    fn album_tracks(&self, al: &Album, offset: usize) -> Result<Page<Track>> {
        let v = self.get_page(&format!("/albums/{}/tracks", al.id), offset, &[])?;
        // This endpoint returns tracks without their album.
        Ok(page(&v, offset, |v| {
            let mut t = track(v)?;
            t.album_id = al.id.clone();
            t.album = al.title.clone();
            t.art = al.art.clone();
            Some(t)
        }))
    }

    fn playlist(&self, id: &str) -> Result<Playlist> {
        playlist(&self.get(&format!("/playlists/{id}"), &[])?).context("Playlist not found")
    }

    fn playlist_tracks(&self, id: &str, offset: usize) -> Result<Page<Track>> {
        match self.get_page(&format!("/playlists/{id}/items"), offset, &[]) {
            Ok(v) => Ok(page(&v, offset, |v| track(if v["item"].is_object() { &v["item"] } else { &v["track"] }))),
            Err(e) if status_of(&e) == Some(403) => {
                bail!("Spotify only lets third-party apps list songs in playlists you own or collaborate on. You can still play it.")
            }
            Err(e) => Err(e),
        }
    }

    fn artist(&self, id: &str) -> Result<ArtistDetail> {
        let a = artist(&self.get(&format!("/artists/{id}"), &[])?).context("Artist not found")?;
        let (albums, songs) = std::thread::scope(|sc| {
            let albums = sc.spawn(|| -> Result<Vec<Album>> {
                let mut out = Vec::new();
                let mut offset = Some(0);
                while let Some(o) = offset.filter(|o| *o < 100) {
                    let path = format!("/artists/{id}/albums");
                    let p = page(&self.get_page(&path, o, &[("include_groups", "album,single")])?, o, album);
                    out.extend(p.items);
                    offset = p.next;
                }
                Ok(out)
            });
            // The top-tracks endpoint is gone; search relevance is the closest thing.
            let songs = sc.spawn(|| {
                let q = format!("artist:\"{}\"", a.name.replace('"', ""));
                self.get("/search", &[("q", &q), ("type", "track"), ("limit", "10")])
            });
            (albums.join().unwrap(), songs.join().unwrap())
        });
        let mut d = ArtistDetail::default();
        for al in albums? {
            if al.kind == "single" { d.singles.push(al) } else { d.albums.push(al) }
        }
        d.top = arr(&songs.unwrap_or_default()["tracks"]["items"])
            .iter()
            .filter_map(track)
            .filter(|t| t.artists.iter().any(|x| x.id == a.id))
            .collect();
        d.artist = a;
        Ok(d)
    }

    fn search(&self, query: &str) -> Result<SearchResults> {
        let v = self.get("/search", &[("q", query), ("type", "track,album,artist,playlist"), ("limit", "10")])?;
        Ok(SearchResults {
            tracks: arr(&v["tracks"]["items"]).iter().filter_map(track).collect(),
            albums: arr(&v["albums"]["items"]).iter().filter_map(album).collect(),
            artists: arr(&v["artists"]["items"]).iter().filter_map(artist).collect(),
            playlists: arr(&v["playlists"]["items"]).iter().filter_map(playlist).collect(),
        })
    }

    fn playback(&self) -> Result<Option<Playback>> {
        // The built-in player reports its own state, with no network round trip.
        if let Some(p) = self.engine.as_ref().and_then(|e| e.playback()) {
            return Ok(Some(p));
        }
        let p = playback(&self.get("/me/player", &[])?);
        // A device that's merely remembered as "last used" shouldn't capture playback.
        let active = p.as_ref().and_then(|p| p.device.as_ref()).filter(|d| !d.id.is_empty() && d.active && !self.is_engine(d));
        *self.device.lock().unwrap() = active.map(|d| d.id.to_string());
        Ok(p)
    }

    fn queue(&self) -> Result<Vec<Track>> {
        if let Some(e) = self.engine.as_ref().filter(|e| e.active()) {
            return Ok(e.queue());
        }
        Ok(arr(&self.get("/me/player/queue", &[])?["queue"]).iter().filter_map(track).collect())
    }

    fn devices(&self) -> Result<Vec<Device>> {
        let v = self.get("/me/player/devices", &[])?;
        let mut out: Vec<Device> = arr(&v["devices"]).iter().map(device).collect();
        if let Some(e) = self.engine.as_ref().filter(|e| e.ready()) {
            let here = e.device();
            match out.iter_mut().find(|d| self.is_engine(d)) {
                Some(d) => d.name = here.name,
                None => out.insert(0, here),
            }
        }
        Ok(out)
    }

    fn command(&self, command: Command) -> Result<()> {
        if let Some(engine) = self.local() {
            match command {
                Command::Transfer(_) => {}
                Command::Play(source) => return self.play_local(engine, source),
                c => return engine.command(&c),
            }
        }
        match command {
            Command::Play(source) => self.player("PUT", "/me/player/play", &[], Some(play_body(&source).0)),
            Command::Resume => self.player("PUT", "/me/player/play", &[], None),
            Command::Pause => self.player("PUT", "/me/player/pause", &[], None),
            Command::Next => self.player("POST", "/me/player/next", &[], None),
            Command::Previous => self.player("POST", "/me/player/previous", &[], None),
            Command::Seek(ms) => self.player("PUT", "/me/player/seek", &[("position_ms", &ms.to_string())], None),
            Command::Volume(v) => {
                self.player("PUT", "/me/player/volume", &[("volume_percent", &v.to_string())], None)
            }
            Command::Shuffle(on) => {
                self.player("PUT", "/me/player/shuffle", &[("state", if on { "true" } else { "false" })], None)
            }
            Command::Repeat(r) => self.player("PUT", "/me/player/repeat", &[("state", r.as_str())], None),
            Command::Enqueue(t) => self.player("POST", "/me/player/queue", &[("uri", &t.uri)], None),
            Command::Transfer(id) => {
                if let Some(e) = self.engine.as_ref().filter(|e| e.ready()) {
                    if self.is_engine(&Device { id: id.clone(), ..Default::default() }) || self.engine_device().is_ok_and(|d| d == id.as_ref()) {
                        e.activate()?;
                        *self.device.lock().unwrap() = None;
                        return Ok(());
                    }
                }
                self.call("PUT", "/me/player", &[], Some(json!({ "device_ids": [id.as_ref()] })))?;
                *self.device.lock().unwrap() = Some(id.to_string());
                Ok(())
            }
        }
    }

    fn is_saved(&self, uri: &str) -> Result<bool> {
        Ok(self.get("/me/library/contains", &[("uris", uri)])?[0].as_bool().unwrap_or(false))
    }

    fn set_saved(&self, uri: &str, saved: bool) -> Result<()> {
        self.call(if saved { "PUT" } else { "DELETE" }, "/me/library", &[("uris", uri)], None).map(|_| ())
    }

    fn add_to_playlist(&self, playlist_id: &str, track_uri: &str) -> Result<()> {
        self.call("POST", &format!("/playlists/{playlist_id}/items"), &[], Some(json!({ "uris": [track_uri] })))
            .map(|_| ())
    }

    fn lyrics(&self, track: &Track) -> Result<Lyrics> {
        lyrics::fetch(&self.agent, track)
    }

    fn art_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.agent.get(url).call()?.into_reader().take(10 << 20).read_to_end(&mut out)?;
        Ok(out)
    }

    fn engine(&self) -> Option<&std::sync::Arc<Engine>> {
        self.engine.as_ref()
    }

    fn poll_interval(&self) -> Duration {
        match &self.engine {
            Some(e) if e.active() => Duration::from_millis(300),
            _ => Duration::from_secs(4),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_playlist_shapes() {
        for key in ["items", "tracks"] {
            let v = json!({"id":"p","name":"n","owner":{"id":"o","display_name":"d"},key:{"total":7},
                "description":"a &amp; <a href=x>b</a>"});
            let p = playlist(&v).unwrap();
            assert_eq!(p.total, 7);
            assert_eq!(p.description.as_ref(), "a & b");
        }
        // Not ours: metadata only.
        assert_eq!(playlist(&json!({"id":"p"})).unwrap().total, 0);
    }

    #[test]
    fn skips_non_tracks_but_keeps_paging() {
        let v = json!({"total": 5, "items": [{"id":"a","type":"track"}, null, {"id":"e","type":"episode"}]});
        let p = page(&v, 0, track);
        assert_eq!((p.items.len(), p.next), (1, Some(3)));
        let last = page(&v, 2, track);
        assert_eq!(last.next, None);
    }

    #[test]
    fn picks_mid_size_art() {
        let v = json!({"images":[{"url":"L","width":640},{"url":"M","width":300},{"url":"S","width":64}]});
        assert_eq!(art(&v).unwrap().as_ref(), "M");
        assert_eq!(art(&json!({"images":[{"url":"x","width":null}]})).unwrap().as_ref(), "x");
        assert!(art(&json!({"images":null})).is_none());
    }

    #[test]
    fn empty_playback_is_none() {
        assert!(playback(&Value::Null).is_none());
        assert!(playback(&json!({"is_playing":true,"item":null})).unwrap().track.is_none());
    }
}
