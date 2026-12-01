//! The right sidebar, the full-screen player, and lyrics.

use super::{widgets::*, *};
use crate::lyrics::active_line;

pub const WIDTH: f32 = 330.;

impl Workspace {
    pub(super) fn render_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let Some(player) = self.player.clone() else { return div().into_any_element() };
        let track = player.read(cx).state.track.clone();
        let panel = self.panel.unwrap_or(self.panel_last);
        let backdrop = self.tint(track.as_ref().and_then(|t| t.art.as_ref()), cx);
        let queue_selected = self.anim.to("panel-tab", f32::from(panel == Panel::Queue));
        let tab = |label: &'static str, which: Panel, cx: &mut Context<Self>| {
            let on = panel == which;
            div()
                .id(label)
                .flex_1()
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .when(!on, |el| el.text_color(t.dim))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.panel != Some(which) {
                        this.toggle_panel(which, cx)
                    }
                }))
        };
        let body_in = self.anim.since(self.panel_at, 0., 0.25);
        let body = match panel {
            Panel::Queue => self.render_queue(cx),
            _ => self.render_lyrics(false, window, cx),
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .w(px(WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .bg(t.panel)
            .border_l_1()
            .border_color(t.line)
            .overflow_hidden()
            .when_some(backdrop, |el, a| {
                el.child(
                    div().absolute().inset_0().opacity(if t.dark { 0.34 } else { 0.22 })
                        .child(img(a.blur).size_full().object_fit(ObjectFit::Fill)),
                )
            })
            .child(
                div().relative().flex_none().h(px(46.)).px(px(12.)).flex().items_center().justify_end()
                    .child(icon_button("p-full", "expand", 14., t.dim, &t).on_click(cx.listener(|this, _, _, cx| {
                        this.full = true;
                        cx.notify();
                    })))
                    .child(icon_button("p-close", "close", 14., t.dim, &t).on_click(cx.listener(|this, _, _, cx| {
                        this.close_panel(cx);
                    }))),
            )
            .child(match &track {
                None => div().relative().flex_1().child(message("Not Playing", "Choose something to play.", &t)).into_any_element(),
                Some(track) => {
                    let large = track.art.as_ref().map(|u| self.large(u));
                    let saved = player.read(cx).saved(&track.uri);
                    let album = Route::Album(track.album_id.clone());
                    let title_in = self.anim.enter(format!("title-{}", track.id), 0., 1., 12.);
                    // On short windows the artwork gives way to the lyrics.
                    let side = (f32::from(window.viewport_size().height) * 0.34).clamp(120., 282.);
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(
                            div().flex_none().flex().justify_center().child(
                                div().rounded(px(12.)).shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0., 0.35), offset: point(px(0.), px(10.)), blur_radius: px(28.), spread_radius: px(-4.),
                                }]).child(self.panel_cover(large.as_ref(), px(side), cx)),
                            ),
                        )
                        .child(
                            div().relative().flex_none().px(px(24.)).pt(px(16.)).pb(px(12.)).flex().items_center().gap(px(6.)).opacity(0.2 + 0.8 * title_in)
                                .child(
                                    div().flex_1().min_w_0()
                                        .child(
                                            div().flex().items_center().gap(px(6.))
                                                .child(div().min_w_0().truncate().text_size(px(17.)).line_height(px(22.)).font_weight(FontWeight::BOLD).child(track.title.clone()))
                                                .when(track.explicit, |el| el.child(explicit_badge(&t))),
                                        )
                                        .child(div().text_size(px(14.)).line_height(px(20.)).text_color(t.accent).child(self.artist_links("panel", &track.artists, cx)))
                                        .child(
                                            div().id("panel-album").truncate().text_size(px(12.)).text_color(t.dim).cursor_pointer()
                                                .hover(|s| s.underline()).child(track.album.clone())
                                                .on_click(cx.listener(move |this, _, _, cx| this.go(album.clone(), cx))),
                                        ),
                                )
                                .child(icon_button("p-love", if saved { "heart-fill" } else { "heart" }, 18., t.accent, &t)
                                    .on_click(cx.listener(|this, _, _, cx| this.love_current(cx))))
                                .child(icon_button("p-more", "more", 16., t.accent, &t)
                                    .on_mouse_down(MouseButton::Left, self.open_track_menu(track.clone(), Source::Queue, usize::MAX, cx)))
                                .when(title_in < 1., |el| el.child(visual::frost(14. * self.settings.blur * (1. - title_in), px(0.)))),
                        )
                        .child(
                            div().flex_none().mx(px(24.)).mb(px(8.)).p(px(2.)).rounded(px(9.)).bg(t.field)
                                .child(div().relative().flex()
                                    .child(div().absolute().top_0().bottom_0()
                                        .left(relative(0.5 * queue_selected)).w(relative(0.5))
                                        .rounded(px(7.)).bg(t.selected))
                                    .child(tab("Lyrics", Panel::Lyrics, cx))
                                    .child(tab("Up Next", Panel::Queue, cx))),
                        )
                        .child(div().flex_1().min_h_0().pt(px(7. * (1. - body_in))).relative().opacity(body_in).child(body)
                            .when(body_in < 1., |el| el.child(visual::frost(16. * self.settings.blur * (1. - body_in), px(0.)))))
                        .into_any_element()
                }
            })
            .into_any_element()
    }

    /// Why a visualizer is still, with a way to bring it to life.
    fn visual_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::audio::TapState;
        self.engine()?;
        let text = if !self.settings.wants_tap() {
            "Let visualizers react to the music"
        } else {
            match self.audio.state() {
                TapState::NeedsPermission | TapState::Failed(_) => "Visualizers need audio access. See Settings",
                _ => return None,
            }
        };
        Some(
            div().absolute().bottom(px(10.)).left_0().right_0().flex().justify_center().child(
                div().id("visual-enable").px(px(16.)).py(px(9.)).rounded_full().bg(hsla(0., 0., 1., 0.2)).cursor_pointer()
                    .hover(|s| s.bg(hsla(0., 0., 1., 0.3))).child(text)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.settings.wants_tap() {
                            this.settings_tab = settings::Tab::Visuals;
                            this.settings_open = true;
                            cx.notify();
                        } else {
                            this.edit(cx, |s| s.live_visuals = true);
                        }
                    })),
            ).into_any_element(),
        )
    }

    fn panel_cover(&mut self, url: Option<&SharedString>, side: Pixels, cx: &mut Context<Self>) -> Div {
        let next = self.tint(url, cx);
        let changed = match (&self.art_now, &next) {
            (Some(current), Some(next)) => !Arc::ptr_eq(&current.image, &next.image),
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.art_was = std::mem::replace(&mut self.art_now, next);
            self.art_at = Instant::now();
        }
        let blend = self.anim.since(self.art_at, 0., 0.6);
        if blend == 1. {
            self.art_was = None;
        }

        let layer = |art: &crate::art::Art, opacity| {
            div().absolute().inset_0().opacity(opacity)
                .child(img(art.image.clone()).size_full().rounded(px(12.)).object_fit(ObjectFit::Cover))
        };
        div().relative().size(side).rounded(px(12.)).overflow_hidden()
            .child(self.cover(None, side, px(12.), cx))
            .when_some(self.art_was.as_ref(), |el, art| {
                el.child(layer(art, if self.art_now.is_some() { 1. } else { 1. - blend }))
            })
            .when_some(self.art_now.as_ref(), |el, art| el.child(layer(art, blend)))
            // Melts from one cover into the next.
            .when(blend < 1., |el| el.child(visual::frost(34. * self.settings.blur * (blend * std::f32::consts::PI).sin(), px(12.))))
    }

    fn render_queue(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let queue = self.player.as_ref().map(|p| p.read(cx).queue.clone()).unwrap_or_default();
        if queue.is_empty() {
            return message("", "Nothing up next.", &self.theme).into_any_element();
        }
        div()
            .id("queue")
            .size_full()
            .overflow_y_scroll()
            .px(px(16.))
            .children(queue.iter().enumerate().map(|(i, t)| self.small_row(format!("q-{i}").into(), t, Source::Queue, i, cx)))
            .child(div().h(px(20.)))
            .into_any_element()
    }

    fn render_lyrics(&mut self, big: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut t = self.theme;
        if big {
            t.text = white();
            t.dim = hsla(0., 0., 1., 0.6);
        }
        let Some(player) = self.player.clone() else { return div().into_any_element() };
        let p = player.read(cx);
        let (lyrics, ms, id) = (p.lyrics.clone(), p.progress(), p.state.track.as_ref().map(|t| t.id.clone()));
        let handle = if big { self.lyrics_full.clone() } else { self.lyrics_panel.clone() };
        if self.lyrics_track != id {
            self.lyrics_track = id;
            self.lyrics_manual_until = Instant::now();
            self.lyrics_full.set_offset(point(px(0.), px(0.)));
            self.lyrics_panel.set_offset(point(px(0.), px(0.)));
        }
        let (size, lead, gap) = if big { (34., 42., 20.) } else { (21., 27., 13.) };
        let scroller = |id: &'static str| {
            div()
                .id(id)
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&handle)
                .px(px(if big { 10. } else { 24. }))
                .text_size(px(size))
                .line_height(px(lead))
                .font_weight(FontWeight::BOLD)
        };
        match lyrics {
            None => message("", "Loading lyrics…", &t).text_color(t.text).into_any_element(),
            Some(Lyrics::Missing) => message("", "No lyrics found for this song.", &t).into_any_element(),
            Some(Lyrics::Instrumental) => message("Instrumental", "Sit back and listen.", &t).text_color(t.text).into_any_element(),
            Some(Lyrics::Plain(lines)) => scroller(if big { "plain-big" } else { "plain" })
                .text_color(t.text)
                .children(lines.into_iter().map(|l| div().min_h(px(lead)).pb(px(4.)).child(l)))
                .child(div().h(px(60.)))
                .into_any_element(),
            Some(Lyrics::Synced(lines)) => {
                // Lead slightly so a line lights up as it starts, not after.
                let active = active_line(&lines, ms + 180);
                let reading = self.drag.is_some() || Instant::now() < self.lyrics_manual_until;
                let soften = self.settings.lyric_blur && !reading;
                if self.drag.is_none() && Instant::now() >= self.lyrics_manual_until {
                    follow(&handle, active, window);
                }
                scroller(if big { "synced-big" } else { "synced" })
                    .on_scroll_wheel(cx.listener(|this, _, _, _| {
                        // Let the reader look around before snapping back.
                        this.lyrics_manual_until = Instant::now() + Duration::from_secs(4);
                    }))
                    .children(lines.into_iter().enumerate().map(|(i, l)| {
                        let target = match active {
                            Some(a) if a == i => 1.0,
                            Some(a) if i < a => 0.25,
                            _ => 0.4,
                        };
                        let far = active.map_or(i + 1, |a| a.abs_diff(i)) as f32;
                        let key = if big { "lyb" } else { "lyp" };
                        // Lines far from view needn't be animated.
                        let (opacity, haze) = if far > 14. { (target, 0.) } else {
                            let haze = if soften { (far * 0.9).min(4.5) * if big { 1.5 } else { 1. } } else { 0. };
                            (self.anim.enter(format!("{key}-{i}"), target, target, 11.),
                             self.anim.enter(format!("{key}h-{i}"), haze, haze, 9.))
                        };
                        let at = l.at_ms;
                        let text = if l.text.is_empty() { SharedString::from("• • •") } else { l.text };
                        div()
                            .id(("line", i))
                            .relative()
                            .pb(px(gap))
                            .text_color(t.text.opacity(opacity))
                            .cursor_pointer()
                            .hover(|s| s.text_color(t.text.opacity(0.75)))
                            .child(text)
                            .when(haze > 0.3, |el| el.child(visual::frost(haze * self.settings.blur, px(0.))))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.lyrics_manual_until = Instant::now();
                                this.send(Command::Seek(at), cx);
                            }))
                    }))
                    .child(div().h(px(if big { 360. } else { 220. })).flex_none())
                    .into_any_element()
            }
        }
    }

    pub(super) fn render_full(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(player) = self.player.clone() else { return div().into_any_element() };
        let p = player.read(cx);
        let (track, ms, dur, volume) = (p.state.track.clone(), p.progress(), p.duration(), p.volume());
        let backdrop = self.tint(track.as_ref().and_then(|t| t.art.as_ref()), cx);
        let large = track.as_ref().and_then(|t| t.art.as_ref()).map(|u| self.large(u));
        let view = window.viewport_size();
        let side = (f32::from(view.height) * 0.48).min(f32::from(view.width) * 0.33);
        let (ink, dim, rail) = (white(), hsla(0., 0., 1., 0.65), hsla(0., 0., 1., 0.22));
        let mut t = self.theme;
        t.hover = hsla(0., 0., 1., 0.14);
        let mix = self.anim.enter("full-visual", 0., f32::from(self.full_visual), 13.);
        let lyrics = (mix < 0.99).then(|| self.render_lyrics(true, window, cx));
        let tint = self.now_tint(cx);
        let kind = self.settings.visual;
        let full_bleed = kind == crate::settings::Visual::Aurora;
        let make = |this: &Self| {
            this.visual_shown.set(true);
            visual::visualizer(kind, this.spectrum.clone(), tint, this.clock(), this.settings.blur)
        };
        let behind = (mix > 0.01 && full_bleed).then(|| make(self));
        let beside = (mix > 0.01 && !full_bleed).then(|| make(self));
        let notice = (mix > 0.5).then(|| self.visual_notice(cx)).flatten();
        let saved = track.as_ref().is_some_and(|t| player.read(cx).saved(&t.uri));
        div()
            .id("full")
            .occlude()
            .absolute()
            .inset_0()
            .bg(rgb(0x1a1a1c))
            .text_color(ink)
            .when_some(backdrop, |el, a| el.child(img(a.blur).absolute().inset_0().size_full().object_fit(ObjectFit::Fill)))
            .child(div().absolute().inset_0().bg(hsla(0., 0., 0., 0.42 + 0.14 * mix)))
            .when_some(behind, |el, v| el.child(div().absolute().inset_0().opacity(mix).child(v)))
            .child(
                div().absolute().top(px(10.)).right(px(16.)).flex().gap(px(4.))
                    .when(self.full_visual, |el| el.children(crate::settings::Visual::ALL.map(|v| {
                        div().id(v.name()).px(px(11.)).h(px(30.)).flex().items_center().rounded_full().cursor_pointer().text_size(px(12.))
                            .bg(hsla(0., 0., 1., if v == kind { 0.24 } else { 0. })).hover(|s| s.bg(hsla(0., 0., 1., 0.14)))
                            .child(v.name())
                            .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |s| s.visual = v)))
                    })))
                    .child(icon_button("full-visual", if self.full_visual { "lyrics" } else { "wave" }, 18., ink, &t).on_click(cx.listener(|this, _, _, cx| {
                        this.full_visual = !this.full_visual;
                        cx.notify();
                    })))
                    .child(icon_button("full-close", "close", 18., ink, &t).on_click(cx.listener(|this, _, _, cx| {
                        this.full = false;
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .top(px(52.))
                    .px(px(64.))
                    .pb(px(40.))
                    .flex()
                    .gap(px(72.))
                    .child(
                        div().flex_none().h_full().w(px(side)).flex().flex_col().justify_center()
                            .child(
                                div().rounded(px(16.)).shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0., 0.45), offset: point(px(0.), px(18.)), blur_radius: px(50.), spread_radius: px(-6.),
                                }]).child(self.cover(large.as_ref(), px(side), px(16.), cx)),
                            )
                            .when_some(track, |el, track| {
                                el.child(
                                    div().mt(px(26.)).flex().items_center().gap(px(8.))
                                        .child(
                                            div().flex_1().min_w_0()
                                                .child(div().truncate().text_size(px(22.)).line_height(px(28.)).font_weight(FontWeight::BOLD).child(track.title.clone()))
                                                .child(div().text_size(px(17.)).line_height(px(23.)).text_color(dim).child(self.artist_links("full", &track.artists, cx))),
                                        )
                                        .child(icon_button("full-love", if saved { "heart-fill" } else { "heart" }, 20., ink, &t)
                                            .on_click(cx.listener(|this, _, _, cx| this.love_current(cx)))),
                                )
                            })
                            .child(div().mt(px(14.)).child(self.slider("full-seek", Slider::Seek, if dur > 0 { ms as f32 / dur as f32 } else { 0. }, ink, rail, cx)))
                            .child(
                                div().flex().justify_between().text_size(px(11.)).text_color(dim)
                                    .child(fmt_time(ms)).child(format!("-{}", fmt_time(dur.saturating_sub(ms)))),
                            )
                            .child(div().mt(px(12.)).flex().justify_center().child(self.transport(1.35, ink, rgb(0xff8896).into(), cx)))
                            .when_some(volume, |el, v| {
                                el.child(
                                    div().mt(px(16.)).flex().items_center().gap(px(10.))
                                        .child(icon("speaker", 13., dim))
                                        .child(div().flex_1().child(self.slider("full-vol", Slider::Volume, v as f32 / 100., ink, rail, cx)))
                                        .child(icon("volume", 16., dim)),
                                )
                            }),
                    )
                    .child(div().relative().flex_1().min_w_0().h_full()
                        .when_some(lyrics, |el, l| el.child(div().size_full().opacity(1. - mix).child(l))
                            .when(mix > 0.01, |el| el.child(visual::frost(28. * self.settings.blur * mix, px(0.)))))
                        .when_some(beside, |el, v| el.child(div().absolute().inset_0().opacity(mix).child(v)))
                        .children(notice)),
            )
            .into_any_element()
    }
}

/// Eases the scroll position towards the active line, a step per frame.
fn follow(handle: &ScrollHandle, active: Option<usize>, window: &mut Window) {
    let view = handle.bounds();
    if view.size.height <= px(0.) {
        // Not laid out yet.
        window.request_animation_frame();
        return;
    }
    let Some(line) = handle.bounds_for_item(active.unwrap_or(0)) else { return };
    let offset = handle.offset();
    let target = (view.top() + view.size.height * 0.28 - line.top()).min(px(0.)).max(-handle.max_offset().height);
    let delta = target - offset.y;
    if delta.abs() < px(0.5) {
        return;
    }
    handle.set_offset(point(offset.x, offset.y + delta * 0.12));
    window.request_animation_frame();
}
