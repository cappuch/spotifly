//! The settings sheet.

use super::{visual::*, widgets::*, *};
use crate::{audio::{self, TapState}, dsp, settings::{Settings, Visual}};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Equalizer,
    Quality,
    Visuals,
    Look,
}

impl Workspace {
    pub(super) fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        let before = self.settings.clone();
        f(&mut self.settings);
        if before == self.settings {
            return;
        }
        self.anim.enabled.set(self.settings.animations);
        self.apply_audio(cx);
        if before.output != self.settings.output || before.cache_mb != self.settings.cache_mb {
            // These are start-up options of the player.
            self.apply_engine_options();
            if let Some(e) = self.engine() {
                cx.background_executor().spawn(async move { e.start() }).detach();
            }
        }
        // Dragging a slider changes settings many times a second; write once.
        self.save_seq += 1;
        let seq = self.save_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            this.read_with(cx, |this, _| {
                if this.save_seq == seq {
                    this.settings.save();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn apply_engine_options(&self) {
        if let Some(e) = self.engine() {
            e.set_options(self.settings.output.clone(), self.settings.cache_mb);
        }
    }

    /// Tells the audio thread what's wanted now.
    pub(super) fn apply_audio(&self, cx: &App) {
        let engine = self.engine();
        self.audio.set(audio::Want {
            tap: engine.is_some() && self.settings.wants_tap(),
            pid: engine.as_ref().and_then(|e| e.pid()),
            playing: engine.as_ref().is_some_and(|e| e.active()) && self.player.as_ref().is_some_and(|p| p.read(cx).state.playing),
            output: self.settings.output.clone(),
            match_rate: self.settings.match_rate,
            eq: self.settings.eq,
        });
    }

    pub(super) fn render_settings(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let shown = self.anim.enter("settings", 0., self.settings_open as u8 as f32, 20.);
        if shown < 0.004 {
            return None;
        }
        let tab = self.settings_tab;
        let content = match tab {
            Tab::Equalizer => self.eq_tab(cx),
            Tab::Quality => self.quality_tab(cx),
            Tab::Visuals => self.visuals_tab(cx),
            Tab::Look => self.look_tab(cx),
        };
        let swap = self.anim.since(self.settings_swap, 0., 0.3);
        let tabs = [(Tab::Equalizer, "Equalizer", "eq"), (Tab::Quality, "Playback & Quality", "speaker"), (Tab::Visuals, "Visualizers", "wave"), (Tab::Look, "Appearance", "sparkle")];
        let blur = self.settings.blur;
        Some(
            deferred(
                div()
                    .id("settings-shade")
                    .when(self.settings_open, |el| el.occlude())
                    .absolute()
                    .inset_0()
                    .opacity(shown)
                    .child(frost(22. * blur * shown, px(0.)))
                    .bg(hsla(0., 0., 0., 0.28))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.settings_open = false;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id("settings")
                            .relative()
                            .top(px((1. - shown) * 26.))
                            .w(px(760.))
                            .h(px(520.))
                            .rounded(px(22.))
                            .overflow_hidden()
                            .flex()
                            .bg(t.glass)
                            .border_1()
                            .border_color(t.edge)
                            .shadow(vec![BoxShadow { color: hsla(0., 0., 0., 0.4), offset: point(px(0.), px(24.)), blur_radius: px(70.), spread_radius: px(-8.) }])
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                div().w(px(196.)).flex_none().p(px(14.)).pt(px(20.)).flex().flex_col().gap(px(3.)).bg(t.hover)
                                    .child(div().px(px(8.)).pb(px(12.)).text_size(px(18.)).font_weight(FontWeight::BOLD).child("Settings"))
                                    .children(tabs.map(|(which, label, glyph)| {
                                        let on = self.anim.to(format!("stab-{label}"), (which == tab) as u8 as f32);
                                        div().id(label).h(px(34.)).px(px(9.)).flex().items_center().gap(px(9.)).rounded(px(9.)).cursor_pointer()
                                            .bg(t.accent.opacity(on * 0.9))
                                            .when(which == tab, |el| el.text_color(white()))
                                            .hover(move |s| if which == tab { s } else { s.bg(t.hover) })
                                            .child(icon(glyph, 15., if which == tab { white() } else { t.accent }))
                                            .child(label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.settings_tab != which {
                                                    this.settings_tab = which;
                                                    this.settings_swap = Instant::now();
                                                    cx.notify();
                                                }
                                            }))
                                    })),
                            )
                            .child(
                                div().relative().flex_1().min_w_0().h_full()
                                    .child(
                                        div().id("settings-page").size_full().overflow_y_scroll().p(px(24.)).opacity(swap)
                                            .child(div().relative().top(px((1. - swap) * 12.)).child(content)),
                                    )
                                    .when(swap < 1., |el| el.child(frost((1. - swap) * 14. * blur, px(0.)))),
                            ),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// Explains where the audio tap stands, with a way forward.
    fn tap_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        if self.engine().is_none() {
            return Some(note("Demo mode has no sound, so this has nothing to act on.", &t).into_any_element());
        }
        if !self.settings.wants_tap() {
            return None;
        }
        let text = match self.audio.state() {
            TapState::Running | TapState::Off => return None,
            TapState::Waiting => "Starts when music plays on this Mac.".to_string(),
            TapState::NeedsPermission => "macOS is blocking access to the player's sound. Turn on gpui-spot under Screen & System Audio Recording → System Audio Recording Only, then try again. (Run the .app, not the bare binary.)".to_string(),
            TapState::Failed(e) => e,
        };
        Some(
            note(text, &t)
                .when(!matches!(self.audio.state(), TapState::Waiting), |el| {
                    el.child(
                        div().mt(px(6.)).flex().gap(px(14.)).text_color(t.accent)
                            .child(div().id("tap-open").cursor_pointer().hover(|s| s.underline()).child("Open System Settings")
                                .on_click(|_, _, cx| cx.open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")))
                            .child(div().id("tap-retry").cursor_pointer().hover(|s| s.underline()).child("Try Again")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.audio.retry();
                                    cx.notify();
                                }))),
                    )
                })
                .into_any_element(),
        )
    }

    fn eq_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let eq = self.settings.eq;
        let preset = dsp::PRESETS.iter().find(|p| p.1 == eq.gains).map(|p| p.0);
        // Faders and curve glide between presets.
        let mut shown = eq;
        for i in 0..dsp::BANDS {
            shown.gains[i] = self.anim.enter(format!("eqg-{i}"), eq.gains[i], eq.gains[i], 22.);
        }
        let lit = self.anim.to("eq-lit", eq.on as u8 as f32);
        let faders = (0..dsp::BANDS).map(|i| self.fader(i, shown.gains[i], dsp::LABELS[i], lit, cx)).collect::<Vec<_>>();
        let preamp = self.anim.enter("eqg-pre", eq.preamp, eq.preamp, 22.);
        let pre = self.fader(dsp::BANDS, preamp, "Pre", lit, cx);
        div()
            .child(
                div().flex().items_center().justify_between()
                    .child(heading("Equalizer"))
                    .child(self.toggle("eq-on", eq.on, cx, |s, on| s.eq.on = on)),
            )
            .children(self.tap_notice(cx))
            .child(div().mt(px(14.)).h(px(84.)).rounded(px(12.)).bg(t.hover).overflow_hidden().child(eq_curve(shown, t.accent.opacity(0.35 + 0.65 * lit))))
            .child(
                div().mt(px(14.)).h(px(188.)).flex().gap(px(2.))
                    .child(pre)
                    .child(div().w(px(1.)).my(px(10.)).mx(px(5.)).bg(t.line))
                    .children(faders),
            )
            .child(
                div().mt(px(14.)).flex().flex_wrap().gap(px(6.)).children(dsp::PRESETS.iter().map(|(name, gains)| {
                    let on = self.anim.to(format!("preset-{name}"), (preset == Some(name)) as u8 as f32);
                    let gains = *gains;
                    div().id(*name).px(px(11.)).py(px(5.)).rounded_full().cursor_pointer().text_size(px(12.))
                        .bg(t.field).relative().overflow_hidden()
                        .child(div().absolute().inset_0().rounded_full().bg(t.accent.opacity(on)))
                        .child(div().relative().when(preset == Some(name), |el| el.text_color(white())).child(*name))
                        .hover(|s| s.opacity(0.85))
                        .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |s| {
                            s.eq.gains = gains;
                            s.eq.on = true;
                        })))
                })),
            )
            .into_any_element()
    }

    fn fader(&self, band: usize, value: f32, label: &'static str, lit: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let key = EQ_KEYS[band];
        let held = self.drag.as_ref().is_some_and(|d| d.0 == key);
        let grow = self.anim.to(key, held as u8 as f32);
        let store = self.slider_bounds.clone();
        let u = (value / dsp::MAX_DB * 0.5 + 0.5).clamp(0., 1.);
        let size = 15. + grow * 4.;
        let ink = mix_alpha(t.faint, t.accent, lit);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(div().text_size(px(10.)).text_color(t.dim).opacity(0.45 + 0.55 * grow).child(format!("{value:+.1}")))
            .child(
                div()
                    .id(key)
                    .relative()
                    .flex_1()
                    .w_full()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            this.edit(cx, |s| *eq_slot(s, band) = 0.);
                        } else {
                            this.drag = Some((key, Slider::Eq(band), 0.));
                            this.drag_to(ev.position, cx);
                        }
                    }))
                    .child(canvas(move |b, _, _| { store.borrow_mut().insert(key, b); }, move |b, _, window, _| {
                        let (x, top, h) = (f32::from(b.center().x), f32::from(b.top()) + 9., f32::from(b.size.height) - 18.);
                        let y = top + h * (1. - u);
                        let mid = top + h / 2.;
                        let r = |x: f32, y: f32, w: f32, h: f32| Bounds { origin: point(px(x), px(y)), size: gpui::size(px(w), px(h)) };
                        round_quad(window, r(x - 2., top, 4., h), px(2.), t.field);
                        round_quad(window, r(x - 2., y.min(mid), 4., (y - mid).abs()), px(2.), ink);
                        round_quad(window, r(x - 4., mid - 0.5, 8., 1.), px(0.), t.faint);
                        round_quad(window, r(x - size / 2., y - size / 2. + 1., size, size), px(size / 2.), hsla(0., 0., 0., 0.28));
                        round_quad(window, r(x - size / 2., y - size / 2., size, size), px(size / 2.), white());
                    }).absolute().inset_0().size_full()),
            )
            .child(div().text_size(px(10.5)).text_color(t.dim).child(label))
            .into_any_element()
    }

    fn quality_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let s = self.settings.clone();
        let outputs = self.outputs.clone();
        let mut choices = vec![(None, "System Default".to_string())];
        choices.extend(outputs.iter().map(|o| (Some(o.uid.clone()), o.name.clone())));
        if let Some(uid) = s.output.clone().filter(|u| !outputs.iter().any(|o| o.uid == *u)) {
            choices.push((Some(uid), "Disconnected device (using default)".into()));
        }
        let processing = match (s.wants_tap(), self.audio.state()) {
            (true, TapState::Running) if s.eq.on => "32-bit float equalizer",
            (true, TapState::Running) => "Analyzed only, samples unchanged",
            _ => "None: direct to hardware",
        };
        div()
            .child(heading("Playback & Quality"))
            .child(row("Streaming quality", "Spotify picks this automatically, up to 24-bit/44.1 kHz lossless. Its player offers no manual setting.", &t, div().text_color(t.dim).child("Automatic")))
            .child(row("Match Spotify's sample rate", "Sets your output to 44.1 kHz so macOS doesn't resample. Restored when you quit.", &t, self.toggle("rate", s.match_rate, cx, |s, on| s.match_rate = on)))
            .child(row("Now", "", &t, div().text_color(t.dim).child(audio::describe(&s.output))))
            .child(row("Processing", "", &t, div().text_color(t.dim).child(processing)))
            .child(row("Cover artwork", "High loads 640 px covers in large views.", &t,
                self.segments("art", &[("Standard", false), ("High", true)], s.high_res_art, cx, |s, v| s.high_res_art = v)))
            .child(row("Song cache", "Changing this restarts the player, which pauses music.", &t,
                self.segments("cache", &[("256 MB", 256), ("1 GB", 1024), ("4 GB", 4096), ("No limit", 0)], s.cache_mb, cx, |s, v| s.cache_mb = v)))
            .child(div().mt(px(16.)).mb(px(6.)).font_weight(FontWeight::SEMIBOLD).child("Output device"))
            .child(div().text_size(px(12.)).text_color(t.dim).mb(px(6.)).child("Changing this restarts the player, which pauses music."))
            .children(choices.into_iter().enumerate().map(|(i, (uid, name))| {
                let on = uid == s.output;
                div().id(("out", i)).h(px(32.)).px(px(9.)).rounded(px(8.)).flex().items_center().gap(px(9.)).cursor_pointer()
                    .hover(move |st| st.bg(t.hover))
                    .child(div().size(px(15.)).when(on, |el| el.child(icon("check", 15., t.accent))))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let uid = uid.clone();
                        this.edit(cx, |s| s.output = uid)
                    }))
            }))
            .into_any_element()
    }

    fn visuals_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let s = self.settings.clone();
        let art = self.player.as_ref()
            .and_then(|player| player.read(cx).state.track.as_ref()?.art.clone());
        let tint = self.tint(art.as_ref(), cx).map_or(t.accent, |art| art.tint);
        let preview = visualizer(s.visual, self.spectrum.clone(), tint, self.started.elapsed().as_secs_f32(), s.blur);
        div()
            .child(heading("Visualizers"))
            .children(self.tap_notice(cx))
            .child(div().mt(px(14.)).h(px(180.)).rounded(px(14.)).overflow_hidden().bg(rgb(0x101012)).child(preview))
            .child(div().mt(px(12.)).child(self.segments("visual", &Visual::ALL.map(|v| (v.name(), v)), s.visual, cx, |s, v| s.visual = v)))
            .child(row("React to the music", "Reads the player's sound, with your permission. Nothing is recorded.", &t, self.toggle("live", s.live_visuals, cx, |s, on| s.live_visuals = on)))
            .child(row("Spectrum in the player bar", "", &t, self.toggle("ribbon", s.bar_visual, cx, |s, on| s.bar_visual = on)))
            .child(row("Frame rate", "Lower saves battery.", &t, self.segments("fps", &[("30", 30u32), ("60", 60), ("120", 120)], s.visual_fps, cx, |s, v| s.visual_fps = v)))
            .into_any_element()
    }

    fn look_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let s = self.settings.clone();
        let slide = |this: &Self, key: &'static str, which: Slider, v: f32, cx: &mut Context<Self>| div().w(px(170.)).child(this.slider(key, which, v, t.accent, t.field, cx));
        div()
            .child(heading("Appearance"))
            .child(row("Animations", "", &t, self.toggle("anims", s.animations, cx, |s, on| s.animations = on)))
            .child(row("Blur", "Strength of glass and transition blur.", &t, slide(self, "set-blur", Slider::Blur, s.blur / 1.5, cx)))
            .child(row("Blur inactive lyrics", "", &t, self.toggle("lyblur", s.lyric_blur, cx, |s, on| s.lyric_blur = on)))
            .child(row("Sidebar tint", "Clear to solid.", &t, slide(self, "set-tint", Slider::Tint, s.sidebar_tint, cx)))
            .into_any_element()
    }

    fn toggle(&self, id: &'static str, on: bool, cx: &mut Context<Self>, set: impl Fn(&mut Settings, bool) + 'static) -> AnyElement {
        let t = self.theme;
        let v = self.anim.enter(format!("tg-{id}"), on as u8 as f32, on as u8 as f32, 24.);
        div().id(id).relative().flex_none().w(px(40.)).h(px(24.)).rounded_full().cursor_pointer().bg(t.faint.opacity(0.35)).overflow_hidden()
            .child(div().absolute().inset_0().rounded_full().bg(t.accent.opacity(v)))
            .child(div().absolute().top(px(2.)).left(px(2. + 16. * v)).size(px(20.)).rounded_full().bg(white()).shadow_md())
            .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |s| set(s, !on))))
            .into_any_element()
    }

    /// A segmented control with a sliding highlight.
    fn segments<V: Copy + PartialEq + 'static>(
        &self, id: &'static str, options: &[(&'static str, V)], current: V, cx: &mut Context<Self>, set: impl Fn(&mut Settings, V) + Copy + 'static,
    ) -> AnyElement {
        let t = self.theme;
        let n = options.len() as f32;
        let at = options.iter().position(|o| o.1 == current).unwrap_or(0) as f32;
        let x = self.anim.enter(format!("seg-{id}"), at, at, 24.);
        div().relative().flex_none().h(px(28.)).w(px(72. * n)).rounded(px(9.)).bg(t.field)
            .child(div().absolute().top(px(2.)).bottom(px(2.)).left(relative(x / n)).w(relative(1. / n)).px(px(2.))
                .child(div().size_full().rounded(px(7.)).bg(t.selected)))
            .child(div().absolute().inset_0().flex().children(options.iter().map(|(label, v)| {
                let v = *v;
                div().id(*label).flex_1().flex().items_center().justify_center().cursor_pointer().text_size(px(12.))
                    .when(v != current, |el| el.text_color(t.dim)).child(*label)
                    .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |s| set(s, v))))
            })))
            .into_any_element()
    }
}

pub const EQ_KEYS: [&str; dsp::BANDS + 1] = ["eq-0", "eq-1", "eq-2", "eq-3", "eq-4", "eq-5", "eq-6", "eq-7", "eq-8", "eq-9", "eq-pre"];

pub fn eq_slot(s: &mut Settings, band: usize) -> &mut f32 {
    if band < dsp::BANDS { &mut s.eq.gains[band] } else { &mut s.eq.preamp }
}

fn mix_alpha(a: Hsla, b: Hsla, t: f32) -> Hsla {
    if t < 0.02 { a } else { b.opacity(0.3 + 0.7 * t) }
}

fn heading(text: &'static str) -> Div {
    div().text_size(px(20.)).line_height(px(26.)).font_weight(FontWeight::BOLD).child(text)
}

fn note(text: impl Into<SharedString>, t: &Theme) -> Div {
    div().mt(px(10.)).p(px(11.)).rounded(px(10.)).bg(t.accent.opacity(0.12)).text_size(px(12.)).child(text.into())
}

fn row(title: &'static str, about: &'static str, t: &Theme, control: impl IntoElement) -> Div {
    div().mt(px(14.)).flex().items_center().justify_between().gap(px(18.))
        .child(
            div().flex_1().min_w_0().child(title)
                .when(!about.is_empty(), |el| el.child(div().text_size(px(12.)).line_height(px(16.)).text_color(t.dim).child(about))),
        )
        .child(control)
}
