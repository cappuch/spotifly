use super::*;
use crate::{auth, engine::Engine};
use gpui_component::input::Input;
use std::sync::atomic::Ordering;

impl Workspace {
    pub(super) fn begin_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.signing_in.is_some() {
            return;
        }
        let id = self.client_id.read(cx).value().trim().to_string();
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            self.sign_in_error = Some("A Client ID is 32 letters and digits. Copy it from your app's settings page.".into());
            cx.notify();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.signing_in = Some(cancel.clone());
        self.sign_in_error = None;
        let flag = cancel.clone();
        let (tx, rx) = futures::channel::oneshot::channel::<String>();
        let task = cx.background_executor().spawn(async move {
            auth::sign_in(&id, flag, |url| {
                tx.send(url.to_string()).ok();
            })
        });
        cx.spawn(async move |this, cx| {
            if let Ok(url) = rx.await {
                cx.update(|cx| cx.open_url(&url)).ok();
            }
            let result = task.await;
            this.update(cx, |this, cx| {
                // Cancelled, possibly with a newer attempt already under way.
                if !this.signing_in.as_ref().is_some_and(|c| Arc::ptr_eq(c, &cancel)) {
                    return;
                }
                this.signing_in = None;
                match result {
                    Ok(session) => {
                        cx.activate(true);
                        this.connect(Arc::new(Spotify::new(session, Engine::new().ok())), cx);
                    }
                    Err(e) => this.sign_in_error = Some(e.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_sign_in(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let busy = self.signing_in.is_some();
        let step = |n: &'static str, text: AnyElement| {
            div()
                .flex()
                .gap(px(10.))
                .child(div().w(px(14.)).flex_none().text_color(t.accent).font_weight(FontWeight::BOLD).child(n))
                .child(div().flex_1().min_w_0().child(text))
        };
        div().size_full().bg(t.bg).flex().items_center().justify_center().child(
            div()
                .w(px(440.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .size(px(64.))
                        .rounded(px(15.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(linear_gradient(180., linear_color_stop(rgb(0xff6b7d), 0.), linear_color_stop(rgb(0xfa233b), 1.)))
                        .child(widgets::icon("note", 34., white())),
                )
                .child(div().text_size(px(28.)).line_height(px(34.)).font_weight(FontWeight::BOLD).child("Connect Spotify"))
                .child(
                    div().text_color(t.dim).child(
                        "Spotify requires each person to use their own free developer app. Setting one up takes a minute; you need Spotify Premium.",
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(step("1", div().id("dash").text_color(t.accent).cursor_pointer().hover(|s| s.underline())
                            .child("Create an app in the Spotify developer dashboard")
                            .on_click(|_, _, cx| cx.open_url("https://developer.spotify.com/dashboard")).into_any_element()))
                        .child(step("2", div()
                            .child("Add this redirect URI, and tick “Web API”:")
                            .child(div().id("uri").mt(px(5.)).px(px(9.)).py(px(5.)).rounded(px(7.)).bg(t.field).cursor_pointer()
                                .font_family(if cfg!(target_os = "macos") { "Menlo" } else if cfg!(windows) { "Consolas" } else { "DejaVu Sans Mono" }).text_size(px(12.)).child(auth::REDIRECT_URI)
                                .hover(move |s| s.bg(t.selected))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(auth::REDIRECT_URI.into()));
                                    this.sign_in_error = None;
                                    cx.notify();
                                })))
                            .child(div().mt(px(3.)).text_size(px(11.)).text_color(t.faint).child("Click to copy")).into_any_element()))
                        .child(step("3", div().child("Paste the app's Client ID:").into_any_element())),
                )
                .child(div().rounded(px(8.)).bg(t.field).child(Input::new(&self.client_id).appearance(false)))
                .when_some(self.sign_in_error.clone(), |el, e| el.child(div().text_color(t.accent).child(e)))
                .child(
                    div()
                        .id("signin")
                        .h(px(38.))
                        .rounded(px(10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if busy { t.selected } else { t.accent })
                        .text_color(if busy { t.text } else { white() })
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .child(if busy { "Waiting for your browser… Click to cancel" } else { "Sign In" })
                        .on_click(cx.listener(|this, _, _, cx| match this.signing_in.take() {
                            Some(c) => {
                                c.store(true, Ordering::Relaxed);
                                cx.notify();
                            }
                            None => this.begin_sign_in(cx),
                        })),
                )
                .child(
                    div().flex().justify_center().child(
                        div().id("demo").text_color(t.dim).cursor_pointer().hover(|s| s.underline())
                            .child("Look around with demo music")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(c) = this.signing_in.take() {
                                    c.store(true, Ordering::Relaxed);
                                }
                                this.sign_in_error = None;
                                this.connect(Arc::new(Demo::new()), cx);
                            })),
                    ),
                ),
        )
    }
}
