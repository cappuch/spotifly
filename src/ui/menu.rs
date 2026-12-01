use super::{widgets::*, *};

impl Workspace {
    pub(super) fn render_popup(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let (at, width, items) = match self.popup.as_ref()? {
            Popup::Account { at } => {
                let at = *at;
                let demo = self.user.id == "demo";
                let item = self.item("signout", if demo { "Leave Demo" } else { "Sign Out" }, None, cx, |this, cx| this.sign_out(cx));
                let prefs = self.item("prefs", "Settings…", Some("settings"), cx, |this, cx| {
                    this.settings_open = true;
                    this.outputs = crate::audio::outputs();
                    cx.notify();
                });
                (at, 180., vec![prefs, item])
            }
            Popup::Devices { at } => {
                let at = *at;
                let devices = self.player.as_ref().map(|p| p.read(cx).devices.clone()).unwrap_or_default();
                let mut items = vec![label("Play On", &t)];
                if devices.is_empty() {
                    items.push(div().px(px(10.)).py(px(6.)).text_color(t.dim)
                        .child("No devices found. Use “Set Up Playback” in the sidebar to play on this Mac.").into_any_element());
                }
                for (i, d) in devices.into_iter().enumerate() {
                    let id = d.id.clone();
                    let mark = Some(match d.kind.as_ref() {
                        _ if d.active => "check",
                        "Speaker" | "AVR" => "speaker",
                        _ => "device",
                    });
                    items.push(self.item(("device", i), d.name.clone(), mark, cx, move |this, cx| {
                        if !id.is_empty() {
                            this.send(Command::Transfer(id), cx)
                        }
                    }));
                }
                (at, 240., items)
            }
            Popup::Track { track, at, playlists: true, .. } => {
                let (track, at) = (track.clone(), *at);
                let me = self.user.id.clone();
                let mine: Vec<Playlist> = self.playlists.iter().filter(|p| p.owner_id == me || p.collaborative).cloned().collect();
                let mut items = vec![label("Add to Playlist", &t)];
                if mine.is_empty() {
                    items.push(div().px(px(10.)).py(px(6.)).text_color(t.dim).child("You have no playlists you can edit.").into_any_element());
                }
                for (i, p) in mine.into_iter().enumerate() {
                    let uri = track.uri.clone();
                    items.push(self.item(("addto", i), p.title.clone(), None, cx, move |this, cx| {
                        let (id, title) = (p.id.clone(), p.title.clone());
                        let route = Route::Playlist(p.id.clone());
                        this.run(cx, move |b| b.add_to_playlist(&id, &uri), move |this, r, cx| match r {
                            Ok(()) => {
                                this.details.remove(&route);
                                let here = this.route();
                                this.ensure(&here, cx);
                                this.say(format!("Added to {title}"), cx);
                            }
                            Err(e) => this.fail(&e, cx),
                        });
                    }));
                }
                (at, 240., items)
            }
            Popup::Track { track, at, remote_list, ix, .. } => {
                let (track, at, source, ix) = (track.clone(), *at, remote_list.clone(), *ix);
                let saved = self.player.as_ref().is_some_and(|p| p.read(cx).saved(&track.uri));
                let mut items = Vec::new();
                if ix != usize::MAX {
                    items.push(self.item("m-play", "Play", Some("play"), cx, move |this, cx| this.play(&source, ix, cx)));
                }
                let q = track.clone();
                items.push(self.item("m-queue", "Add to Queue", Some("queue"), cx, move |this, cx| {
                    let title = q.title.clone();
                    this.send(Command::Enqueue(q), cx);
                    this.say(format!("Queued {title}"), cx);
                }));
                let uri = track.uri.clone();
                items.push(self.item("m-love", if saved { "Remove from Songs" } else { "Love" },
                    Some(if saved { "heart-fill" } else { "heart" }), cx, move |this, cx| {
                        if let Some(p) = this.player.clone() {
                            p.update(cx, |p, cx| p.toggle_saved(uri, cx));
                        }
                    }));
                let (again, from) = (track.clone(), remote_list.clone());
                items.push(
                    self.row("m-add", "Add to Playlist…", Some("playlist"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.popup = Some(Popup::Track { track: again.clone(), at, playlists: true, remote_list: from.clone(), ix });
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                items.push(div().my(px(5.)).mx(px(10.)).h(px(1.)).bg(t.line).into_any_element());
                let album = track.album_id.clone();
                if !album.is_empty() {
                    items.push(self.item("m-album", "Go to Album", Some("album"), cx, move |this, cx| this.go(Route::Album(album), cx)));
                }
                for (i, a) in track.artists.iter().filter(|a| !a.id.is_empty()).take(3).enumerate() {
                    let id = a.id.clone();
                    let text = if track.artists.len() > 1 { format!("Go to {}", a.name) } else { "Go to Artist".into() };
                    items.push(self.item(("m-artist", i), text, Some("artist"), cx, move |this, cx| this.go(Route::Artist(id), cx)));
                }
                let id = track.id.clone();
                items.push(self.item("m-copy", "Copy Link", None, cx, move |this, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!("https://open.spotify.com/track/{id}")));
                    this.say("Link copied", cx);
                }));
                (at, 220., items)
            }
        };
        let menu = div()
            .id("popup")
            .occlude()
            .w(px(width))
            .max_h(px(420.))
            .relative()
            .rounded(px(12.))
            .overflow_hidden()
            .border_1()
            .border_color(t.edge)
            .shadow_lg()
            .child(visual::frost(30. * self.settings.blur, px(12.)))
            .child(div().absolute().inset_0().rounded(px(12.)).bg(t.glass))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().id("popup-items").relative().max_h(px(418.)).overflow_y_scroll().p(px(5.)).children(items));
        let menu = if self.anim.enabled.get() {
            menu.with_animation(
                "popup-enter",
                Animation::new(Duration::from_millis(150)).with_easing(ease_out_quint()),
                |menu, shown| menu.opacity(shown).mt(px(5. * (1. - shown))),
            )
            .into_any_element()
        } else {
            menu.into_any_element()
        };
        Some(
            deferred(
                div()
                    .id("popup-shade")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_popup(cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| this.close_popup(cx)))
                    .child(
                        anchored().position(at).snap_to_window_with_margin(px(8.)).child(menu),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        cx.notify();
    }

    fn row(&self, id: impl Into<ElementId>, text: impl Into<SharedString>, mark: Option<&'static str>) -> Stateful<Div> {
        let t = self.theme;
        div()
            .id(id)
            .h(px(30.))
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover))
            .child(div().size(px(15.)).flex_none().when_some(mark, |el, m| el.child(icon(m, 15., t.accent))))
            .child(div().min_w_0().truncate().child(text.into()))
    }

    /// A menu row that closes the menu and then runs `f`.
    fn item(
        &self,
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        mark: Option<&'static str>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let f = RefCell::new(Some(f));
        self.row(id, text, mark)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close_popup(cx);
                if let Some(f) = f.borrow_mut().take() {
                    f(this, cx);
                }
            }))
            .into_any_element()
    }
}

fn label(text: &'static str, t: &Theme) -> AnyElement {
    div().px(px(10.)).pt(px(4.)).pb(px(4.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(t.dim).child(text).into_any_element()
}
