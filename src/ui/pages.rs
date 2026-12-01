use super::{widgets::*, *};

const PAD: f32 = 32.;
const GAP: f32 = 22.;
/// Room for the floating player.
const BOTTOM: f32 = 104.;
const HEADER: f32 = 280.;

impl Workspace {
    fn content_width(&self, window: &Window) -> f32 {
        f32::from(window.viewport_size().width) - self.sidebar_width - self.panel_width
    }

    /// (columns, card width) for a full-width grid.
    fn grid(&self, window: &Window) -> (usize, f32) {
        let w = self.content_width(window) - PAD * 2.;
        let cols = (((w + GAP) / (170. + GAP)).floor() as usize).max(2);
        (cols, ((w - GAP * (cols - 1) as f32) / cols as f32).floor())
    }

    pub(super) fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let route = self.route();
        let (back, fwd) = (self.at > 0, self.at + 1 < self.history.len());
        let page = match &route {
            Route::Home => self.render_home(cx),
            Route::Search => self.render_search(window, cx),
            Route::Albums => self.render_albums(window, cx),
            Route::Artists => self.render_artists(window, cx),
            Route::Songs | Route::Album(_) | Route::Playlist(_) | Route::Artist(_) => self.render_detail(route.clone(), window, cx),
        };
        let page_in = self.anim.since(self.page_at, 0., 0.42);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(t.bg)
            .child(
                div()
                    .id("toolbar")
                    .flex_none()
                    .h(px(46.))
                    // Keep the controls clear of the native traffic lights as the sidebar retracts.
                    .pl(px(if cfg!(target_os = "macos") { (88. - self.sidebar_width).max(20.) } else { 20. }))
                    // Wayland desktops may draw no title bar.
                    .when(cfg!(target_os = "linux"), |el| el.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()))
                    .pr(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .on_click(|ev, window, _| {
                        if ev.click_count() == 2 {
                            window.titlebar_double_click();
                        }
                    })
                    .child(icon_button("toggle-sidebar", "sidebar", 16., if self.sidebar_open { t.text } else { t.dim }, &t)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_open = !this.sidebar_open;
                            cx.notify();
                        })))
                    .child(icon_button("back", "back", 16., if back { t.text } else { t.faint }, &t)
                        .on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.step(false, cx) })))
                    .child(icon_button("fwd", "forward", 16., if fwd { t.text } else { t.faint }, &t)
                        .on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.step(true, cx) }))),
            )
            .child(div().flex_1().min_h_0().pt(px(8. * (1. - page_in))).opacity(page_in).child(page))
            .when(page_in < 1., |el| el.child(visual::frost(26. * self.settings.blur * (1. - page_in), px(0.))))
            .child(self.render_player_bar(window, cx))
    }

    fn scroll_page(&mut self, route: Route, title: &str, body: Vec<AnyElement>) -> AnyElement {
        let handle = self.scrolls.entry(route.clone()).or_default().clone();
        div()
            .id(SharedString::from(format!("page-{route:?}")))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&handle)
            .child(page_title(title))
            .children(body)
            .child(div().h(px(BOTTOM)))
            .into_any_element()
    }

    fn render_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let home = match &self.home {
            Load::Ready(h) => h.clone(),
            Load::Loading => return message("", "Loading…", &self.theme).into_any_element(),
            Load::Failed(e) => return self.retry(e.clone(), cx),
        };
        let mut body = Vec::new();

        // Top Picks: a mix of favourite artists, recent albums and playlists.
        let mut picks = Vec::new();
        let mut artists = home.top_artists.iter();
        let mut albums = home.recent_albums.iter();
        let mut lists = self.playlists.clone().into_iter();
        for _ in 0..4 {
            if let Some(a) = albums.next() {
                picks.push(("Back to this album", a.title.clone(), a.artist_line(), a.art.clone(), Route::Album(a.id.clone()), a.uri.clone()));
            }
            if let Some(p) = lists.next() {
                picks.push(("Your playlist", p.title, p.owner, p.art, Route::Playlist(p.id), p.uri));
            }
            if let Some(a) = artists.next() {
                picks.push(("On repeat", a.name.clone(), "Artist".into(), a.art.clone(), Route::Artist(a.id.clone()), a.uri.clone()));
            }
        }
        if !picks.is_empty() {
            let items = picks.into_iter().enumerate().map(|(i, (why, title, sub, art, route, uri))| {
                self.pick_card(i, why, title, sub, art, route, uri, cx)
            });
            let items = items.collect();
            body.push(self.shelf("picks", "Top Picks for You", items).into_any_element());
        }
        if !home.recent_albums.is_empty() {
            let items = home.recent_albums.iter()
                .map(|a| self.album_card("recent", a, px(168.), false, cx).into_any_element()).collect();
            body.push(self.shelf("recent", "Recently Played", items).into_any_element());
        }
        if !home.top_tracks.is_empty() {
            body.push(self.song_shelf("toptracks", "Your Top Songs", &home.top_tracks, Source::HomeTop, cx));
        }
        if !home.top_artists.is_empty() {
            let items = home.top_artists.iter()
                .map(|a| self.artist_card("topartist", a, px(148.), cx).into_any_element()).collect();
            body.push(self.shelf("topartists", "Artists You Love", items).into_any_element());
        }
        if !home.recent_tracks.is_empty() {
            let n = home.recent_tracks.len().min(24);
            body.push(self.song_shelf("recenttracks", "Jump Back In", &home.recent_tracks[..n], Source::HomeRecent, cx));
        }
        if body.is_empty() {
            return message("Welcome", "Play something and it will show up here.", &self.theme).into_any_element();
        }
        self.scroll_page(Route::Home, "Home", body)
    }

    #[allow(clippy::too_many_arguments)]
    fn pick_card(
        &self, i: usize, why: &'static str, title: SharedString, sub: SharedString, art: Option<SharedString>,
        route: Route, uri: SharedString, cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("pick-{i}"));
        let w = px(224.);
        let tint = self.tint(art.as_ref(), cx).map_or(self.theme.placeholder, |a| a.tint);
        // Dark enough for white text whatever the artwork.
        let base = Hsla { l: (tint.l * 0.62).clamp(0.14, 0.36), s: tint.s.min(0.7), ..tint };
        div()
            .id(id.clone())
            .group(id.clone())
            .flex_none()
            .w(w)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.go(route.clone(), cx)))
            .child(div().mb(px(6.)).text_size(px(12.)).text_color(self.theme.dim).child(why))
            .child(
                div()
                    .relative()
                    .rounded(px(14.))
                    .bg(base)
                    .overflow_hidden()
                    .child(
                        // Fixed, so covers that aren't square can't stretch the row.
                        div().relative().w(w).h(w).rounded_t(px(14.)).overflow_hidden().map(|el| match self.tint(art.as_ref(), cx) {
                            Some(a) => el.child(img(a.image).absolute().top_0().left_0().w(w).h(w).rounded_t(px(14.)).object_fit(ObjectFit::Cover)),
                            None => el.child(div().w(w).h(w).bg(self.theme.placeholder)),
                        }),
                    )
                    .child(
                        div()
                            .h(px(64.))
                            .px(px(14.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .text_color(white())
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(div().truncate().text_color(hsla(0., 0., 1., 0.7)).child(sub)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id}-play")))
                            .absolute()
                            .right(px(12.))
                            .bottom(px(14.))
                            .size(px(36.))
                            .rounded_full()
                            .bg(hsla(0., 0., 1., 0.92))
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover(id.clone(), |s| s.visible())
                            .child(icon("play", 16., black()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.play_uri(uri.clone(), cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Songs in columns of four.
    fn song_shelf(&self, id: &'static str, title: &str, tracks: &[Track], source: Source, cx: &mut Context<Self>) -> AnyElement {
        let cols = tracks.chunks(4).enumerate().map(|(c, chunk)| {
            div()
                .flex_none()
                .w(px(310.))
                .children(chunk.iter().enumerate().map(|(r, t)| {
                    let ix = c * 4 + r;
                    self.small_row(format!("{id}-{ix}").into(), t, source.clone(), ix, cx)
                }))
                .into_any_element()
        });
        let cols = cols.collect();
        self.shelf(id, title, cols).into_any_element()
    }

    fn render_search(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        if self.query.is_empty() {
            return message("Search", "Find songs, artists, albums and playlists.", &t).into_any_element();
        }
        let r = match &self.results {
            Load::Ready(r) => r.clone(),
            Load::Loading => return message("", "Searching…", &t).into_any_element(),
            Load::Failed(e) => return self.retry(e.clone(), cx),
        };
        if r.tracks.is_empty() && r.albums.is_empty() && r.artists.is_empty() && r.playlists.is_empty() {
            return message("No Results", format!("Nothing matched “{}”.", self.query), &t).into_any_element();
        }
        let mut body = Vec::new();
        if !r.artists.is_empty() {
            let items = r.artists.iter().map(|a| self.artist_card("s", a, px(136.), cx).into_any_element()).collect();
            body.push(self.shelf("s-artists", "Artists", items).into_any_element());
        }
        if !r.tracks.is_empty() {
            let two = self.content_width(window) > 640.;
            let w = (self.content_width(window) - PAD * 2. - 16.) / if two { 2. } else { 1. };
            let rows: Vec<_> = r.tracks.iter().enumerate()
                .map(|(i, tr)| div().w(px(w.floor() - 1.)).child(self.small_row(format!("s-{i}").into(), tr, Source::Search, i, cx)))
                .collect();
            body.push(div().mb(px(30.)).child(section_title("Songs"))
                .child(div().px(px(PAD)).flex().flex_wrap().gap_x(px(16.)).children(rows)).into_any_element());
        }
        if !r.albums.is_empty() {
            let items = r.albums.iter().map(|a| self.album_card("s", a, px(160.), false, cx).into_any_element()).collect();
            body.push(self.shelf("s-albums", "Albums", items).into_any_element());
        }
        if !r.playlists.is_empty() {
            let items = r.playlists.iter().map(|p| self.playlist_card("s", p, px(160.), cx).into_any_element()).collect();
            body.push(self.shelf("s-lists", "Playlists", items).into_any_element());
        }
        self.scroll_page(Route::Search, &format!("Results for “{}”", self.query.clone()), body)
    }

    fn render_albums(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.albums.is_empty() {
            return match &self.albums_error {
                Some(e) => self.retry(e.clone(), cx),
                None if self.albums_loading => message("", "Loading…", &self.theme).into_any_element(),
                None => message("No Albums", "Albums you save appear here.", &self.theme).into_any_element(),
            };
        }
        let (cols, w) = self.grid(window);
        let rows = self.albums.len().div_ceil(cols);
        let list = uniform_list("albums", rows + 1, cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            if range.end + 4 > rows {
                this.load_albums(cx);
            }
            range.map(|r| {
                let items: Vec<Album> = this.albums.iter().skip(r * cols).take(cols).cloned().collect();
                grid_row(w, items.iter().map(|a| this.album_card("lib", a, px(w), false, cx)))
            }).collect::<Vec<_>>()
        }))
        .track_scroll(self.grid_scroll.clone())
        .size_full();
        titled("Albums", list)
    }

    fn render_artists(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let n = match &self.artists {
            Some(Load::Ready(a)) if a.is_empty() => {
                return message("No Artists", "Artists you follow appear here.", &self.theme).into_any_element();
            }
            Some(Load::Ready(a)) => a.len(),
            Some(Load::Failed(e)) => return self.retry(e.clone(), cx),
            _ => return message("", "Loading…", &self.theme).into_any_element(),
        };
        let (cols, w) = self.grid(window);
        let list = uniform_list("artists", n.div_ceil(cols) + 1, cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            range.map(|r| {
                let items: Vec<Artist> = match &this.artists {
                    Some(Load::Ready(a)) => a.iter().skip(r * cols).take(cols).cloned().collect(),
                    _ => vec![],
                };
                grid_row(w, items.iter().map(|a| this.artist_card("lib", a, px(w), cx)))
            }).collect::<Vec<_>>()
        }))
        .track_scroll(self.artists_scroll.clone())
        .size_full();
        titled("Artists", list)
    }

    fn retry(&self, error: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        message("Something Went Wrong", error, &t)
            .child(
                div().id("retry").mt(px(10.)).px(px(18.)).py(px(7.)).rounded(px(8.)).bg(t.field).text_color(t.accent)
                    .cursor_pointer().hover(move |s| s.bg(t.selected)).child("Try Again")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if matches!(this.home, Load::Failed(_)) {
                            this.home = Load::Loading;
                        }
                        this.refresh(cx)
                    })),
            )
            .into_any_element()
    }

    fn render_detail(&mut self, route: Route, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.details.get(&route) {
            None | Some(Load::Loading) => message("", "Loading…", &self.theme).into_any_element(),
            Some(Load::Failed(e)) => {
                let e = e.clone();
                self.retry(e, cx)
            }
            Some(Load::Ready(Detail::Artist(a))) => {
                let a = a.clone();
                self.render_artist(route, a, window, cx)
            }
            Some(Load::Ready(Detail::Tracks(p))) => {
                let state = p.list.clone();
                list(state, cx.processor(move |this, ix, window, cx| {
                    let width = this.content_width(window);
                    this.page_item(&route, ix, width, cx)
                })).size_full().into_any_element()
            }
        }
    }

    /// Item 0 is the header, the last is the footer, songs lie between.
    fn page_item(&mut self, route: &Route, ix: usize, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let Some(Load::Ready(Detail::Tracks(p))) = self.details.get(route) else {
            return div().into_any_element();
        };
        let n = p.tracks.len();
        if ix + 20 > n && p.next.is_some() && !p.loading && n > 0 {
            let route = route.clone();
            // Not during layout: loading splices the list being laid out.
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                this.update(cx, |this, cx| this.load_tracks(route, cx)).ok();
            });
        }
        if ix == 0 {
            return self.page_header(route, width, cx);
        }
        let Some(Load::Ready(Detail::Tracks(p))) = self.details.get(route) else {
            return div().into_any_element();
        };
        match p.tracks.get(ix - 1).cloned() {
            Some(track) => {
                let numbered = matches!(p.header, Header::Album(_));
                // Discs get a heading when there's more than one.
                let multi = numbered && p.tracks.last().is_some_and(|t| t.disc > 1);
                let starts = multi && (ix == 1 || p.tracks[ix - 2].disc != track.disc);
                let row = self.track_row(route, ix - 1, &track, numbered, cx);
                div()
                    .when(starts, |el| {
                        el.child(div().px(px(PAD + 8.)).pt(px(14.)).pb(px(6.)).font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.dim).child(format!("Disc {}", track.disc)))
                    })
                    .child(row)
                    .into_any_element()
            }
            None => self.page_footer(route),
        }
    }

    fn page_header(&self, route: &Route, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(Load::Ready(Detail::Tracks(p))) = self.details.get(route) else {
            return div().into_any_element();
        };
        let (title, subtitle, meta, art, about, uri) = match &p.header {
            Header::Songs => {
                return div()
                    .child(page_title("Songs"))
                    .child(div().px(px(PAD)).pb(px(18.)).child(self.play_buttons(route, None, false, cx)))
                    .into_any_element();
            }
            Header::Album(a) => (
                a.title.clone(),
                self.artist_links("header", &a.artists, cx),
                match a.kind.as_ref() {
                    "single" => format!("Single · {}", a.year()),
                    "compilation" => format!("Compilation · {}", a.year()),
                    _ => format!("Album · {}", a.year()),
                },
                a.art.clone(), SharedString::default(), a.uri.clone(),
            ),
            Header::Playlist(p) => (
                p.title.clone(), div().child(p.owner.clone()), "Playlist".to_string(), p.art.clone(), p.description.clone(), p.uri.clone(),
            ),
        };
        let large = art.as_ref().map(|u| self.large(u));
        let backdrop = self.tint(art.as_ref(), cx);
        div()
            .relative()
            .w(px(width))
            .h(px(HEADER))
            .overflow_hidden()
            .px(px(PAD))
            .flex()
            .items_center()
            .gap(px(28.))
            // A soft wash of the artwork behind the header.
            .when_some(backdrop, |el, a| {
                el.child(
                    div().absolute().inset_0().overflow_hidden().opacity(if t.dark { 0.35 } else { 0.25 })
                        .child(img(a.blur).w(px(width)).h(px(HEADER)).object_fit(ObjectFit::Fill)),
                )
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180., linear_color_stop(t.bg.opacity(0.0), 0.), linear_color_stop(t.bg, 1.),
                )))
            })
            .child(
                div().relative().rounded(px(12.)).shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., 0.3), offset: point(px(0.), px(10.)), blur_radius: px(28.), spread_radius: px(-4.),
                }]).child(self.cover(large.as_ref(), px(236.), px(12.), cx)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(px(28.)).line_height(px(34.)).font_weight(FontWeight::BOLD).line_clamp(2).child(title))
                    .child(div().mt(px(2.)).text_size(px(20.)).line_height(px(26.)).text_color(t.accent).child(subtitle))
                    .child(div().mt(px(4.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.dim).child(meta))
                    .when(!about.is_empty(), |el| el.child(div().mt(px(8.)).text_color(t.dim).line_clamp(2).child(about)))
                    .child(div().mt(px(18.)).child(self.play_buttons(route, Some(uri), false, cx))),
            )
            .into_any_element()
    }

    fn play_buttons(&self, route: &Route, uri: Option<SharedString>, on_art: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (fill, ink) = if on_art { (hsla(0., 0., 1., 0.94), hsla(0., 0., 0.1, 1.)) } else { (t.accent, white()) };
        let button = |name: &'static str, label: &'static str, shuffle: bool, cx: &mut Context<Self>| {
            let route = route.clone();
            div()
                .id(label)
                .w(px(118.))
                .h(px(34.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .bg(fill)
                .text_color(ink)
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.opacity(0.88))
                .active(|s| s.opacity(0.7))
                .child(icon(name, 14., ink))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.play_page(&route, shuffle, cx)))
        };
        let saved = uri.as_ref().zip(self.player.as_ref()).is_some_and(|(u, p)| p.read(cx).saved(u));
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(button("play", "Play", false, cx))
            .child(button("shuffle", "Shuffle", true, cx))
            .when_some(uri, |el, uri| {
                let name = if saved { "check" } else { "plus" };
                el.child(icon_button("save", name, 17., if on_art { white() } else { t.accent }, &t)
                    .bg(if on_art { hsla(0., 0., 1., 0.22) } else { t.field }).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(p) = this.player.clone() {
                        p.update(cx, |p, cx| p.toggle_saved(uri.clone(), cx));
                    }
                })))
            })
    }

    fn track_row(&self, route: &Route, ix: usize, track: &Track, numbered: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (current, playing, ms) = self.now(track, cx);
        let source = Source::Page(route.clone());
        let id = SharedString::from(format!("row-{ix}"));
        let (play, menu) = (source.clone(), source.clone());
        let album = Route::Album(track.album_id.clone());
        let has_album = !numbered && !track.album_id.is_empty();
        let lead = div()
            .id(SharedString::from(format!("{id}-lead")))
            .relative()
            .flex_none()
            .w(px(if numbered { 28. } else { 40. }))
            .h(px(40.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if current {
                    if let Some(p) = this.player.clone() {
                        p.update(cx, |p, cx| p.toggle(cx));
                    }
                } else {
                    this.play(&play, ix, cx);
                }
            }));
        let hover_icon = if current && playing { "pause" } else { "play" };
        let lead = if numbered {
            lead.child(
                div().absolute().inset_0().flex().items_center().justify_center().text_color(t.dim)
                    .group_hover(id.clone(), |s| s.invisible())
                    .map(|el| if current { el.child(equalizer(ms, playing, t.accent)) } else { el.child(format!("{}", track.number)) }),
            )
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().invisible()
                    .group_hover(id.clone(), |s| s.visible()).child(icon(hover_icon, 13., t.accent)),
            )
        } else {
            lead.child(self.cover(track.art.as_ref(), px(40.), px(5.), cx)).child(
                div().absolute().inset_0().rounded(px(5.)).bg(hsla(0., 0., 0., 0.42)).flex().items_center().justify_center()
                    .when(!current, |el| el.invisible().group_hover(id.clone(), |s| s.visible()))
                    .map(|el| if current { el.child(equalizer(ms, playing, white())) } else { el.child(icon("play", 15., white())) }),
            )
        };
        div()
            .px(px(PAD - 8.))
            .child(
                div()
                    .id(id.clone())
                    .group(id.clone())
                    .h(px(if numbered { 46. } else { 54. }))
                    .px(px(8.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(t.line.opacity(0.06))
                    .bg(t.hover.opacity(self.hover(&id).max(f32::from(current))))
                    .on_hover(self.on_hover(&id, cx))
                    .when(!track.playable, |el| el.opacity(0.4))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.click_count() == 2 {
                            this.play(&source, ix, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Right, self.open_track_menu(track.clone(), menu.clone(), ix, cx))
                    .child(lead)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div().flex().items_center().gap(px(5.))
                                    .child(div().min_w_0().truncate().when(current, |el| el.text_color(t.accent)).child(track.title.clone()))
                                    .when(track.explicit, |el| el.child(explicit_badge(&t))),
                            )
                            .when(!numbered || track.artists.len() > 1, |el| {
                                el.child(div().text_size(px(12.)).line_height(px(16.)).text_color(t.dim).child(self.artist_links(id.clone(), &track.artists, cx)))
                            }),
                    )
                    .when(has_album, |el| {
                        el.child(
                            div().id(SharedString::from(format!("{id}-album"))).w(relative(0.32)).min_w_0().truncate().text_color(t.dim)
                                .cursor_pointer().hover(|s| s.underline()).child(track.album.clone())
                                .on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.go(album.clone(), cx) })),
                        )
                    })
                    .child(
                        icon_button(SharedString::from(format!("{id}-more")), "more", 15., t.accent, &t)
                            .invisible()
                            .group_hover(id, |s| s.visible())
                            .on_mouse_down(MouseButton::Left, self.open_track_menu(track.clone(), menu, ix, cx)),
                    )
                    .child(div().w(px(44.)).text_right().text_color(t.dim).child(fmt_time(track.duration_ms))),
            )
            .into_any_element()
    }

    fn page_footer(&self, route: &Route) -> AnyElement {
        let t = self.theme;
        let Some(Load::Ready(Detail::Tracks(p))) = self.details.get(route) else {
            return div().into_any_element();
        };
        let n = p.total.max(p.tracks.len());
        let songs = format!("{n} song{}", if n == 1 { "" } else { "s" });
        let complete = p.next.is_none();
        let length = fmt_total(p.tracks.iter().map(|t| t.duration_ms).sum());
        let mut lines: Vec<String> = Vec::new();
        if let Some(e) = &p.error {
            lines.push(e.to_string());
        } else if !complete || p.loading {
            lines.push("Loading…".into());
        } else if p.tracks.is_empty() {
            lines.push("No songs here yet.".into());
        } else {
            if let Header::Album(a) = &p.header {
                lines.push(fmt_date(&a.released));
            }
            lines.push(format!("{songs}, {length}"));
        }
        div().px(px(PAD)).pt(px(18.)).pb(px(BOTTOM)).text_size(px(12.)).text_color(t.dim)
            .children(lines.into_iter().map(|l| div().child(l))).into_any_element()
    }

    fn render_artist(&mut self, route: Route, d: ArtistDetail, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let handle = self.scrolls.entry(route.clone()).or_default().clone();
        let backdrop = self.tint(d.artist.art.as_ref(), cx);
        let genres = d.artist.genres.iter().take(3).map(|g| g.to_string()).collect::<Vec<_>>().join(" · ");
        let hero = div()
            .relative()
            .h(px(290.))
            .mx(px(20.))
            .mb(px(26.))
            .rounded(px(18.))
            .overflow_hidden()
            .bg(t.placeholder)
            .when_some(backdrop, |el, a| el.child(img(a.blur).absolute().inset_0().size_full().rounded(px(18.)).object_fit(ObjectFit::Fill)))
            .child(div().absolute().inset_0().rounded(px(18.)).bg(hsla(0., 0., 0., 0.28)))
            .child(
                div().absolute().inset_0().p(px(34.)).flex().items_center().gap(px(30.)).text_color(white())
                    .child(
                        div().rounded_full().shadow(vec![BoxShadow {
                            color: hsla(0., 0., 0., 0.4), offset: point(px(0.), px(10.)), blur_radius: px(30.), spread_radius: px(0.),
                        }]).child(self.cover(d.artist.art.as_ref(), px(208.), px(104.), cx)),
                    )
                    .child(
                        div().flex_1().min_w_0()
                            .child(div().text_size(px(42.)).line_height(px(48.)).font_weight(FontWeight::BOLD).line_clamp(2).child(d.artist.name.clone()))
                            .when(!genres.is_empty(), |el| el.child(div().mt(px(4.)).text_color(hsla(0., 0., 1., 0.75)).child(genres)))
                            .child(div().mt(px(18.)).child(self.play_buttons(&route, Some(d.artist.uri.clone()), true, cx))),
                    ),
            );
        let mut page = div()
            .id(SharedString::from(format!("page-{route:?}")))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&handle)
            .child(hero);
        if !d.top.is_empty() {
            let source = Source::ArtistTop(d.artist.id.clone());
            page = page.child(self.song_shelf("artist-top", "Top Songs", &d.top, source, cx));
        }
        let (cols, w) = self.grid(window);
        for (title, prefix, albums) in [("Albums", "ar-al", &d.albums), ("Singles & EPs", "ar-si", &d.singles)] {
            if albums.is_empty() {
                continue;
            }
            page = page.child(
                div().mb(px(24.)).child(section_title(title)).children(
                    albums.chunks(cols).map(|c| grid_row(w, c.iter().map(|a| self.album_card(prefix, a, px(w), true, cx)))).collect::<Vec<_>>(),
                ),
            );
        }
        page.child(div().h(px(BOTTOM))).into_any_element()
    }
}

fn page_title(title: &str) -> Div {
    div().px(px(PAD)).pb(px(18.)).text_size(px(30.)).line_height(px(38.)).font_weight(FontWeight::BOLD).truncate().child(title.to_string())
}

fn grid_row(w: f32, cards: impl Iterator<Item = Stateful<Div>>) -> Div {
    div().h(px(w + 66.)).px(px(PAD)).flex().gap(px(GAP)).children(cards)
}

fn titled(title: &str, list: impl IntoElement) -> AnyElement {
    div().size_full().flex().flex_col().child(div().flex_none().child(page_title(title)))
        .child(div().flex_1().min_h_0().child(list)).into_any_element()
}
