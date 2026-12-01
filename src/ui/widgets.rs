use super::*;

pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

/// A round, hover-highlighted icon button.
pub fn icon_button(id: impl Into<ElementId>, name: &'static str, size: f32, color: Hsla, t: &Theme) -> Stateful<Div> {
    let hover = t.hover;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size + 14.))
        .rounded_full()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(|s| s.opacity(0.6))
        .child(icon(name, size, color))
}

pub fn explicit_badge(t: &Theme) -> Div {
    div()
        .flex_none()
        .px(px(3.))
        .rounded(px(3.))
        .bg(t.faint)
        .text_color(t.bg)
        .text_size(px(8.5))
        .line_height(px(12.))
        .font_weight(FontWeight::BOLD)
        .child("E")
}

/// Four bars moving out of phase, driven by the playback clock.
pub fn equalizer(ms: u64, playing: bool, color: Hsla) -> Div {
    let s = ms as f32 / 1000.;
    div().flex().items_end().gap(px(1.5)).h(px(12.)).children([7.3f32, 5.1, 8.9, 6.2].into_iter().enumerate().map(
        move |(i, f)| {
            let h = if playing { 3. + 9. * ((s * f + i as f32 * 1.7).sin() * 0.5 + 0.5) } else { 3. };
            div().w(px(2.5)).h(px(h)).rounded(px(1.)).bg(color)
        },
    ))
}

impl Workspace {
    pub(super) fn large(&self, url: &SharedString) -> SharedString {
        if self.settings.high_res_art { crate::art::large(url) } else { url.clone() }
    }

    /// Hover as a spring: 0 at rest, 1 under the pointer.
    pub(super) fn hover(&self, id: &SharedString) -> f32 {
        let on = self.hovered.as_ref() == Some(id);
        let v = self.anim.enter(format!("hv-{id}"), 0., f32::from(on), 20.);
        if v < 0.004 { 0. } else { v }
    }

    pub(super) fn on_hover(&self, id: &SharedString, cx: &mut Context<Self>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let id = id.clone();
        cx.listener(move |this, over: &bool, _, cx| {
            if *over {
                this.hovered = Some(id.clone());
            } else if this.hovered.as_ref() == Some(&id) {
                this.hovered = None;
            }
            cx.notify();
        })
    }

    pub(super) fn cover(&self, url: Option<&SharedString>, size: Pixels, radius: Pixels, cx: &mut Context<Self>) -> Div {
        self.cover_zoomed(url, size, radius, 0., cx)
    }

    fn cover_zoomed(&self, url: Option<&SharedString>, size: Pixels, radius: Pixels, zoom: f32, cx: &mut Context<Self>) -> Div {
        let art = url.and_then(|u| self.art.update(cx, |a, cx| a.get(u, cx)));
        div()
            .relative()
            .flex_none()
            .size(size)
            .rounded(radius)
            .overflow_hidden()
            .bg(self.theme.placeholder)
            .map(|el| match art {
                Some(a) => {
                    // Sharpens out of its own blur as it loads.
                    let s = url.map_or(1., |u| self.anim.enter(format!("art-{u}"), 0., 1., 11.));
                    let z = size * (0.06 * zoom);
                    el.when(s < 1., |el| el.child(img(a.blur).absolute().inset_0().size_full().rounded(radius)))
                        .child(
                            img(a.image).absolute().left(-z / 2.).top(-z / 2.).size(size + z).rounded(radius + z / 2.)
                                .opacity(s).object_fit(ObjectFit::Cover),
                        )
                }
                None => el
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("note", f32::from(size) * 0.3, self.theme.faint)),
            })
    }

    pub(super) fn tint(&self, url: Option<&SharedString>, cx: &mut Context<Self>) -> Option<crate::art::Art> {
        url.and_then(|u| self.art.update(cx, |a, cx| a.get(u, cx)))
    }

    pub(super) fn slider(
        &self,
        key: &'static str,
        kind: Slider,
        value: f32,
        fill: Hsla,
        rail: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let dragging = self.drag.as_ref().filter(|d| d.0 == key);
        let value = dragging.map_or(value, |d| d.2).clamp(0., 1.);
        let height = 4. + 3.5 * self.anim.to(format!("sl-{key}"), f32::from(dragging.is_some()));
        let store = self.slider_bounds.clone();
        div()
            .id(key)
            .relative()
            .flex()
            .items_center()
            .h(px(14.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.drag = Some((key, kind, 0.));
                    this.drag_to(ev.position, cx);
                }),
            )
            .child(
                canvas(move |b, _, _| { store.borrow_mut().insert(key, b); }, |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div().w_full().h(px(height)).rounded_full().bg(rail).overflow_hidden().child(
                    div().h_full().w(relative(value)).rounded_full().bg(fill),
                ),
            )
    }

    /// A clickable, comma-separated artist list.
    pub(super) fn artist_links(&self, id: impl Into<SharedString>, artists: &[ArtistRef], cx: &mut Context<Self>) -> Div {
        let id = id.into();
        let n = artists.len();
        div().flex().min_w_0().overflow_hidden().children(artists.iter().enumerate().map(|(i, a)| {
            let route = Route::Artist(a.id.clone());
            let label: SharedString = if i + 1 < n { format!("{}, ", a.name).into() } else { a.name.clone() };
            div()
                .id(SharedString::from(format!("{id}-artist-{i}")))
                .flex_none()
                .when(i + 1 == n, |el| el.flex_shrink().min_w_0().truncate())
                .cursor_pointer()
                .hover(|s| s.underline())
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !route_id_empty(&route) {
                        this.go(route.clone(), cx)
                    }
                }))
        }))
    }

    /// Artwork card with title and subtitle, used in shelves and grids.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn card(
        &self,
        id: SharedString,
        title: SharedString,
        subtitle: SharedString,
        art: Option<&SharedString>,
        width: Pixels,
        round: bool,
        route: Route,
        uri: SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let radius = if round { width / 2. } else { px(9.) };
        let over = self.hover(&id);
        div()
            .id(id.clone())
            .flex_none()
            .w(width)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.go(route.clone(), cx)))
            .on_hover(self.on_hover(&id, cx))
            .child(
                self.cover_zoomed(art, width, radius, over, cx).when(over > 0., |el| el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .opacity(over)
                        .bg(hsla(0., 0., 0., 0.28))
                        .child(
                            div()
                                .id(SharedString::from(format!("{id}-play")))
                                .absolute()
                                .when(round, |el| el.left(width / 2. - px(19.)).bottom(width / 2. - px(19.)))
                                .when(!round, |el| el.left(px(9.)).bottom(px(9.)))
                                .size(px(38.))
                                .rounded_full()
                                .bg(hsla(0., 0., 1., 0.92))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(white()))
                                .child(icon("play", 17., hsla(0., 0., 0.1, 1.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.play_uri(uri.clone(), cx);
                                })),
                        ),
                )),
            )
            .child(
                div()
                    .mt(px(8.))
                    .when(round, |el| el.text_center())
                    .child(div().truncate().child(title))
                    .child(div().truncate().text_color(t.dim).child(subtitle)),
            )
    }

    pub(super) fn album_card(&self, prefix: &str, a: &Album, width: Pixels, show_year: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let sub = if show_year { a.year() } else { a.artist_line() };
        self.card(
            format!("{prefix}-{}", a.id).into(), a.title.clone(), sub, a.art.as_ref(), width, false,
            Route::Album(a.id.clone()), a.uri.clone(), cx,
        )
    }

    pub(super) fn artist_card(&self, prefix: &str, a: &Artist, width: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        self.card(
            format!("{prefix}-{}", a.id).into(), a.name.clone(), "Artist".into(), a.art.as_ref(), width, true,
            Route::Artist(a.id.clone()), a.uri.clone(), cx,
        )
    }

    pub(super) fn playlist_card(&self, prefix: &str, p: &Playlist, width: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        self.card(
            format!("{prefix}-{}", p.id).into(), p.title.clone(), p.owner.clone(), p.art.as_ref(), width, false,
            Route::Playlist(p.id.clone()), p.uri.clone(), cx,
        )
    }

    /// A titled, horizontally scrolling row.
    pub(super) fn shelf(&self, id: &'static str, title: &str, items: Vec<AnyElement>) -> Div {
        div()
            .mb(px(30.))
            .child(section_title(title))
            .child({
                let mut row = div().id(id).flex().gap(px(20.)).px(px(32.)).pb(px(4.)).overflow_x_scroll().children(items);
                // Otherwise vertical wheel movement would scroll the shelf sideways.
                row.style().restrict_scroll_to_axis = Some(true);
                row
            })
    }

    /// Compact row: art, title, artist. Used in shelves, search and the queue.
    pub(super) fn small_row(&self, id: SharedString, track: &Track, source: Source, ix: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let (current, playing, ms) = self.now(track, cx);
        let group = id.clone();
        let (menu_track, menu_source) = (track.clone(), source.clone());
        let play_source = source.clone();
        div()
            .id(id.clone())
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(11.))
            .h(px(54.))
            .px(px(6.))
            .rounded(px(8.))
            .bg(t.hover.opacity(self.hover(&id)))
            .on_hover(self.on_hover(&id, cx))
            .when(!track.playable, |el| el.opacity(0.4))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if ev.click_count() == 2 {
                    this.play(&source, ix, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, self.open_track_menu(menu_track.clone(), menu_source.clone(), ix, cx))
            .child(
                self.cover(track.art.as_ref(), px(42.), px(5.), cx).child(
                    div()
                        .id(SharedString::from(format!("{id}-play")))
                        .absolute()
                        .inset_0()
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(hsla(0., 0., 0., 0.42))
                        .cursor_pointer()
                        .when(!current, |el| el.invisible().group_hover(group.clone(), |s| s.visible()))
                        .map(|el| {
                            if current {
                                el.child(equalizer(ms, playing, white()))
                            } else {
                                el.child(icon("play", 16., white()))
                            }
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if current {
                                if let Some(p) = this.player.clone() {
                                    p.update(cx, |p, cx| p.toggle(cx));
                                }
                            } else {
                                this.play(&play_source, ix, cx);
                            }
                        })),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(div().min_w_0().truncate().child(track.title.clone()))
                            .when(track.explicit, |el| el.child(explicit_badge(&t))),
                    )
                    .child(div().text_size(px(12.)).text_color(t.dim).child(self.artist_links(id.clone(), &track.artists, cx))),
            )
            .child(
                icon_button(SharedString::from(format!("{id}-more")), "more", 14., t.accent, &t)
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .on_mouse_down(MouseButton::Left, self.open_track_menu(menu_track, menu_source, ix, cx)),
            )
    }

    /// (is this the current song, is it playing, position)
    pub(super) fn now(&self, track: &Track, cx: &App) -> (bool, bool, u64) {
        match self.player.as_ref().map(|p| p.read(cx)) {
            Some(p) if p.is_current(track) => (true, p.state.playing, p.progress()),
            _ => (false, false, 0),
        }
    }

    pub(super) fn open_track_menu(
        &self,
        track: Track,
        source: Source,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            if let Some(p) = &this.player {
                p.update(cx, |p, cx| p.check_saved(track.uri.clone(), cx));
            }
            this.popup = Some(Popup::Track {
                track: track.clone(),
                at: ev.position,
                playlists: false,
                remote_list: source.clone(),
                ix,
            });
            cx.notify();
        })
    }
}

pub fn section_title(title: &str) -> Div {
    div()
        .px(px(32.))
        .mb(px(10.))
        .text_size(px(18.))
        .line_height(px(24.))
        .font_weight(FontWeight::BOLD)
        .child(title.to_string())
}

pub fn message(title: impl Into<SharedString>, body: impl Into<SharedString>, t: &Theme) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p(px(40.))
        .text_center()
        .child(div().text_size(px(20.)).line_height(px(26.)).font_weight(FontWeight::BOLD).child(title.into()))
        .child(div().max_w(px(420.)).text_color(t.dim).child(body.into()))
}

fn route_id_empty(r: &Route) -> bool {
    matches!(r, Route::Artist(id) | Route::Album(id) | Route::Playlist(id) if id.is_empty())
}
