//! Drives sign-in and the API client against a local HTTP server.

use crate::{api::Spotify, auth, backend::Backend, model::*};
use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::TcpListener,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

type Log = Arc<Mutex<Vec<String>>>;

fn reply(line: &str, token: &str, body: &str, hits: usize) -> (u16, String) {
    let track = r#"{"id":"t1","uri":"spotify:track:t1","type":"track","name":"Song","duration_ms":1000,
        "artists":[{"id":"a1","name":"A"}],"album":{"id":"al1","uri":"spotify:album:al1","name":"Al","artists":[],"images":[]}}"#;
    if line.contains("/api/token") {
        if body.contains("grant_type=authorization_code") {
            assert!(body.contains("code=thecode") && body.contains("code_verifier="));
            return (200, r#"{"access_token":"first","refresh_token":"r1","expires_in":3600}"#.into());
        }
        if body.contains("refresh_token=r1") {
            return (200, r#"{"access_token":"second","refresh_token":"r2","expires_in":3600}"#.into());
        }
        return (400, r#"{"error":"invalid_grant"}"#.into());
    }
    if token == "first" {
        return (401, r#"{"error":{"status":401,"message":"expired"}}"#.into());
    }
    match line.split('?').next().unwrap() {
        "GET /me" => (200, r#"{"id":"me","display_name":null}"#.into()),
        "GET /me/player" => (204, String::new()),
        "GET /me/player/devices" => {
            (200, r#"{"devices":[{"id":"dev1","name":"Mac","type":"Computer","is_active":false,"volume_percent":40}]}"#.into())
        }
        "PUT /me/player" => (204, String::new()),
        "PUT /me/player/play" if !line.contains("device_id=dev1") => {
            (404, r#"{"error":{"status":404,"message":"none","reason":"NO_ACTIVE_DEVICE"}}"#.into())
        }
        "PUT /me/player/play" | "PUT /me/library" => (200, "not json".into()),
        "GET /me/albums" if line.contains("limit=50") => (400, r#"{"error":{"status":400,"message":"Invalid limit"}}"#.into()),
        "GET /me/albums" => {
            (200, r#"{"total":11,"items":[{"album":{"id":"al1","uri":"u","name":"Al","album_type":"album","total_tracks":3}}]}"#.into())
        }
        "GET /me/library/contains" => (200, "[true]".into()),
        "GET /me/player/recently-played" => (200, format!(r#"{{"items":[{{"track":{track}}},{{"track":{track}}}]}}"#)),
        "GET /me/top/tracks" => (403, "{}".into()),
        "GET /me/top/artists" if hits == 0 => (503, "{}".into()),
        "GET /me/top/artists" => (200, r#"{"items":[{"id":"a1","uri":"u","name":"A"}]}"#.into()),
        "GET /playlists/p1/items" => (403, r#"{"error":{"status":403,"message":"Forbidden"}}"#.into()),
        "GET /playlists/p2/items" => (200, format!(r#"{{"total":1,"items":[{{"item":{track}}}]}}"#)),
        "GET /me/player/queue" => (429, "{}".into()),
        "GET /artists/a1" => (200, r#"{"id":"a1","uri":"u","name":"A"}"#.into()),
        "GET /artists/a1/albums" => {
            (200, r#"{"total":2,"items":[{"id":"x","album_type":"single"},{"id":"y","album_type":"album"}]}"#.into())
        }
        "GET /search" => (200, format!(r#"{{"tracks":{{"items":[{track}]}},"playlists":{{"items":[null]}}}}"#)),
        other => panic!("unexpected request {other}"),
    }
}

fn serve() -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log: Log = Default::default();
    let out = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(stream);
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let (mut token, mut len) = (String::new(), 0);
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    let h = h.trim();
                    if h.is_empty() { break }
                    let l = h.to_lowercase();
                    if let Some(v) = l.strip_prefix("authorization: bearer ") { token = v.into() }
                    if let Some(v) = l.strip_prefix("content-length: ") { len = v.parse().unwrap() }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let line = first.trim().trim_end_matches(" HTTP/1.1").to_string();
                let hits = log.lock().unwrap().iter().filter(|l| **l == format!("{line} {body}")).count();
                let hits = if token == "first" { 0 } else { hits };
                log.lock().unwrap().push(format!("{line} {body}"));
                let (code, text) = reply(&line, &token, &body, hits);
                write!(r.get_mut(), "HTTP/1.1 {code} X\r\nRetry-After: 600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).unwrap();
            });
        }
    });
    (base, out)
}

#[test]
fn end_to_end() {
    let (base, log) = serve();
    let dir = std::env::temp_dir().join(format!("gpui-spot-test-{}", std::process::id()));
    // SAFETY: the only test that touches these variables.
    unsafe {
        std::env::set_var("GPUI_SPOT_ACCOUNTS_BASE", &base);
        std::env::set_var("GPUI_SPOT_API_BASE", &base);
        std::env::set_var("GPUI_SPOT_DATA_DIR", &dir);
    }

    // Sign in: play the browser's part.
    let session = auth::sign_in("client", Arc::new(AtomicBool::new(false)), |url| {
        let url = url::Url::parse(url).unwrap();
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["redirect_uri"], auth::REDIRECT_URI);
        assert_eq!(q["code_challenge_method"], "S256");
        let back = format!("{}?code=thecode&state={}", auth::REDIRECT_URI, q["state"]);
        std::thread::spawn(move || {
            assert!(ureq::get("http://127.0.0.1:8898/favicon.ico").call().is_err());
            ureq::get(&back).call().unwrap();
        });
    })
    .unwrap();
    assert_eq!(session.access_token, "first");
    #[cfg(unix)]
    {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = std::fs::metadata(dir.join("session.json")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    }

    // A rejected token is refreshed once and the rotated refresh token is kept.
    let s = Spotify::new(session, None);
    assert_eq!(s.me().unwrap().name.as_ref(), "me");
    assert_eq!(auth::Session::load().unwrap().refresh_token, "r2");

    // One shelf failing and one needing a retry still yields a home page.
    let home = s.home().unwrap();
    assert_eq!((home.recent_tracks.len(), home.recent_albums.len()), (1, 1));
    assert_eq!((home.top_tracks.len(), home.top_artists.len()), (0, 1));

    assert!(s.playback().unwrap().is_none());
    let p = s.saved_albums(0).unwrap();
    assert_eq!((p.items.len(), p.next), (1, Some(1)));
    assert!(s.is_saved("spotify:track:t1").unwrap());
    s.set_saved("spotify:track:t1", true).unwrap();
    assert!(log.lock().unwrap().iter().any(|l| l.starts_with("PUT /me/library?uris=spotify%3Atrack%3At1")));

    let e = s.playlist_tracks("p1", 0).unwrap_err().to_string();
    assert!(e.contains("own or collaborate"), "{e}");
    assert_eq!(s.playlist_tracks("p2", 0).unwrap().items.len(), 1);
    let a = s.artist("a1").unwrap();
    assert_eq!((a.top.len(), a.albums.len(), a.singles.len()), (1, 1, 1));
    assert!(s.search("x").unwrap().playlists.is_empty());

    // No active device: one is found and the same command is sent to it.
    s.command(Command::Play(PlaySource::Context { uri: "spotify:album:al1".into(), track_uri: Some("spotify:track:t1".into()), upcoming: vec![] })).unwrap();
    let last = log.lock().unwrap().last().unwrap().clone();
    assert!(last.contains("device_id=dev1") && last.contains(r#""context_uri":"spotify:album:al1""#), "{last}");

    // A long rate limit fails fast, and later calls don't reach the server.
    assert!(s.queue().unwrap_err().to_string().contains("rate limiting"));
    let before = log.lock().unwrap().len();
    assert!(s.me().is_err());
    assert_eq!(log.lock().unwrap().len(), before);

    // A dead refresh token is reported as signed out.
    let mut dead = auth::Session::load().unwrap();
    assert!(dead.refresh(&crate::api::agent()).unwrap_err().is::<auth::SignedOut>());
    std::fs::remove_dir_all(dir).unwrap();
}
