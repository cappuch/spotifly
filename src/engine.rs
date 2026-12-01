//! Built-in audio: runs Spotify Soloist, Spotify's official headless player, as
//! a hidden child process and controls it over its loopback WebSocket.
//!
//! Soloist may not be redistributed, so it's downloaded from Spotify on request
//! and only run if it carries Spotify's code signature.

use crate::{auth, model::*};
use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs,
    io::{Read as _, Write as _},
    net::TcpStream,
    os::unix::process::CommandExt as _,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tungstenite::{Message, WebSocket};

const URL: &str = "https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz";
/// Apple-issued signature belonging to Spotify's developer team.
const REQUIREMENT: &str = r#"=anchor apple generic and certificate leaf[subject.OU] = "2FNC3A47ZF""#;
pub const DEVICE_NAME: &str = "gpui-spot";

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    NotInstalled,
    Downloading,
    NeedsKey,
    Starting,
    NeedsPairing,
    Ready,
    Failed(String),
}

#[derive(Default)]
struct Live {
    active: bool,
    playback: Playback,
    /// Playback position and when it was true, in Unix milliseconds.
    position: (f64, f64, f64),
    queue: Vec<Track>,
}

type Reply = mpsc::Sender<Result<()>>;
type Job = (Value, Option<Reply>);

/// The player, plus a tiny process that ends it if this app dies uncleanly:
/// its stdin closes when we go away, whatever the reason.
struct Running {
    player: Child,
    watchdog: Option<Child>,
}

impl Running {
    fn new(player: Child) -> Result<Self> {
        let mut running = Self { player, watchdog: None };
        // Keep the watchdog alive if the terminal signals the app's process group.
        running.watchdog = Some(Process::new("/bin/sh")
            .args(["-c", "read _; kill -KILL \"$1\"", "sh", &running.player.id().to_string()])
            .process_group(0)
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().context("Couldn't start the Spotify player watchdog")?);
        Ok(running)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Retire the watchdog first, so it can't signal a recycled pid.
        if let Some(w) = &mut self.watchdog {
            let _ = w.kill();
            let _ = w.wait();
        }
        let _ = self.player.kill();
        let _ = self.player.wait();
    }
}

struct State {
    status: Status,
    live: Live,
    jobs: Option<mpsc::Sender<Job>>,
    child: Option<Running>,
    shutting_down: bool,
    /// Bumped to retire a supervisor thread.
    run: u64,
    output: Option<String>,
    cache_mb: u32,
}

pub struct Engine {
    dir: PathBuf,
    state: Mutex<State>,
}

fn unix_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.0
}

impl Engine {
    pub fn new() -> Result<Arc<Engine>> {
        let dir = auth::data_dir()?.join("engine");
        Self::at(dir)
    }

    fn at(dir: PathBuf) -> Result<Arc<Engine>> {
        use std::os::unix::fs::DirBuilderExt as _;
        // Holds the Spotify session and key, so owner-only.
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join("data"))?;
        let state = State { status: Status::NotInstalled, live: Live::default(), jobs: None, child: None, shutting_down: false, run: 0, output: None, cache_mb: 1024 };
        Ok(Arc::new(Engine { dir, state: Mutex::new(state) }))
    }

    fn binary(&self) -> PathBuf {
        self.dir.join("soloist")
    }
    fn data(&self) -> PathBuf {
        self.dir.join("data")
    }

    pub fn status(&self) -> Status {
        self.state.lock().unwrap().status.clone()
    }

    /// Takes effect at the next start.
    pub fn set_options(&self, output: Option<String>, cache_mb: u32) {
        let mut s = self.state.lock().unwrap();
        s.output = output;
        s.cache_mb = cache_mb;
    }

    pub fn pid(&self) -> Option<u32> {
        self.state.lock().unwrap().child.as_ref().map(|c| c.player.id())
    }

    fn set(&self, run: u64, status: Status) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.run == run {
            s.status = status;
        }
        s.run == run
    }

    /// Starts (or restarts) the player if it's installed.
    pub fn start(self: &Arc<Self>) {
        self.stop();
        let mut s = self.state.lock().unwrap();
        if s.shutting_down {
            return;
        }
        s.run += 1;
        let run = s.run;
        s.status = if self.binary().exists() { Status::Starting } else { Status::NotInstalled };
        if s.status == Status::Starting {
            let this = self.clone();
            std::thread::spawn(move || this.supervise(run));
        }
    }

    pub fn stop(&self) {
        self.stop_player(false);
    }

    pub fn shutdown(&self) {
        self.stop_player(true);
    }

    fn stop_player(&self, shutting_down: bool) {
        let child = {
            let mut s = self.state.lock().unwrap();
            if s.shutting_down {
                return;
            }
            s.shutting_down = shutting_down;
            s.run += 1;
            s.jobs = None;
            s.live = Live::default();
            s.status = Status::Starting;
            s.child.take()
        };
        if let Some(mut c) = child {
            // SIGTERM first so Soloist can sign off from Connect cleanly.
            let _ = Process::new("/bin/kill").arg(c.player.id().to_string()).status();
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until && matches!(c.player.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }

    /// Stops and forgets the paired account and key.
    pub fn reset(&self) {
        self.stop();
        let _ = fs::remove_dir_all(self.data());
    }

    /// Downloads Soloist from Spotify. Blocks.
    pub fn install(self: &Arc<Self>) -> Result<()> {
        self.stop();
        let run = {
            let mut s = self.state.lock().unwrap();
            s.run += 1;
            s.status = Status::Downloading;
            s.run
        };
        match self.fetch() {
            Ok(()) => {
                self.start();
                Ok(())
            }
            Err(e) => {
                self.set(run, if self.binary().exists() { Status::Failed(e.to_string()) } else { Status::NotInstalled });
                Err(e)
            }
        }
    }

    fn fetch(&self) -> Result<()> {
        let tmp = self.dir.join("download");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp)?;
        let archive = tmp.join("soloist.tar.gz");
        let agent = ureq::AgentBuilder::new().https_only(true).timeout(Duration::from_secs(180)).build();
        let mut body = Vec::new();
        agent.get(URL).call().context("Couldn't download the player")?.into_reader().take(200 << 20).read_to_end(&mut body)?;
        fs::write(&archive, body)?;
        let ok = Process::new("/usr/bin/tar").arg("-xzf").arg(&archive).arg("-C").arg(&tmp).arg("soloist").status()?.success();
        let binary = tmp.join("soloist");
        if !ok || !binary.symlink_metadata().is_ok_and(|m| m.is_file()) {
            bail!("The downloaded player is damaged");
        }
        verify(&binary)?;
        fs::rename(&binary, self.binary())?;
        let _ = fs::remove_dir_all(tmp);
        Ok(())
    }

    /// Hands the key over on stdin, keeping it out of the process list.
    pub fn set_key(self: &Arc<Self>, key: &str) -> Result<()> {
        self.stop();
        fs::create_dir_all(self.data())?;
        let binary = self.binary();
        verify(&binary)?;
        let mut child = Process::new(&binary)
            .args(["setup-api-key", "--data-dir"]).arg(self.data())
            .current_dir(&self.dir)
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(format!("{}\n", key.trim()).as_bytes())?;
        let out = child.wait_with_output()?;
        self.start();
        if !out.status.success() {
            bail!("Couldn't save the key: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    fn supervise(self: Arc<Self>, run: u64) {
        let mut quick_exits = 0;
        let mut updated = false;
        loop {
            let began = Instant::now();
            let outcome = self.session(run);
            if self.state.lock().unwrap().run != run {
                return;
            }
            match outcome {
                Ok(Exit::NeedsKey) => {
                    self.set(run, Status::NeedsKey);
                    return;
                }
                // Builds stop working after 90 days; fetch the current one, once.
                Ok(Exit::Expired) if !updated => {
                    updated = true;
                    self.set(run, Status::Downloading);
                    if let Err(e) = self.fetch() {
                        self.set(run, Status::Failed(format!("The player needs an update: {e}")));
                        return;
                    }
                    self.set(run, Status::Starting);
                    continue;
                }
                Ok(Exit::Expired) => {
                    self.set(run, Status::Failed("This version of Spotify's player has expired".into()));
                    return;
                }
                Ok(Exit::Died(_)) | Err(_) => {}
            }
            quick_exits = if began.elapsed() > Duration::from_secs(60) { 0 } else { quick_exits + 1 };
            if quick_exits >= 4 {
                let why = match outcome {
                    Ok(Exit::Died(m)) => m,
                    Err(e) => e.to_string(),
                    _ => String::new(),
                };
                self.set(run, Status::Failed(why));
                return;
            }
            self.set(run, Status::Starting);
            std::thread::sleep(Duration::from_millis(500 << quick_exits));
        }
    }

    /// One lifetime of the child process.
    fn session(&self, run: u64) -> Result<Exit> {
        let (binary, data) = (self.binary(), self.data());
        verify(&binary)?;
        let log = self.dir.join("soloist.log");
        let (output, cache_mb) = {
            let s = self.state.lock().unwrap();
            (s.output.clone(), s.cache_mb.to_string())
        };
        // A missing device would stop the player from starting.
        let output = output.filter(|uid| crate::audio::outputs().iter().any(|o| o.uid == *uid));
        {
            let mut s = self.state.lock().unwrap();
            if s.run != run || s.shutting_down {
                bail!("stopped");
            }
            end_orphan(&data, &binary);
            let _ = fs::remove_file(data.join("ws.port"));
            let out = fs::File::create(&log)?;
            let child = Process::new(&binary)
                .args(output.iter().flat_map(|uid| ["--audio-device", uid.as_str()]))
                .args(["--device-name", DEVICE_NAME, "--ws", "127.0.0.1:0", "--cache-size", &cache_mb, "--data-dir"]).arg(&data)
                .arg("--cache-dir").arg(self.dir.join("cache"))
                .current_dir(&self.dir)
                .stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out)
                .spawn()?;
            s.child = Some(Running::new(child)?);
        }
        let started = Instant::now();
        let port = loop {
            if let Some(code) = self.exited(run)? {
                return Ok(exit_reason(code, &log));
            }
            let port = fs::read_to_string(data.join("ws.port")).ok().and_then(|p| p.trim().parse::<u16>().ok());
            if let Some(p) = port {
                break p;
            }
            if started.elapsed() > Duration::from_secs(15) {
                self.end_child(run);
                bail!("Spotify's player didn't start");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let result = self.converse(run, port);
        // Socket gone: either the process died, or it needs replacing.
        std::thread::sleep(Duration::from_millis(200));
        match self.exited(run) {
            Ok(Some(code)) => Ok(exit_reason(code, &log)),
            _ => {
                self.end_child(run);
                result.map(|()| Exit::Died("Lost contact with Spotify's player".into()))
            }
        }
    }

    fn exited(&self, run: u64) -> Result<Option<i32>> {
        let mut s = self.state.lock().unwrap();
        if s.run != run {
            bail!("stopped");
        }
        let Some(c) = &mut s.child else { bail!("stopped") };
        let code = c.player.try_wait()?.map(|st| st.code().unwrap_or(-1));
        if code.is_some() {
            s.child = None;
        }
        Ok(code)
    }

    fn end_child(&self, run: u64) {
        let mut s = self.state.lock().unwrap();
        if s.run == run {
            s.child = None;
        }
    }

    /// Pumps the WebSocket until it closes or this run is retired.
    fn converse(&self, run: u64, port: u16) -> Result<()> {
        let stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_millis(40)))?;
        let (mut ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}/"), stream)
            .map_err(|e| anyhow!("Can't talk to Spotify's player: {e}"))?;
        let (tx, rx) = mpsc::channel::<Job>();
        {
            let mut s = self.state.lock().unwrap();
            if s.run != run {
                return Ok(());
            }
            s.jobs = Some(tx);
        }
        let mut pending: VecDeque<(String, Reply)> = VecDeque::new();
        let result = self.pump(run, &mut ws, &rx, &mut pending);
        for (_, reply) in pending {
            reply.send(Err(anyhow!("Spotify's player stopped"))).ok();
        }
        let mut s = self.state.lock().unwrap();
        if s.run == run {
            s.jobs = None;
            s.live = Live::default();
        }
        result
    }

    fn pump(&self, run: u64, ws: &mut WebSocket<TcpStream>, rx: &mpsc::Receiver<Job>, pending: &mut VecDeque<(String, Reply)>) -> Result<()> {
        loop {
            if self.state.lock().unwrap().run != run {
                let _ = ws.close(None);
                return Ok(());
            }
            while let Ok((v, reply)) = rx.try_recv() {
                if let Some(r) = reply {
                    pending.push_back((v["command"].as_str().unwrap_or_default().to_string(), r));
                }
                ws.send(Message::text(v.to_string()))?;
            }
            let text = match ws.read() {
                Ok(Message::Text(t)) => t,
                Ok(Message::Close(_)) => return Ok(()),
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                Err(e) => return Err(e.into()),
            };
            let Ok(v) = serde_json::from_str::<Value>(text.as_str()) else { continue };
            match v["type"].as_str() {
                Some("command_result") => {
                    // Replies carry no id, so match on the oldest of that name.
                    let name = v["command"].as_str().unwrap_or_default();
                    if let Some(i) = pending.iter().position(|p| p.0 == name) {
                        pending.remove(i).unwrap().1.send(Ok(())).ok();
                    }
                }
                Some("error") => {
                    if let Some((_, r)) = pending.pop_front() {
                        let m = v["message"].as_str().unwrap_or("Spotify's player refused that").to_string();
                        r.send(Err(anyhow!(m))).ok();
                    }
                }
                _ => {
                    let ask = {
                        let mut s = self.state.lock().unwrap();
                        if s.run != run {
                            continue;
                        }
                        apply(&mut s, &v)
                    };
                    for command in ask {
                        ws.send(Message::text(json!({"type": "command", "command": command}).to_string()))?;
                    }
                }
            }
        }
    }

    fn call(&self, mut command: Value) -> Result<()> {
        command["type"] = "command".into();
        let (tx, rx) = mpsc::channel();
        {
            let s = self.state.lock().unwrap();
            let jobs = s.jobs.as_ref().context("The built-in player isn't running")?;
            jobs.send((command, Some(tx))).map_err(|_| anyhow!("The built-in player isn't running"))?;
        }
        rx.recv_timeout(Duration::from_secs(6)).map_err(|_| anyhow!("The built-in player didn't respond"))?
    }

    // ---- used by the Spotify backend ---------------------------------------

    pub fn ready(&self) -> bool {
        self.status() == Status::Ready
    }

    pub fn active(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.status == Status::Ready && s.live.active
    }

    /// This Mac's Connect device id.
    pub fn device_id(&self) -> Option<String> {
        fs::read_to_string(self.data().join(".device_id")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    pub fn device(&self) -> Device {
        let s = self.state.lock().unwrap();
        Device { active: s.live.active, ..s.live.playback.device.clone().unwrap_or_else(|| self.blank_device()) }
    }

    fn blank_device(&self) -> Device {
        Device { id: self.device_id().unwrap_or_default().into(), name: "This Mac".into(), kind: "Computer".into(), active: false, volume: None }
    }

    pub fn playback(&self) -> Option<Playback> {
        let s = self.state.lock().unwrap();
        if s.status != Status::Ready || !s.live.active {
            return None;
        }
        let mut p = s.live.playback.clone();
        let (ms, at, speed) = s.live.position;
        let elapsed = (unix_ms() - at).max(0.0);
        p.progress_ms = (ms + elapsed * speed).max(0.0) as u64;
        let device = p.device.clone().unwrap_or_else(|| self.blank_device());
        p.device = Some(Device { active: true, id: self.device_id().unwrap_or_default().into(), name: "This Mac".into(), ..device });
        Some(p)
    }

    pub fn queue(&self) -> Vec<Track> {
        self.state.lock().unwrap().live.queue.clone()
    }

    pub fn activate(&self) -> Result<()> {
        if !self.active() {
            self.call(json!({"command": "activate"}))?;
        }
        Ok(())
    }

    pub fn play_uri(&self, uri: &str) -> Result<()> {
        self.activate()?;
        self.call(json!({"command": "play", "uri": uri}))
    }

    /// Plays the first song and lines up the rest.
    pub fn play_list(&self, uris: &[&str]) -> Result<()> {
        let (first, rest) = uris.split_first().context("Nothing to play")?;
        self.play_uri(first)?;
        for uri in rest.iter().take(30) {
            self.call(json!({"command": "add_to_queue", "uri": uri}))?;
        }
        Ok(())
    }

    /// Everything except `Play` and `Transfer`, which need the Web API too.
    pub fn command(&self, c: &Command) -> Result<()> {
        match c {
            Command::Resume => {
                self.activate()?;
                self.call(json!({"command": "play"}))
            }
            Command::Pause => self.call(json!({"command": "pause"})),
            Command::Next => self.call(json!({"command": "skip_next"})),
            Command::Previous => self.call(json!({"command": "skip_prev"})),
            Command::Seek(ms) => {
                self.call(json!({"command": "seek", "position_ms": ms}))?;
                // Hold the new place until the player's own position_sync lands.
                let mut s = self.state.lock().unwrap();
                let speed = if s.live.playback.playing { 1.0 } else { 0.0 };
                s.live.position = (*ms as f64, unix_ms(), speed);
                Ok(())
            }
            Command::Volume(v) => self.call(json!({"command": "set_volume", "volume": v})),
            Command::Shuffle(on) => self.call(json!({"command": "set_shuffle", "enabled": on})),
            Command::Repeat(r) => {
                // Clear the other mode first; the two are separate switches.
                let (first, second) = match r {
                    Repeat::Track => (("set_repeat_context", false), ("set_repeat_track", true)),
                    r => (("set_repeat_track", false), ("set_repeat_context", *r == Repeat::Context)),
                };
                self.call(json!({"command": first.0, "enabled": first.1}))?;
                self.call(json!({"command": second.0, "enabled": second.1}))
            }
            Command::Enqueue(t) => self.call(json!({"command": "add_to_queue", "uri": t.uri.as_ref()})),
            Command::Play(_) | Command::Transfer(_) => bail!("not a direct command"),
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Exit {
    NeedsKey,
    Expired,
    Died(String),
}

fn exit_reason(code: i32, log: &Path) -> Exit {
    if code == 10 {
        return Exit::Expired;
    }
    let text = fs::read_to_string(log).unwrap_or_default();
    if text.contains("API key setup is incomplete") {
        return Exit::NeedsKey;
    }
    let line = text.lines().rev().find(|l| l.contains("rror")).or(text.lines().last()).unwrap_or_default();
    Exit::Died(format!("Spotify's player stopped: {}", line.trim()))
}

fn verify(binary: &Path) -> Result<()> {
    let out = Process::new("/usr/bin/codesign").args(["--verify", "--strict", "-R", REQUIREMENT]).arg(binary).output()?;
    if !out.status.success() {
        bail!("The player isn't signed by Spotify, so it won't be run");
    }
    Ok(())
}

/// Ends a player left behind if the app was killed. Only ever touches a process
/// whose executable is our own copy.
fn end_orphan(data: &Path, binary: &Path) {
    let Some(pid) = fs::read_to_string(data.join("soloist.pid")).ok().and_then(|p| p.trim().parse::<u32>().ok()) else { return };
    let comm = Process::new("/bin/ps").args(["-p", &pid.to_string(), "-o", "comm="]).output();
    if comm.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == binary.to_string_lossy()) {
        let _ = Process::new("/bin/kill").arg(pid.to_string()).status();
        std::thread::sleep(Duration::from_millis(800));
    }
}

/// Folds an event into the state; returns queries worth sending in response.
fn apply(s: &mut State, v: &Value) -> Vec<&'static str> {
    let live = &mut s.live;
    let set_device = |live: &mut Live, volume: Option<u8>| {
        let d = live.playback.device.get_or_insert_with(|| Device { name: "This Mac".into(), kind: "Computer".into(), ..Default::default() });
        if volume.is_some() {
            d.volume = volume;
        }
    };
    let volume = |v: &Value| v.as_f64().map(|n| n.clamp(0.0, 100.0).round() as u8);
    match v["type"].as_str().unwrap_or_default() {
        "auth_state" => {
            let logged_in = v["logged_in"].as_bool().unwrap_or(false);
            live.active = v["is_active"].as_bool().unwrap_or(false);
            let was = std::mem::replace(&mut s.status, if logged_in { Status::Ready } else { Status::NeedsPairing });
            if logged_in && was != Status::Ready {
                return vec!["get_state", "get_queue"];
            }
        }
        "device_changed" => live.active = v["is_active"].as_bool().unwrap_or(live.active),
        "playback_state" => {
            live.active = v["is_active"].as_bool().unwrap_or(live.active);
            live.playback.track = track(&v["item"]);
            live.playback.playing = playing(&v["status"]);
            live.playback.context_uri = context(&v["context"]);
            options(&mut live.playback, &v["options"]);
            anchor(live, &v["position"]);
            set_device(live, volume(&v["volume"]));
        }
        "track_changed" => {
            live.playback.track = track(&v["item"]);
            live.position = (0.0, unix_ms(), if live.playback.playing { 1.0 } else { 0.0 });
            return vec!["get_queue"];
        }
        "playback_changed" => {
            let now = unix_ms();
            let (ms, at, speed) = live.position;
            live.playback.playing = playing(&v["status"]);
            // Hold still until the next position_sync says otherwise.
            live.position = (ms + (now - at).max(0.0) * speed, now, if v["status"] == "playing" { 1.0 } else { 0.0 });
        }
        "volume_changed" => set_device(live, volume(&v["volume"])),
        "context_changed" => live.playback.context_uri = context(&v["context"]),
        "options_changed" => options(&mut live.playback, &v["options"]),
        "position_sync" => anchor(live, &v["position"]),
        "queue_changed" => {
            live.queue = v["upcoming"].as_array().into_iter().flatten().filter_map(|e| track(&e["item"])).take(50).collect();
        }
        _ => {}
    }
    vec![]
}

/// Buffering counts as playing, so the button doesn't flicker between songs.
fn playing(v: &Value) -> bool {
    matches!(v.as_str(), Some("playing" | "buffering"))
}

fn context(v: &Value) -> Option<gpui::SharedString> {
    v["uri"].as_str().filter(|u| !u.is_empty()).map(|u| u.to_string().into())
}

fn options(p: &mut Playback, v: &Value) {
    p.shuffle = v["shuffle"].as_bool().unwrap_or(p.shuffle);
    p.repeat = match v["repeat"].as_str() {
        Some("off") => Repeat::Off,
        Some("context") => Repeat::Context,
        Some("track") => Repeat::Track,
        _ => p.repeat,
    };
}

fn anchor(live: &mut Live, v: &Value) {
    if let Some(ms) = v["position_ms"].as_f64() {
        // The stamp is the server's clock; don't let skew move the playhead far.
        let now = unix_ms();
        let at = v["timestamp_ms"].as_f64().filter(|t| (now - t).abs() < 60_000.0).unwrap_or(now);
        live.position = (ms, at, v["speed"].as_f64().unwrap_or(1.0));
    }
}

fn text(v: &Value) -> gpui::SharedString {
    v.as_str().unwrap_or_default().to_string().into()
}

fn id_of(uri: &Value) -> gpui::SharedString {
    uri.as_str().and_then(|u| u.rsplit(':').next()).unwrap_or_default().to_string().into()
}

fn track(e: &Value) -> Option<Track> {
    if e["entity_type"] != "track" || e["uri"].as_str().is_none_or(str::is_empty) {
        return None;
    }
    let d = &e["decorations"];
    let album = &d["parent"]["entity"];
    let cover = |v: &Value| {
        let covers = v["decorations"]["visual_identity"]["cover"].as_array().cloned().unwrap_or_default();
        ["large", "xlarge", "default", "small"].iter()
            .find_map(|size| covers.iter().find(|c| c["size"] == *size))
            .and_then(|c| c["url"].as_str()).map(|u| u.to_string().into())
    };
    Some(Track {
        id: id_of(&e["uri"]),
        uri: text(&e["uri"]),
        title: text(&d["identity"]["name"]),
        artists: d["creators"].as_array().into_iter().flatten()
            .map(|c| ArtistRef { id: id_of(&c["entity"]["uri"]), name: text(&c["entity"]["decorations"]["identity"]["name"]) }).collect(),
        album_id: id_of(&album["uri"]),
        album: text(&album["decorations"]["identity"]["name"]),
        art: cover(e).or_else(|| cover(album)),
        duration_ms: d["playback"]["duration_ms"].as_u64().unwrap_or(0),
        number: 0,
        disc: 1,
        explicit: d["playback"]["content_ratings"].as_array().is_some_and(|r| r.iter().any(|r| r == "explicit")),
        playable: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(id: &str) -> Value {
        json!({"uri": format!("spotify:track:{id}"), "entity_type": "track", "decorations": {
            "identity": {"name": "Song"},
            "visual_identity": {"cover": [{"url": "S", "size": "small"}, {"url": "L", "size": "large"}]},
            "parent": {"entity": {"uri": "spotify:album:al", "decorations": {"identity": {"name": "Album"}}}},
            "creators": [{"entity": {"uri": "spotify:artist:ar", "decorations": {"identity": {"name": "Artist"}}}}],
            "playback": {"duration_ms": 200000, "content_ratings": ["explicit"]}}})
    }

    fn wait(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..100 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}");
    }

    #[test]
    fn watchdog_kills_player_when_app_pipe_closes() {
        use std::os::unix::process::ExitStatusExt as _;

        let player = Process::new("/bin/sleep").arg("60").spawn().unwrap();
        let mut running = Running::new(player).unwrap();
        drop(running.watchdog.as_mut().unwrap().stdin.take());

        let mut exit = None;
        wait("watchdog to kill the player", || {
            exit = running.player.try_wait().unwrap();
            exit.is_some()
        });
        assert_eq!(exit.unwrap().signal(), Some(9));
    }

    #[test]
    fn shutdown_stops_player_and_disallows_restart() {
        let dir = std::env::temp_dir().join(format!("gpui-spot-shutdown-{}", std::process::id()));
        let engine = Engine::at(dir.clone()).unwrap();
        // A file is enough to make start() attempt to launch a supervisor.
        fs::write(engine.binary(), "").unwrap();

        let child = Process::new("/bin/sleep").arg("60").spawn().unwrap();
        let pid = child.id().to_string();
        engine.state.lock().unwrap().child = Some(Running::new(child).unwrap());
        engine.shutdown();
        assert!(!Process::new("/bin/kill").args(["-0", &pid]).stderr(Stdio::null()).status().unwrap().success());

        let stopped_run = engine.state.lock().unwrap().run;
        engine.start();
        let state = engine.state.lock().unwrap();
        assert!(state.child.is_none());
        assert_eq!(state.run, stopped_run);
        drop(state);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn talks_to_a_player() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<Value>>> = Default::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            let mut ws = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let say = |ws: &mut WebSocket<TcpStream>, v: Value| ws.send(Message::text(v.to_string())).unwrap();
            say(&mut ws, json!({"type":"auth_state","logged_in":false,"is_active":false,"device_name":"x"}));
            say(&mut ws, json!({"type":"auth_state","logged_in":true,"is_active":false,"device_name":"x"}));
            while let Ok(Message::Text(t)) = ws.read() {
                let v: Value = serde_json::from_str(t.as_str()).unwrap();
                log.lock().unwrap().push(v.clone());
                match v["command"].as_str().unwrap() {
                    "get_state" => say(&mut ws, json!({"type":"playback_state","status":"playing","item":entity("a"),
                        "context":{"uri":"spotify:album:al"},"is_active":true,"volume":55,
                        "position":{"position_ms":1000,"timestamp_ms":unix_ms(),"speed":1.0},
                        "options":{"shuffle":true,"repeat":"context"}})),
                    "get_queue" => say(&mut ws, json!({"type":"queue_changed","upcoming":[{"uid":"1","item":entity("b")},{"uid":"2","item":{"entity_type":"ad","uri":"x"}}]})),
                    "pause" => {
                        say(&mut ws, json!({"type":"command_result","command":"pause"}));
                        say(&mut ws, json!({"type":"playback_changed","status":"paused"}));
                    }
                    "seek" => say(&mut ws, json!({"type":"error","message":"nope"})),
                    c => say(&mut ws, json!({"type":"command_result","command":c})),
                }
            }
        });
        let dir = std::env::temp_dir().join(format!("gpui-spot-engine-{}", std::process::id()));
        let engine = Engine::at(dir.clone()).unwrap();
        let e = engine.clone();
        std::thread::spawn(move || e.converse(0, port));
        wait("playback", || engine.playback().is_some() && !engine.queue().is_empty());
        let p = engine.playback().unwrap();
        let t = p.track.unwrap();
        assert_eq!((t.id.as_ref(), t.album_id.as_ref(), t.art.as_ref().map(|a| a.as_ref()), t.explicit), ("a", "al", Some("L"), true));
        assert_eq!((t.artists[0].id.as_ref(), t.artists[0].name.as_ref()), ("ar", "Artist"));
        assert!(p.playing && p.shuffle && p.repeat == Repeat::Context);
        assert_eq!(p.device.unwrap().volume, Some(55));
        assert!((1000..3000).contains(&p.progress_ms));
        assert_eq!(engine.queue().len(), 1);

        engine.command(&Command::Pause).unwrap();
        wait("pause", || !engine.playback().unwrap().playing);
        let frozen = engine.playback().unwrap().progress_ms;
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(engine.playback().unwrap().progress_ms, frozen);

        assert_eq!(engine.command(&Command::Seek(5)).unwrap_err().to_string(), "nope");
        engine.command(&Command::Repeat(Repeat::Track)).unwrap();
        engine.play_list(&["spotify:track:a", "spotify:track:b"]).unwrap();
        let names: Vec<String> = seen.lock().unwrap().iter().map(|v| {
            assert_eq!(v["type"], "command");
            v["command"].as_str().unwrap().to_string()
        }).collect();
        assert!(names.ends_with(&["set_repeat_context", "set_repeat_track", "play", "add_to_queue"].map(String::from)), "{names:?}");
        engine.stop();
        assert!(engine.playback().is_none());
        assert!(engine.command(&Command::Pause).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    /// Downloads and runs the real player, up to pairing:
    /// `cargo test real_player -- --ignored`
    #[test]
    #[ignore]
    fn real_player() {
        let dir = PathBuf::from(std::env::var("ENGINE_TEST_DIR").unwrap());
        let engine = Engine::at(dir).unwrap();
        engine.install().unwrap();
        wait("the key prompt", || engine.status() == Status::NeedsKey);
        engine.set_key("not-a-real-key").unwrap();
        let until = Instant::now() + Duration::from_secs(15);
        while engine.status() != Status::NeedsPairing && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(engine.status(), Status::NeedsPairing);
        assert!(engine.device_id().is_some() && !engine.ready() && engine.playback().is_none());
        assert!(engine.command(&Command::Pause).unwrap_err().to_string().contains("authentication"));
        if std::env::var("ENGINE_TEST_HANG").is_ok() {
            std::thread::sleep(Duration::from_secs(60));
        }
        let pid = engine.state.lock().unwrap().child.as_ref().unwrap().player.id().to_string();
        engine.stop();
        assert!(!Process::new("/bin/kill").args(["-0", &pid]).stderr(Stdio::null()).status().unwrap().success());
    }

    #[test]
    fn never_downloads_unasked() {
        let dir = std::env::temp_dir().join(format!("gpui-spot-idle-{}", std::process::id()));
        let engine = Engine::at(dir.clone()).unwrap();
        engine.start();
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(engine.status(), Status::NotInstalled);
        assert!(!dir.join("download").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_other_signatures() {
        assert!(verify(Path::new("/bin/ls")).is_err());
    }
}
