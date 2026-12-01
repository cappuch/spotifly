use super::{widgets::*, *};

impl Workspace {
    /// The floating capsule at the bottom of the content area.
    pub(super) fn render_player_bar(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let Some(player) = self.player.clone() else { return div().into_any_element() };
        let p = player.read(cx);
        let track = p.state.track.clone();
        let (progress, duration, volume) = (p.progress(), p.duration(), p.volume());
        let fraction = if duration > 0 { progress as f32 / duration as f32 } else { 0. };
        let panel = self.panel;
        let live = self.settings.bar_visual && self.spectrum.energy > 0.002;
        let tint = self.now_tint(cx);
        let ribbon = live.then(|| {
            self.visual_shown.set(true);
            div().absolute().left(px(190.)).right(px(230.)).bottom(px(1.)).h(px(40.)).child(visual::ribbon(self.spectrum.clone(), visual::palette(tint)[0]))
        });
        div()
            .absolute()
            .bottom(px(18.))
            .left_0()
            .right_0()
            .px(px(24.))
            .flex()
            .justify_center()
            .child(
                div()
                    .id("player")
                    .occlude()
                    .w_full()
                    .max_w(px(860.))
                    .h(px(62.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .relative()
                    .rounded_full()
                    .overflow_hidden()
                    .child(visual::frost(34. * self.settings.blur, px(31.)))
                    .child(div().absolute().inset_0().rounded_full().bg(t.glass))
                    .children(ribbon)
                    .border_1()
                    .border_color(t.edge)
                    .shadow(vec![BoxShadow {
                        color: hsla(0., 0., 0., if t.dark { 0.5 } else { 0.16 }),
                        offset: point(px(0.), px(8.)),
                        blur_radius: px(30.),
                        spread_radius: px(0.),
                    }])
                    .child(self.transport(1., t.text, t.accent, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("bar-art")
                                    .cursor_pointer()
                                    .child(self.cover(track.as_ref().and_then(|t| t.art.as_ref()), px(42.), px(7.), cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.full = true;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div().flex_1().min_w_0().map(|el| match &track {
                                    None => el.text_color(t.dim).child("Not Playing"),
                                    Some(track) => {
                                        let album = Route::Album(track.album_id.clone());
                                        let menu = self.open_track_menu(track.clone(), Source::Queue, usize::MAX, cx);
                                        el.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .on_mouse_down(MouseButton::Right, menu)
                                                .child(
                                                    div().id("bar-title").min_w_0().truncate().line_height(px(16.)).font_weight(FontWeight::MEDIUM)
                                                        .cursor_pointer().child(track.title.clone())
                                                        .on_click(cx.listener(move |this, _, _, cx| this.go(album.clone(), cx))),
                                                )
                                                .when(track.explicit, |el| el.child(explicit_badge(&t)))
                                                .child(div().flex_1())
                                                .child(div().flex_none().text_size(px(10.5)).text_color(t.dim).child(format!(
                                                    "{} / {}", fmt_time(progress), fmt_time(duration)
                                                ))),
                                        )
                                        .child(
                                            div().text_size(px(11.5)).line_height(px(15.)).text_color(t.dim)
                                                .child(self.artist_links("bar", &track.artists, cx)),
                                        )
                                        .child(self.slider("bar-seek", Slider::Seek, fraction, t.dim, t.field, cx))
                                    }
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .when_some(track.as_ref(), |el, track| {
                                let saved = player.read(cx).saved(&track.uri);
                                el.child(
                                    icon_button("bar-love", if saved { "heart-fill" } else { "heart" }, 16., if saved { t.accent } else { t.dim }, &t)
                                        .on_click(cx.listener(|this, _, _, cx| this.love_current(cx))),
                                )
                            })
                            .child(icon_button("bar-lyrics", "lyrics", 16., if panel == Some(Panel::Lyrics) { t.accent } else { t.dim }, &t)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Lyrics, cx))))
                            .child(icon_button("bar-queue", "queue", 16., if panel == Some(Panel::Queue) { t.accent } else { t.dim }, &t)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Queue, cx))))
                            .child(icon_button("bar-device", "device", 16., t.dim, &t).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(p) = this.player.clone() {
                                        p.update(cx, |p, cx| p.refresh_devices(cx));
                                    }
                                    this.popup = Some(Popup::Devices { at: ev.position });
                                    cx.notify();
                                }),
                            ))
                            .when_some(volume, |el, v| {
                                el.child(
                                    div().flex().items_center().gap(px(6.)).pl(px(6.)).pr(px(8.))
                                        .child(icon("volume", 15., t.dim))
                                        .child(div().w(px(72.)).child(self.slider("bar-vol", Slider::Volume, v as f32 / 100., t.dim, t.field, cx))),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    /// Shuffle, previous, play/pause, next, repeat.
    pub(super) fn transport(&self, scale: f32, ink: Hsla, on: Hsla, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let state = self.player.as_ref().map(|p| p.read(cx).state.clone()).unwrap_or_default();
        let dim = ink.opacity(0.6);
        let play = self.anim.to("play-morph", f32::from(state.playing));
        // Play and pause dissolve into each other.
        let morph = |name: &'static str, k: f32| {
            div().absolute().inset_0().flex().items_center().justify_center().opacity(k)
                .child(icon(name, 24. * scale * (0.7 + 0.3 * k), ink))
        };
        let (shuffle, repeat) = (state.shuffle, state.repeat);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(3. * scale))
            .child(icon_button("t-shuffle", "shuffle", 14. * scale, if shuffle { on } else { dim }, &t)
                .on_click(cx.listener(move |this, _, _, cx| this.send(Command::Shuffle(!shuffle), cx))))
            .child(icon_button("t-prev", "prev", 19. * scale, ink, &t)
                .on_click(cx.listener(|this, _, _, cx| this.send(Command::Previous, cx))))
            .child(icon_button("t-play", "play", 24. * scale, transparent_black(), &t)
                .relative()
                .child(morph("play", 1. - play))
                .child(morph("pause", play))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(p) = this.player.clone() {
                        p.update(cx, |p, cx| p.toggle(cx));
                    }
                })))
            .child(icon_button("t-next", "next", 19. * scale, ink, &t)
                .on_click(cx.listener(|this, _, _, cx| this.send(Command::Next, cx))))
            .child(icon_button("t-repeat", if repeat == Repeat::Track { "repeat1" } else { "repeat" }, 14. * scale,
                if repeat == Repeat::Off { dim } else { on }, &t)
                .on_click(cx.listener(move |this, _, _, cx| this.send(Command::Repeat(repeat.next()), cx))))
    }
}
