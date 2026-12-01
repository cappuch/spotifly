//! Guides the one-time setup of the built-in player.

use super::*;
use crate::engine::{DEVICE_NAME, Engine, Status};
use gpui_component::input::Input;

impl Workspace {
    pub(super) fn engine(&self) -> Option<Arc<Engine>> {
        self.backend.as_ref().and_then(|b| b.engine().cloned())
    }

    /// Redraws when the player's status changes.
    pub(super) fn watch_engine(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine() else { return };
        // Closing the last window can release Workspace before GPUI runs quit callbacks.
        let quitting_engine = Arc::downgrade(&engine);
        App::on_app_quit(cx, move |_| {
            if let Some(engine) = quitting_engine.upgrade() {
                engine.shutdown();
            }
            async {}
        })
        .detach();
        self.apply_engine_options();
        engine.start();
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let mut last = None;
            loop {
                let now = engine.status();
                if last.as_ref() != Some(&now) {
                    let alive = this.update(cx, |this, cx| {
                        if this.epoch == epoch && now == Status::Ready && this.setup {
                            this.setup = false;
                            this.say("Playback is ready on this Mac", cx);
                        }
                        cx.notify();
                        this.epoch == epoch
                    });
                    if !alive.unwrap_or(false) {
                        break;
                    }
                    last = Some(now);
                }
                cx.background_executor().timer(Duration::from_millis(300)).await;
                if this.read_with(cx, |this, _| this.epoch != epoch).unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn render_setup_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let status = self.engine()?.status();
        let text = match status {
            Status::Ready | Status::Starting => return None,
            Status::Downloading => "Downloading player…",
            Status::Failed(_) => "Playback needs attention",
            _ => "Set Up Playback",
        };
        Some(
            div()
                .id("setup-card")
                .flex_none()
                .mx(px(10.))
                .mb(px(10.))
                .px(px(11.))
                .py(px(9.))
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(10.))
                .bg(t.accent)
                .text_color(white())
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .child(widgets::icon("speaker", 15., white()))
                .child(text)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.setup = true;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.engine_key.read(cx).value().trim().to_string();
        let Some(engine) = self.engine().filter(|_| !key.is_empty()) else { return };
        // Don't leave the secret sitting in a text field.
        self.engine_key.update(cx, |s, cx| s.set_value("", window, cx));
        self.setup_error = None;
        self.run(cx, move |_| engine.set_key(&key), |this, r, _| {
            this.setup_error = r.err().map(|e| e.to_string().into());
        });
    }

    pub(super) fn render_setup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let engine = self.engine().filter(|_| self.setup)?;
        let status = engine.status();
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(36.))
                .rounded(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .bg(t.accent)
                .text_color(white())
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .child(label)
        };
        let (title, text): (&str, String) = match &status {
            Status::NotInstalled => ("Get Spotify's player", "Music plays through Soloist, Spotify's own invisible player. The app downloads it from Spotify (about 11 MB), checks its signature, and keeps it up to date. By using it you accept Spotify's terms.".into()),
            Status::Downloading => ("Downloading…", "Fetching and checking Spotify's player.".into()),
            Status::NeedsKey => ("Add your Soloist key", "Spotify gives each Premium member a personal key. Generate yours, then paste it here. It's stored only on this Mac.".into()),
            Status::Starting => ("Starting…", "One moment.".into()),
            Status::NeedsPairing => ("Pair once", format!("On your phone, on the same Wi-Fi, open Spotify, tap the devices icon and choose “{DEVICE_NAME}”. You won't need to do this again.")),
            Status::Ready => ("Ready", "Playback is set up.".into()),
            Status::Failed(e) => ("Something went wrong", e.clone()),
        };
        let install = |id, label, cx: &mut Context<Self>| {
            button(id, label).on_click(cx.listener(|this, _, _, cx| {
                let Some(engine) = this.engine() else { return };
                this.setup_error = None;
                this.run(cx, move |_| engine.install(), |this, r, _| {
                    this.setup_error = r.err().map(|e| e.to_string().into());
                });
            }))
        };
        let key_entry = matches!(status, Status::NeedsKey | Status::NeedsPairing | Status::Failed(_));
        let step = match &status {
            Status::NotInstalled | Status::Downloading => 0,
            Status::NeedsKey => 1,
            _ => 2,
        };
        Some(
            div()
                .id("setup")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(visual::frost(20. * self.settings.blur, px(0.)))
                .bg(hsla(0., 0., 0., 0.35))
                .child(
                    div()
                        .relative()
                        .w(px(420.))
                        .p(px(24.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .rounded(px(18.))
                        .bg(t.raised)
                        .border_1()
                        .border_color(t.line)
                        .shadow_lg()
                        .child(
                            div().flex().items_center().justify_between()
                                .child(div().flex().gap(px(5.)).children((0..3).map(|i| {
                                    div().w(px(26.)).h(px(4.)).rounded_full().bg(if i <= step { t.accent } else { t.field })
                                })))
                                .child(widgets::icon_button("setup-close", "close", 13., t.dim, &t).on_click(cx.listener(|this, _, _, cx| {
                                    this.setup = false;
                                    cx.notify();
                                }))),
                        )
                        .child(div().text_size(px(20.)).line_height(px(26.)).font_weight(FontWeight::BOLD).child(title.to_string()))
                        .child(div().text_color(t.dim).child(text))
                        .when(status == Status::NotInstalled, |el| el.child(install("engine-install", "Download Player", cx)))
                        .when(status == Status::NeedsPairing, |el| {
                            el.child(div().flex().items_center().gap(px(8.)).text_color(t.accent).child("Waiting for your phone…"))
                                .child(div().text_size(px(12.)).text_color(t.faint).child("Not working? Replace the key:"))
                        })
                        .when(key_entry, |el| {
                            el.when(status == Status::NeedsKey, |el| {
                                el.child(
                                    div().id("engine-dash").text_color(t.accent).cursor_pointer().hover(|s| s.underline())
                                        .child("Open Spotify's Soloist page")
                                        .on_click(|_, _, cx| cx.open_url("https://developer.spotify.com/dashboard/soloist")),
                                )
                            })
                            .child(div().rounded(px(8.)).bg(t.field).child(Input::new(&self.engine_key).appearance(false)))
                            .child(button("engine-key", "Save Key").on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx))))
                        })
                        .when(matches!(status, Status::Failed(_)), |el| el.child(install("engine-again", "Reinstall Player", cx)))
                        .when_some(self.setup_error.clone(), |el, e| el.child(div().text_color(t.accent).child(e))),
                )
                .into_any_element(),
        )
    }
}
