//! The main window.

mod menu;
mod pages;
mod panel;
mod player_bar;
mod settings;
mod setup;
mod sidebar;
mod signin;
mod visual;
mod widgets;

use crate::{
    api::Spotify,
    art::ArtCache,
    auth::{Session, SignedOut},
    backend::Backend,
    demo::Demo,
    model::*,
    player::{Player, PlayerEvent},
    theme::Theme,
};
use gpui::{prelude::*, *};
use gpui_component::input::{InputEvent, InputState};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

actions!(
    spot,
    [
        Quit, TogglePlay, NextTrack, PrevTrack, VolumeUp, VolumeDown, GoBack, GoForward, FocusSearch,
        ShowLyrics, ShowQueue, ToggleFull, Refresh, Escape, Love, Minimize, OpenSettings, ToggleSidebar, ToggleVisual
    ]
);

pub fn bind(cx: &mut App) {
    let w = Some("Workspace");
    let no_input = Some("Workspace && !Input");
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("space", TogglePlay, no_input),
        KeyBinding::new("cmd-right", NextTrack, no_input),
        KeyBinding::new("cmd-left", PrevTrack, no_input),
        KeyBinding::new("cmd-up", VolumeUp, no_input),
        KeyBinding::new("cmd-down", VolumeDown, no_input),
        KeyBinding::new("cmd-[", GoBack, w),
        KeyBinding::new("cmd-]", GoForward, w),
        KeyBinding::new("cmd-f", FocusSearch, w),
        KeyBinding::new("cmd-l", ShowLyrics, w),
        KeyBinding::new("cmd-u", ShowQueue, w),
        KeyBinding::new("cmd-shift-f", ToggleFull, w),
        KeyBinding::new("cmd-r", Refresh, w),
        KeyBinding::new("cmd-d", Love, w),
        KeyBinding::new("cmd-,", OpenSettings, w),
        KeyBinding::new("cmd-\\", ToggleSidebar, w),
        KeyBinding::new("cmd-shift-v", ToggleVisual, w),
        KeyBinding::new("escape", Escape, no_input),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.set_menus(vec![
        Menu { name: "gpui-spot".into(), items: vec![MenuItem::action("Settings…", OpenSettings), MenuItem::separator(), MenuItem::action("Quit gpui-spot", Quit)] },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Search", FocusSearch),
                MenuItem::action("Back", GoBack),
                MenuItem::action("Forward", GoForward),
                MenuItem::action("Reload", Refresh),
                MenuItem::separator(),
                MenuItem::action("Lyrics", ShowLyrics),
                MenuItem::action("Up Next", ShowQueue),
                MenuItem::action("Full-Screen Player", ToggleFull),
                MenuItem::action("Visualizer", ToggleVisual),
                MenuItem::action("Toggle Sidebar", ToggleSidebar),
            ],
        },
        Menu {
            name: "Controls".into(),
            items: vec![
                MenuItem::action("Play / Pause", TogglePlay),
                MenuItem::action("Next", NextTrack),
                MenuItem::action("Previous", PrevTrack),
                MenuItem::action("Increase Volume", VolumeUp),
                MenuItem::action("Decrease Volume", VolumeDown),
                MenuItem::action("Love", Love),
            ],
        },
        Menu { name: "Window".into(), items: vec![MenuItem::action("Minimize", Minimize)] },
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Home,
    Search,
    Artists,
    Albums,
    Songs,
    Album(SharedString),
    Playlist(SharedString),
    Artist(SharedString),
}

pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(SharedString),
}

pub enum Header {
    Album(Album),
    Playlist(Playlist),
    Songs,
}

/// A virtualised song list with an optional header, loaded page by page.
pub struct TrackPage {
    pub header: Header,
    pub tracks: Vec<Track>,
    pub total: usize,
    pub next: Option<usize>,
    pub loading: bool,
    pub error: Option<SharedString>,
    pub list: ListState,
}

impl TrackPage {
    fn new(header: Header) -> Self {
        // One extra item each for the header and footer.
        let list = ListState::new(2, ListAlignment::Top, px(600.));
        TrackPage { header, tracks: vec![], total: 0, next: Some(0), loading: false, error: None, list }
    }
    pub fn uri(&self) -> Option<SharedString> {
        match &self.header {
            Header::Album(a) => Some(a.uri.clone()),
            Header::Playlist(p) => Some(p.uri.clone()),
            Header::Songs => None,
        }
    }
}

pub enum Detail {
    Tracks(TrackPage),
    Artist(ArtistDetail),
}

/// Where a clicked row's track came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Page(Route),
    HomeTop,
    HomeRecent,
    Search,
    ArtistTop(SharedString),
    Queue,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Lyrics,
    Queue,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Slider {
    Seek,
    Volume,
    Eq(usize),
    Blur,
    Tint,
}

#[derive(Clone)]
pub enum Popup {
    Track { track: Track, at: Point<Pixels>, playlists: bool, remote_list: Source, ix: usize },
    Devices { at: Point<Pixels> },
    Account { at: Point<Pixels> },
}

pub struct Workspace {
    backend: Option<Arc<dyn Backend>>,
    player: Option<Entity<Player>>,
    art: Entity<ArtCache>,
    theme: Theme,
    focus: FocusHandle,
    /// Bumped on sign-out; results from an earlier session are dropped.
    epoch: usize,
    user: User,

    history: Vec<Route>,
    at: usize,

    home: Load<Home>,
    home_at: Instant,
    playlists: Vec<Playlist>,
    albums: Vec<Album>,
    albums_next: Option<usize>,
    albums_loading: bool,
    albums_error: Option<SharedString>,
    artists: Option<Load<Vec<Artist>>>,
    details: HashMap<Route, Load<Detail>>,

    search: Entity<InputState>,
    query: SharedString,
    results: Load<SearchResults>,
    search_seq: usize,

    scrolls: HashMap<Route, ScrollHandle>,
    grid_scroll: UniformListScrollHandle,
    artists_scroll: UniformListScrollHandle,

    settings: crate::settings::Settings,
    settings_open: bool,
    settings_tab: settings::Tab,
    settings_swap: Instant,
    save_seq: usize,
    outputs: Vec<crate::audio::Output>,
    audio: Arc<crate::audio::Audio>,
    analyzer: crate::dsp::Analyzer,
    spectrum: crate::dsp::Spectrum,
    spectrum_at: Instant,
    started: Instant,
    anim: crate::anim::Anim,
    /// When the current page appeared.
    page_at: Instant,
    panel_at: Instant,
    hovered: Option<SharedString>,
    sidebar_open: bool,
    sidebar_width: f32,
    panel_width: f32,
    full_visual: bool,
    /// Artwork layers for the now-playing panel.
    art_now: Option<crate::art::Art>,
    art_was: Option<crate::art::Art>,
    art_at: Instant,
    /// A visualizer was drawn this frame, so another is due.
    visual_shown: std::cell::Cell<bool>,
    visual_queued: bool,
    last_toast: Option<SharedString>,
    panel: Option<Panel>,
    panel_last: Panel,
    full: bool,
    lyrics_panel: ScrollHandle,
    lyrics_full: ScrollHandle,
    lyrics_track: Option<SharedString>,
    lyrics_manual_until: Instant,

    drag: Option<(&'static str, Slider, f32)>,
    slider_bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    popup: Option<Popup>,
    toast: Option<SharedString>,
    toast_seq: usize,

    client_id: Entity<InputState>,
    setup: bool,
    setup_error: Option<SharedString>,
    engine_key: Entity<InputState>,
    signing_in: Option<Arc<AtomicBool>>,
    sign_in_error: Option<SharedString>,

    _subs: Vec<Subscription>,
    player_subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search").clean_on_escape());
        let client_id = cx.new(|cx| InputState::new(window, cx).placeholder("Client ID"));
        let engine_key = cx.new(|cx| InputState::new(window, cx).placeholder("Soloist key").masked(true));
        let art = cx.new(ArtCache::new);
        let focus = cx.focus_handle();
        focus.focus(window);
        sync_component_theme(window, cx);

        let subs = vec![
            cx.observe(&art, |_, _, cx| cx.notify()),
            cx.subscribe(&search, |this, _, ev: &InputEvent, cx| match ev {
                InputEvent::Change => this.search_changed(Duration::from_millis(280), cx),
                InputEvent::PressEnter { .. } => this.search_changed(Duration::ZERO, cx),
                _ => {}
            }),
            cx.subscribe(&client_id, |this, _, ev: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.begin_sign_in(cx);
                }
            }),
            cx.observe_window_appearance(window, |_, window, cx| {
                sync_component_theme(window, cx);
                cx.notify();
            }),
        ];
        let now = Instant::now();
        let mut this = Workspace {
            backend: None, player: None, art, theme: Theme::of(window), focus, epoch: 0, user: User::default(),
            history: vec![Route::Home], at: 0,
            home: Load::Loading, home_at: now, playlists: vec![],
            albums: vec![], albums_next: Some(0), albums_loading: false, albums_error: None,
            artists: None, details: HashMap::new(),
            search, query: "".into(), results: Load::Ready(SearchResults::default()), search_seq: 0,
            scrolls: HashMap::new(), grid_scroll: UniformListScrollHandle::new(),
            artists_scroll: UniformListScrollHandle::new(),
            settings: crate::settings::Settings::load(), settings_open: false, settings_tab: settings::Tab::Equalizer,
            settings_swap: now, save_seq: 0, outputs: vec![], audio: crate::audio::Audio::new(),
            analyzer: crate::dsp::Analyzer::new(), spectrum: Default::default(), spectrum_at: now, started: now,
            anim: crate::anim::Anim::new(), page_at: now, panel_at: now, hovered: None, sidebar_open: true, sidebar_width: sidebar::WIDTH, panel_width: panel::WIDTH, full_visual: false,
            art_now: None, art_was: None, art_at: now, visual_shown: Default::default(), visual_queued: false, last_toast: None,
            panel: Some(Panel::Lyrics), panel_last: Panel::Lyrics, full: false,
            lyrics_panel: ScrollHandle::new(), lyrics_full: ScrollHandle::new(), lyrics_track: None,
            lyrics_manual_until: now,
            drag: None, slider_bounds: Default::default(), popup: None, toast: None, toast_seq: 0,
            client_id, setup: false, setup_error: None, engine_key, signing_in: None, sign_in_error: None,
            _subs: subs, player_subs: vec![],
        };
        this.anim.enabled.set(this.settings.animations);
        cx.on_app_quit(|this, _| {
            // Restore the sample rate and release the tap.
            this.audio.shutdown();
            this.settings.save();
            async {}
        })
        .detach();
        if demo {
            this.connect(Arc::new(Demo::new()), cx);
            #[cfg(debug_assertions)]
            this.debug_open(window, cx);
        } else if let Some(session) = Session::load() {
            let id = session.client_id.clone();
            this.client_id.update(cx, |s, cx| s.set_value(id, window, cx));
            this.connect(Arc::new(Spotify::new(session, crate::engine::Engine::new().ok())), cx);
            #[cfg(debug_assertions)]
            this.debug_open(window, cx);
        }
        this
    }

    /// `GPUI_SPOT_OPEN=album:al0` and friends, for screenshots.
    #[cfg(debug_assertions)]
    fn debug_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(target) = std::env::var("GPUI_SPOT_OPEN") else { return };
        let (kind, id) = target.split_once(':').unwrap_or((&target, ""));
        let id = SharedString::from(id.to_string());
        match kind {
            "album" => self.go(Route::Album(id), cx),
            "playlist" => self.go(Route::Playlist(id), cx),
            "artist" => self.go(Route::Artist(id), cx),
            "songs" => self.go(Route::Songs, cx),
            "albums" => self.go(Route::Albums, cx),
            "artists" => self.go(Route::Artists, cx),
            "search" => {
                self.search.update(cx, |s, cx| s.set_value(id, window, cx));
                self.search_changed(Duration::ZERO, cx);
            }
            "full" => self.full = true,
            "setup" => self.setup = true,
            "visual" => {
                self.full = true;
                self.full_visual = true;
                if let Some(v) = crate::settings::Visual::ALL.iter().find(|v| v.name().eq_ignore_ascii_case(&id)) {
                    self.settings.visual = *v;
                }
            }
            "settings" => {
                self.settings_open = true;
                self.outputs = crate::audio::outputs();
                self.settings_tab = match id.as_ref() {
                    "quality" => settings::Tab::Quality,
                    "visuals" => settings::Tab::Visuals,
                    "look" => settings::Tab::Look,
                    _ => settings::Tab::Equalizer,
                };
            }
            "queue" => self.panel = Some(Panel::Queue),
            "menu" => {
                let track = Demo::new().album_tracks(&Demo::new().album("al0").unwrap(), 0).unwrap().items[3].clone();
                self.popup = Some(Popup::Track { track, at: point(px(500.), px(300.)), playlists: id == "add", remote_list: Source::HomeTop, ix: 0 });
            }
            _ => {}
        }
    }

    fn connect(&mut self, backend: Arc<dyn Backend>, cx: &mut Context<Self>) {
        self.epoch += 1;
        self.art.update(cx, |a, _| a.set_backend(backend.clone()));
        let player = cx.new(|cx| Player::new(backend.clone(), cx));
        self.player_subs = vec![
            cx.observe(&player, |_, _, cx| cx.notify()),
            cx.subscribe(&player, |this, _, ev: &PlayerEvent, cx| match ev {
                PlayerEvent::Error(e) => this.fail(e, cx),
            }),
        ];
        self.player = Some(player);
        self.backend = Some(backend);
        self.run(cx, |b| b.me(), |this, r, cx| match r {
            Ok(u) => this.user = u,
            Err(e) => this.fail(&e, cx),
        });
        self.watch_engine(cx);
        self.load_home(cx);
        self.load_playlists(cx);
        cx.notify();
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        if self.backend.is_none() {
            return;
        }
        if let Some(e) = self.backend.as_ref().and_then(|b| b.engine().cloned()) {
            cx.background_executor().spawn(async move { e.reset() }).detach();
        }
        self.setup = false;
        // Leaving the demo must not discard a real sign-in.
        if self.user.id != "demo" {
            Session::delete();
        }
        self.user = User::default();
        self.epoch += 1;
        self.backend = None;
        self.player = None;
        self.player_subs.clear();
        self.history = vec![Route::Home];
        self.at = 0;
        self.home = Load::Loading;
        self.playlists.clear();
        self.albums.clear();
        self.albums_next = Some(0);
        self.albums_loading = false;
        self.artists = None;
        self.details.clear();
        self.results = Load::Ready(SearchResults::default());
        self.full = false;
        self.popup = None;
        cx.notify();
    }

    /// Runs blocking backend work off the main thread.
    fn run<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce(Arc<dyn Backend>) -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, anyhow::Result<T>, &mut Context<Self>) + 'static,
    ) {
        let Some(backend) = self.backend.clone() else { return };
        let epoch = self.epoch;
        let task = cx.background_executor().spawn(async move { work(backend) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.epoch == epoch {
                    done(this, result, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn fail(&mut self, e: &anyhow::Error, cx: &mut Context<Self>) {
        if e.is::<SignedOut>() {
            self.sign_in_error = Some(e.to_string().into());
            self.sign_out(cx);
        } else {
            self.say(e.to_string(), cx);
        }
    }

    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.toast = Some(text.clone());
        self.last_toast = Some(text);
        self.toast_seq += 1;
        let seq = self.toast_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            this.update(cx, |this, cx| {
                if this.toast_seq == seq {
                    this.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ---- loading -----------------------------------------------------------

    fn load_home(&mut self, cx: &mut Context<Self>) {
        self.home_at = Instant::now();
        self.run(cx, |b| b.home(), |this, r, cx| match r {
            Ok(h) => this.home = Load::Ready(h),
            Err(e) => {
                // Keep showing an older copy if there is one.
                if !matches!(this.home, Load::Ready(_)) {
                    this.home = Load::Failed(e.to_string().into());
                }
                if e.is::<SignedOut>() {
                    this.fail(&e, cx);
                }
            }
        });
    }

    fn load_playlists(&mut self, cx: &mut Context<Self>) {
        self.run(cx, |b| b.playlists(), |this, r, cx| match r {
            Ok(p) => this.playlists = p,
            Err(e) => this.fail(&e, cx),
        });
    }

    fn load_albums(&mut self, cx: &mut Context<Self>) {
        let Some(offset) = self.albums_next.filter(|_| !self.albums_loading) else { return };
        self.albums_loading = true;
        self.run(cx, move |b| b.saved_albums(offset), |this, r, _| {
            this.albums_loading = false;
            match r {
                Ok(p) => {
                    this.albums.extend(p.items);
                    this.albums_next = p.next;
                }
                Err(e) => {
                    this.albums_next = None;
                    this.albums_error = Some(e.to_string().into());
                }
            }
        });
    }

    fn ensure(&mut self, route: &Route, cx: &mut Context<Self>) {
        match route {
            Route::Home => {
                if self.home_at.elapsed() > Duration::from_secs(180) {
                    self.load_home(cx);
                }
            }
            Route::Search => {}
            Route::Albums => {
                if self.albums.is_empty() {
                    self.load_albums(cx);
                }
            }
            Route::Artists => {
                if self.artists.is_none() {
                    self.artists = Some(Load::Loading);
                    self.run(cx, |b| b.followed_artists(), |this, r, _| {
                        this.artists = Some(match r {
                            Ok(a) => Load::Ready(a),
                            Err(e) => Load::Failed(e.to_string().into()),
                        })
                    });
                }
            }
            Route::Songs => {
                if !self.details.contains_key(route) {
                    let page = TrackPage::new(Header::Songs);
                    self.details.insert(route.clone(), Load::Ready(Detail::Tracks(page)));
                    self.load_tracks(route.clone(), cx);
                }
            }
            Route::Album(id) | Route::Playlist(id) | Route::Artist(id) => {
                if self.details.contains_key(route) {
                    return;
                }
                self.details.insert(route.clone(), Load::Loading);
                let (r, id) = (route.clone(), id.clone());
                self.run(
                    cx,
                    {
                        let r = r.clone();
                        // Built here, not in the background: ListState isn't Send.
                        move |b| match r {
                            Route::Album(_) => b.album(&id).map(Fetched::Album),
                            Route::Playlist(_) => b.playlist(&id).map(Fetched::Playlist),
                            _ => b.artist(&id).map(Fetched::Artist),
                        }
                    },
                    move |this, result, cx| {
                        let load = match result {
                            Ok(Fetched::Album(a)) => Load::Ready(Detail::Tracks(TrackPage::new(Header::Album(a)))),
                            Ok(Fetched::Playlist(p)) => Load::Ready(Detail::Tracks(TrackPage::new(Header::Playlist(p)))),
                            Ok(Fetched::Artist(a)) => Load::Ready(Detail::Artist(a)),
                            Err(e) => Load::Failed(e.to_string().into()),
                        };
                        this.details.insert(r.clone(), load);
                        this.load_tracks(r, cx);
                    },
                );
            }
        }
        let uri = match self.details.get(route) {
            Some(Load::Ready(Detail::Tracks(p))) => p.uri(),
            Some(Load::Ready(Detail::Artist(a))) => Some(a.artist.uri.clone()),
            _ => None,
        };
        if let (Some(uri), Some(p)) = (uri, &self.player) {
            p.update(cx, |p, cx| p.check_saved(uri, cx));
        }
    }

    fn load_tracks(&mut self, route: Route, cx: &mut Context<Self>) {
        let Some(Load::Ready(detail)) = self.details.get_mut(&route) else { return };
        let uri = match detail {
            Detail::Tracks(p) => p.uri(),
            Detail::Artist(a) => Some(a.artist.uri.clone()),
        };
        if let (Some(uri), Some(p)) = (uri, &self.player) {
            p.update(cx, |p, cx| p.check_saved(uri, cx));
        }
        let Detail::Tracks(page) = detail else { return };
        let Some(offset) = page.next.filter(|_| !page.loading) else { return };
        page.loading = true;
        let album = match &page.header {
            Header::Album(a) => Some(a.clone()),
            _ => None,
        };
        let r = route.clone();
        self.run(
            cx,
            move |b| match (&r, album) {
                (Route::Playlist(id), _) => b.playlist_tracks(id, offset),
                (_, Some(a)) => b.album_tracks(&a, offset),
                _ => b.saved_tracks(offset),
            },
            move |this, result, cx| {
                let Some(Load::Ready(Detail::Tracks(page))) = this.details.get_mut(&route) else { return };
                page.loading = false;
                match result {
                    Ok(p) => {
                        let at = page.tracks.len() + 1;
                        // Splicing the footer out and back makes it re-measure.
                        page.list.splice(at..at + 1, p.items.len() + 1);
                        page.tracks.extend(p.items);
                        page.total = p.total;
                        page.next = p.next;
                        if page.tracks.len() < 30 {
                            this.load_tracks(route, cx);
                        }
                    }
                    Err(e) => {
                        page.next = None;
                        page.error = Some(e.to_string().into());
                        let at = page.tracks.len() + 1;
                        page.list.splice(at..at + 1, 1);
                    }
                }
            },
        );
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let route = self.route();
        match route {
            Route::Home => {
                self.load_home(cx);
                self.load_playlists(cx);
            }
            Route::Albums => {
                self.albums.clear();
                self.albums_next = Some(0);
                self.albums_error = None;
            }
            Route::Artists => self.artists = None,
            Route::Search => self.search_changed(Duration::ZERO, cx),
            _ => {
                self.details.remove(&route);
            }
        }
        self.ensure(&route, cx);
        cx.notify();
    }

    fn search_changed(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let q = self.search.read(cx).value().trim().to_string();
        self.search_seq += 1;
        if q.is_empty() {
            self.query = "".into();
            self.results = Load::Ready(SearchResults::default());
            cx.notify();
            return;
        }
        let seq = self.search_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| {
                if this.search_seq != seq {
                    return;
                }
                if this.query.is_empty() || !matches!(this.results, Load::Ready(_)) {
                    this.results = Load::Loading;
                }
                this.query = q.clone().into();
                this.go(Route::Search, cx);
                this.run(cx, move |b| b.search(&q), move |this, r, _| {
                    if this.search_seq == seq {
                        this.results = match r {
                            Ok(r) => Load::Ready(r),
                            Err(e) => Load::Failed(e.to_string().into()),
                        };
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    // ---- navigation --------------------------------------------------------

    pub fn route(&self) -> Route {
        self.history[self.at].clone()
    }

    pub fn go(&mut self, route: Route, cx: &mut Context<Self>) {
        self.full = false;
        self.popup = None;
        if self.route() != route {
            self.history.truncate(self.at + 1);
            self.history.push(route.clone());
            self.at += 1;
            self.page_at = Instant::now();
        }
        self.ensure(&route, cx);
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let to = if forward { self.at + 1 } else { self.at.wrapping_sub(1) };
        if to < self.history.len() {
            self.at = to;
            self.page_at = Instant::now();
            let route = self.route();
            self.ensure(&route, cx);
            cx.notify();
        }
    }

    // ---- playback ----------------------------------------------------------

    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        if let Some(p) = self.player.clone() {
            p.update(cx, |p, cx| p.send(command, cx));
        }
    }

    fn source_tracks(&self, source: &Source, cx: &App) -> Vec<Track> {
        match source {
            Source::Page(r) => match self.details.get(r) {
                Some(Load::Ready(Detail::Tracks(p))) => p.tracks.clone(),
                _ => vec![],
            },
            Source::HomeTop | Source::HomeRecent => match &self.home {
                Load::Ready(h) if *source == Source::HomeTop => h.top_tracks.clone(),
                Load::Ready(h) => h.recent_tracks.clone(),
                _ => vec![],
            },
            Source::Search => match &self.results {
                Load::Ready(r) => r.tracks.clone(),
                _ => vec![],
            },
            Source::ArtistTop(id) => match self.details.get(&Route::Artist(id.clone())) {
                Some(Load::Ready(Detail::Artist(a))) => a.top.clone(),
                _ => vec![],
            },
            Source::Queue => self.player.as_ref().map(|p| p.read(cx).queue.clone()).unwrap_or_default(),
        }
    }

    pub fn play(&mut self, source: &Source, ix: usize, cx: &mut Context<Self>) {
        let tracks = self.source_tracks(source, cx);
        let Some(track) = tracks.get(ix).cloned() else { return };
        if !track.playable {
            self.say("This song isn't available in your region", cx);
            return;
        }
        let context = match source {
            Source::Page(r) => match self.details.get(r) {
                Some(Load::Ready(Detail::Tracks(p))) => p.uri(),
                _ => None,
            },
            _ => None,
        };
        let play = match context {
            Some(uri) => {
                let upcoming = tracks[ix..].iter().take(31).cloned().collect();
                PlaySource::Context { uri, track_uri: Some(track.uri), upcoming }
            }
            None => PlaySource::Tracks { tracks, index: ix },
        };
        self.send(Command::Play(play), cx);
    }

    /// The Play and Shuffle buttons at the top of a page.
    pub fn play_page(&mut self, route: &Route, shuffle: bool, cx: &mut Context<Self>) {
        self.send(Command::Shuffle(shuffle), cx);
        match self.details.get(route) {
            Some(Load::Ready(Detail::Tracks(p))) => match p.uri() {
                Some(uri) => self.play_uri(uri, cx),
                None if !p.tracks.is_empty() => {
                    let index = if shuffle { rand::random_range(0..p.tracks.len()) } else { 0 };
                    self.play(&Source::Page(route.clone()), index, cx)
                }
                None => {}
            },
            Some(Load::Ready(Detail::Artist(a))) => self.play_uri(a.artist.uri.clone(), cx),
            _ => {}
        }
    }

    pub fn play_uri(&mut self, uri: SharedString, cx: &mut Context<Self>) {
        self.send(Command::Play(PlaySource::Context { uri, track_uri: None, upcoming: vec![] }), cx);
    }

    fn set_volume(&mut self, v: u8, cx: &mut Context<Self>) {
        if self.player.as_ref().and_then(|p| p.read(cx).volume()).is_some_and(|old| old != v) {
            self.send(Command::Volume(v), cx);
        }
    }

    fn nudge_volume(&mut self, by: i16, cx: &mut Context<Self>) {
        if let Some(v) = self.player.as_ref().and_then(|p| p.read(cx).volume()) {
            self.set_volume((v as i16 + by).clamp(0, 100) as u8, cx);
        }
    }

    fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.full = false;
        if self.panel == Some(panel) {
            self.close_panel(cx);
            return;
        }
        if self.panel.is_some() {
            self.panel_at = Instant::now();
        }
        self.panel = Some(panel);
        self.panel_last = panel;
        if let (Some(Panel::Queue), Some(p)) = (self.panel, &self.player) {
            p.update(cx, |p, cx| p.refresh_queue(cx));
        }
        cx.notify();
    }

    /// Advances the spectrum that visualizers draw.
    fn update_spectrum(&mut self, cx: &App) {
        let now = Instant::now();
        let dt = (now - self.spectrum_at).as_secs_f32().min(0.1);
        self.spectrum_at = now;
        let playing = self.player.as_ref().is_some_and(|p| p.read(cx).state.playing);
        let target = if !playing {
            Default::default()
        } else if self.engine().is_none() {
            // Demo mode: there is no audio to analyze.
            crate::dsp::Spectrum::imitation(self.clock())
        } else {
            self.audio.spectrum(&mut self.analyzer).unwrap_or_default()
        };
        self.spectrum.ease(&target, dt);
    }

    pub(super) fn clock(&self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }

    pub(super) fn now_tint(&self, cx: &mut Context<Self>) -> Hsla {
        let art = self.player.as_ref().and_then(|p| p.read(cx).state.track.as_ref()?.art.clone());
        self.tint(art.as_ref(), cx).map_or(self.theme.accent, |a| a.tint)
    }

    /// Paces visualizer redraws at the chosen frame rate.
    fn queue_visual_frame(&mut self, cx: &mut Context<Self>) {
        let moving = self.spectrum.energy > 0.002 || self.player.as_ref().is_some_and(|p| p.read(cx).state.playing);
        if !self.visual_shown.replace(false) || !moving || self.visual_queued {
            return;
        }
        self.visual_queued = true;
        let wait = Duration::from_micros(1_000_000 / self.settings.visual_fps as u64);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this.visual_queued = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.panel = None;
        cx.notify();
    }

    fn love_current(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.player.clone() {
            p.update(cx, |p, cx| {
                if let Some(uri) = p.state.track.as_ref().map(|t| t.uri.clone()) {
                    p.toggle_saved(uri, cx);
                }
            });
        }
    }

    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((key, kind, value)) = &mut self.drag else { return };
        if let Some(b) = self.slider_bounds.borrow().get(key) {
            *value = match kind {
                // The fader's travel is inset by half its knob.
                Slider::Eq(_) => 1. - (at.y - b.top() - px(9.)) / (b.size.height - px(18.)).max(px(1.)),
                _ => (at.x - b.left()) / b.size.width.max(px(1.)),
            }
            .clamp(0., 1.);
        }
        let (kind, v) = (*kind, *value);
        match kind {
            Slider::Seek => {}
            Slider::Volume => self.set_volume((v * 100.).round() as u8, cx),
            Slider::Eq(band) => {
                let db = (v * 2. - 1.) * crate::dsp::MAX_DB;
                // Snap to zero, and to tenths.
                let db = if db.abs() < 0.5 { 0. } else { (db * 10.).round() / 10. };
                self.edit(cx, |s| {
                    *settings::eq_slot(s, band) = db;
                    s.eq.on = true;
                });
            }
            Slider::Blur => self.edit(cx, |s| s.blur = v * 1.5),
            Slider::Tint => self.edit(cx, |s| s.sidebar_tint = v),
        }
        cx.notify();
    }

    fn drag_end(&mut self, cx: &mut Context<Self>) {
        if let Some((_, Slider::Seek, v)) = self.drag.take_if(|_| true) {
            if let Some(d) = self.player.as_ref().map(|p| p.read(cx).duration()).filter(|d| *d > 0) {
                self.send(Command::Seek((d as f32 * v) as u64), cx);
                self.lyrics_manual_until = Instant::now();
            }
        }
        cx.notify();
    }
}

enum Fetched {
    Album(Album),
    Playlist(Playlist),
    Artist(ArtistDetail),
}

/// gpui-component's Root paints its own background; make it clear so the
/// sidebar's vibrancy shows through.
fn sync_component_theme(window: &mut Window, cx: &mut App) {
    gpui_component::Theme::sync_system_appearance(Some(window), cx);
    let theme = gpui_component::Theme::global_mut(cx);
    theme.background = transparent_black();
    theme.font_family = ".SystemUIFont".into();
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = Theme::of(window);
        let t = self.theme;
        let base = div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(t.text);

        if self.backend.is_none() {
            return base.child(self.render_sign_in(cx)).into_any_element();
        }

        self.apply_audio(cx);
        self.update_spectrum(cx);
        // Keep each sidebar's contents at a stable width while its clipping bounds move.
        self.sidebar_width = sidebar::WIDTH * self.anim.to("sidebar-width", f32::from(self.sidebar_open));
        self.panel_width = panel::WIDTH * self.anim.to("panel-width", f32::from(self.panel.is_some()));
        let full = self.anim.enter("fullscreen", 0., f32::from(self.full), 23.).clamp(0., 1.);
        let toast_shown = self.anim.enter("toast", 0., f32::from(self.toast.is_some()), 25.);
        if toast_shown == 0. && self.toast.is_none() {
            self.last_toast = None;
        }

        let drag_move = cx.listener(|this, event: &MouseMoveEvent, _, cx| {
            if this.drag.is_none() {
                return;
            }
            // The button may have come up outside the window.
            if event.pressed_button == Some(MouseButton::Left) {
                this.drag_to(event.position, cx);
            } else {
                this.drag_end(cx);
            }
        });
        let drag_end = cx.listener(|this, event: &MouseUpEvent, _, cx| {
            if event.button == MouseButton::Left && this.drag.is_some() {
                // Commit where it was let go.
                this.drag_to(event.position, cx);
                this.drag_end(cx);
            }
        });
        let drag_events = canvas(|_, _, _| {}, move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    drag_move(event, window, cx);
                }
            });
            // Window-level, not hit-tested: overlays cover the root element.
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    drag_end(event, window, cx);
                }
            });
        }).absolute().size_0();
        let toast = self.last_toast.clone().filter(|_| toast_shown > 0.).map(|text| {
            div().absolute().bottom(px(82. + 10. * toast_shown)).right(px(24.)).max_w(px(420.))
                .opacity(toast_shown).rounded(px(12.)).overflow_hidden().border_1().border_color(t.edge)
                .child(visual::frost(24. * self.settings.blur, px(12.)))
                .child(div().relative().rounded(px(12.)).bg(t.glass).px(px(14.)).py(px(9.)).child(text))
        });
        let ui = base
            .on_action(cx.listener(|this, _: &TogglePlay, _, cx| {
                if let Some(p) = this.player.clone() {
                    p.update(cx, |p, cx| p.toggle(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &NextTrack, _, cx| this.send(Command::Next, cx)))
            .on_action(cx.listener(|this, _: &PrevTrack, _, cx| this.send(Command::Previous, cx)))
            .on_action(cx.listener(|this, _: &VolumeUp, _, cx| this.nudge_volume(6, cx)))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| this.nudge_volume(-6, cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.full = false;
                this.sidebar_open = true;
                this.search.update(cx, |s, cx| s.focus(window, cx));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowLyrics, _, cx| this.toggle_panel(Panel::Lyrics, cx)))
            .on_action(cx.listener(|this, _: &ShowQueue, _, cx| this.toggle_panel(Panel::Queue, cx)))
            .on_action(cx.listener(|this, _: &ToggleFull, _, cx| {
                this.full = !this.full;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| this.refresh(cx)))
            .on_action(cx.listener(|this, _: &Love, _, cx| this.love_current(cx)))
            .on_action(cx.listener(|_, _: &Minimize, window, _| window.minimize_window()))
            .on_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.popup.take().is_none() && !std::mem::take(&mut this.settings_open) && !std::mem::take(&mut this.setup) {
                    this.full = false;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.settings_open = !this.settings_open;
                this.outputs = crate::audio::outputs();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleVisual, _, cx| {
                this.full_visual = !(this.full && this.full_visual);
                this.full = true;
                cx.notify();
            }))
            // Always present, so a quick click's release isn't missed.
            .child(drag_events)
            .when(full < 1., |el| {
                el.when(self.sidebar_width > 0., |el| {
                    el.child(div().relative().flex_none().w(px(self.sidebar_width)).h_full().overflow_hidden()
                        .child(div().absolute().top_0().right_0().w(px(sidebar::WIDTH)).h_full()
                            .child(self.render_sidebar(cx))))
                })
                .child(self.render_main(window, cx))
                .when(self.panel_width > 0., |el| {
                    el.child(div().relative().flex_none().w(px(self.panel_width)).h_full().overflow_hidden()
                        .child(self.render_panel(window, cx)))
                })
            })
            .when(full > 0., |el| {
                el.child(visual::frost(30. * self.settings.blur * full, px(0.)))
                    .child(div().absolute().inset_0().occlude().opacity(full)
                    .top(px(18. * (1. - full)))
                    .child(self.render_full(window, cx)))
            })
            .when_some(self.render_settings(cx), |el, p| el.child(p))
            .when_some(self.render_setup(cx), |el, p| el.child(p))
            .when_some(self.render_popup(cx), |el, p| el.child(p))
            .children(toast);
        self.queue_visual_frame(cx);
        if self.anim.finish() {
            window.request_animation_frame();
        }
        ui
            .into_any_element()
    }
}
