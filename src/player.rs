//! Playback state: polls the backend, interpolates progress between polls, and
//! applies commands optimistically.

use crate::{backend::Backend, model::*};
use futures::channel::oneshot;
use gpui::{Context, EventEmitter, SharedString, Task};
use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub enum PlayerEvent {
    Error(anyhow::Error),
}

type Job = (Command, oneshot::Sender<anyhow::Result<()>>);

pub struct Player {
    backend: Arc<dyn Backend>,
    pub state: Playback,
    synced: Instant,
    /// Bumped by every command so that a poll already in flight, which may
    /// carry pre-command state, is discarded.
    generation: u64,
    quiet_until: Instant,
    polling: bool,
    ended: bool,
    poll_failures: u32,
    next_poll: Instant,
    pub queue: Vec<Track>,
    pub devices: Vec<Device>,
    pub lyrics: Option<Lyrics>,
    lyrics_for: Option<SharedString>,
    saved: HashMap<SharedString, Option<bool>>,
    jobs: mpsc::Sender<Job>,
    _tick: Task<()>,
}

impl EventEmitter<PlayerEvent> for Player {}

impl Player {
    pub fn new(backend: Arc<dyn Backend>, cx: &mut Context<Self>) -> Self {
        let (jobs, rx) = mpsc::channel::<Job>();
        let worker = backend.clone();
        std::thread::spawn(move || run_jobs(worker, rx));
        let tick = cx.spawn(async move |this, cx| {
            loop {
                let Ok(playing) = this.update(cx, |this, cx| this.tick(cx)) else { break };
                let wait = if playing { 100 } else { 400 };
                cx.background_executor().timer(Duration::from_millis(wait)).await;
            }
        });
        let now = Instant::now();
        Player {
            backend, state: Playback::default(), synced: now, generation: 0, quiet_until: now,
            polling: false, ended: false, poll_failures: 0, next_poll: now, queue: vec![], devices: vec![],
            lyrics: None, lyrics_for: None, saved: HashMap::new(), jobs, _tick: tick,
        }
    }

    pub fn progress(&self) -> u64 {
        let run = if self.state.playing { self.synced.elapsed().as_millis() as u64 } else { 0 };
        let max = self.state.track.as_ref().map_or(0, |t| t.duration_ms);
        (self.state.progress_ms + run).min(max)
    }

    pub fn duration(&self) -> u64 {
        self.state.track.as_ref().map_or(0, |t| t.duration_ms)
    }

    pub fn volume(&self) -> Option<u8> {
        self.state.device.as_ref().and_then(|d| d.volume)
    }

    pub fn is_current(&self, t: &Track) -> bool {
        self.state.track.as_ref().is_some_and(|c| c.id == t.id)
    }

    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        // A track that just ran out means the next one is already playing.
        let ended = self.state.playing && self.duration() > 0 && self.progress() >= self.duration();
        if ended && !self.ended {
            self.next_poll = self.next_poll.min(now + Duration::from_millis(700));
        }
        self.ended = ended;
        if !self.polling && now >= self.next_poll && now >= self.quiet_until {
            self.poll(cx);
        }
        if self.state.playing {
            cx.notify();
        }
        self.state.playing
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        self.polling = true;
        let (backend, generation) = (self.backend.clone(), self.generation);
        let started = Instant::now();
        let work = cx.background_executor().spawn(async move { backend.playback() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.polling = false;
                let mut interval = this.backend.poll_interval();
                if !this.state.playing {
                    interval *= 2;
                }
                match result {
                    Ok(p) => {
                        this.poll_failures = 0;
                        if generation == this.generation {
                            this.apply(p.unwrap_or_default(), started, cx);
                        }
                    }
                    Err(e) => {
                        this.poll_failures += 1;
                        interval *= 1 << this.poll_failures.min(4);
                        // Say so once, not on every retry.
                        if this.poll_failures == 1 || e.is::<crate::auth::SignedOut>() {
                            cx.emit(PlayerEvent::Error(e));
                        }
                    }
                }
                this.next_poll = Instant::now() + interval;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply(&mut self, mut p: Playback, started: Instant, cx: &mut Context<Self>) {
        if p.device.is_none() {
            // Nothing active: keep showing the last song, paused.
            p.track = self.state.track.clone();
            p.progress_ms = self.progress();
            p.playing = false;
        }
        let changed = p.track.as_ref().map(|t| &t.id) != self.state.track.as_ref().map(|t| &t.id);
        self.state = p;
        // The server sampled somewhere between send and receive.
        self.synced = started + started.elapsed() / 2;
        if changed {
            self.track_changed(cx);
        }
    }

    fn track_changed(&mut self, cx: &mut Context<Self>) {
        self.load_lyrics(cx);
        self.refresh_queue(cx);
        if let Some(t) = self.state.track.clone() {
            self.check_saved(t.uri, cx);
        }
    }

    fn load_lyrics(&mut self, cx: &mut Context<Self>) {
        let Some(track) = self.state.track.clone() else {
            self.lyrics = None;
            self.lyrics_for = None;
            return;
        };
        if self.lyrics_for.as_ref() == Some(&track.id) {
            return;
        }
        self.lyrics = None;
        self.lyrics_for = Some(track.id.clone());
        let (backend, id) = (self.backend.clone(), track.id.clone());
        let work = cx.background_executor().spawn(async move { backend.lyrics(&track) });
        cx.spawn(async move |this, cx| {
            let lyrics = work.await.unwrap_or(Lyrics::Missing);
            this.update(cx, |this, cx| {
                // A slow reply for a song that has since been skipped.
                if this.lyrics_for.as_ref() == Some(&id) {
                    this.lyrics = Some(lyrics);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn refresh_queue(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let work = cx.background_executor().spawn(async move { backend.queue() });
        cx.spawn(async move |this, cx| {
            if let Ok(q) = work.await {
                this.update(cx, |this, cx| {
                    this.queue = q;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let work = cx.background_executor().spawn(async move { backend.devices() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(d) => this.devices = d,
                    Err(e) => cx.emit(PlayerEvent::Error(e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn saved(&self, uri: &str) -> bool {
        self.saved.get(uri).copied().flatten().unwrap_or(false)
    }

    pub fn check_saved(&mut self, uri: SharedString, cx: &mut Context<Self>) {
        if self.saved.contains_key(&uri) {
            return;
        }
        self.saved.insert(uri.clone(), None);
        let (backend, key) = (self.backend.clone(), uri.clone());
        let work = cx.background_executor().spawn(async move { backend.is_saved(&key) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                match result {
                    // Don't overwrite a choice the user made meanwhile.
                    Ok(v) if this.saved.get(&uri) == Some(&None) => {
                        this.saved.insert(uri, Some(v));
                    }
                    Ok(_) => {}
                    Err(_) => {
                        this.saved.remove(&uri);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn toggle_saved(&mut self, uri: SharedString, cx: &mut Context<Self>) {
        let want = !self.saved(&uri);
        self.saved.insert(uri.clone(), Some(want));
        cx.notify();
        let (backend, key) = (self.backend.clone(), uri.clone());
        let work = cx.background_executor().spawn(async move { backend.set_saved(&key, want) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = work.await {
                this.update(cx, |this, cx| {
                    this.saved.insert(uri, Some(!want));
                    cx.emit(PlayerEvent::Error(e));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn rebase(&mut self, ms: u64) {
        self.state.progress_ms = ms;
        self.synced = Instant::now();
    }

    /// Updates local state at once, then sends the command.
    pub fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        match &command {
            Command::Play(PlaySource::Tracks { tracks, index }) => {
                if let Some(t) = tracks.get(*index) {
                    self.state.track = Some(t.clone());
                    self.state.context_uri = None;
                    self.state.playing = true;
                    self.rebase(0);
                    self.load_lyrics(cx);
                    self.check_saved(t.uri.clone(), cx);
                }
            }
            Command::Play(_) | Command::Next | Command::Previous => {}
            Command::Resume => {
                let p = self.progress();
                self.state.playing = true;
                self.rebase(p);
            }
            Command::Pause => {
                let p = self.progress();
                self.state.playing = false;
                self.rebase(p);
            }
            Command::Seek(ms) => self.rebase(*ms),
            Command::Volume(v) => {
                if let Some(d) = &mut self.state.device {
                    d.volume = Some(*v);
                }
            }
            Command::Shuffle(on) => self.state.shuffle = *on,
            Command::Repeat(r) => self.state.repeat = *r,
            Command::Enqueue(_) | Command::Transfer(_) => {}
        }
        self.generation += 1;
        // Hold polls until the command lands so stale state can't flash up.
        self.quiet_until = Instant::now() + Duration::from_secs(25);
        let (tx, rx) = oneshot::channel();
        let generation = self.generation;
        let refresh_queue = !matches!(command, Command::Volume(_) | Command::Seek(_) | Command::Pause | Command::Resume);
        let refresh_devices = matches!(command, Command::Transfer(_));
        self.jobs.send((command, tx)).ok();
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            // Spotify's player endpoints lag behind the command slightly.
            cx.background_executor().timer(Duration::from_millis(350)).await;
            this.update(cx, |this, cx| {
                if generation == this.generation {
                    this.quiet_until = Instant::now();
                    this.next_poll = Instant::now();
                }
                if refresh_queue {
                    this.refresh_queue(cx);
                }
                if refresh_devices {
                    this.refresh_devices(cx);
                }
                if let Ok(Err(e)) = result {
                    cx.emit(PlayerEvent::Error(e));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let c = if self.state.playing { Command::Pause } else { Command::Resume };
        self.send(c, cx);
    }
}

/// Runs commands one at a time, in order. Dragging a slider produces a burst of
/// volume or seek commands; only the last of a run is sent.
fn run_jobs(backend: Arc<dyn Backend>, rx: mpsc::Receiver<Job>) {
    let mut held: Option<Job> = None;
    while let Some((mut command, mut done)) = held.take().or_else(|| rx.recv().ok()) {
        while let Ok(next) = rx.try_recv() {
            let same = matches!(
                (&command, &next.0),
                (Command::Volume(_), Command::Volume(_)) | (Command::Seek(_), Command::Seek(_))
            );
            if !same {
                held = Some(next);
                break;
            }
            done.send(Ok(())).ok();
            (command, done) = next;
        }
        done.send(backend.command(command)).ok();
    }
}
