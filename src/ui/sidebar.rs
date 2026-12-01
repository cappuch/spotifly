use super::{widgets::*, *};
use gpui_component::{Sizable as _, input::Input};

pub const WIDTH: f32 = 236.;

impl Workspace {
    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let route = self.route();
        div()
            .flex_none()
            .w(px(WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .relative()
            // A gradient tint over the window's own blur.
            .bg(linear_gradient(
                180.,
                linear_color_stop(t.sidebar.opacity(self.settings.sidebar_tint * 0.85), 0.),
                linear_color_stop(t.sidebar.opacity((self.settings.sidebar_tint * 1.1).min(1.)), 1.),
            ))
            .child(div().h(px(if cfg!(target_os = "macos") { 52. } else { 14. })).flex_none())
            .child(
                div().px(px(12.)).pb(px(10.)).child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(30.))
                        .pl(px(9.))
                        .rounded(px(8.))
                        .bg(t.field)
                        .child(icon("search", 14., t.dim))
                        .child(Input::new(&self.search).appearance(false).small().cleanable(true)),
                ),
            )
            .child(
                div()
                    .id("sidebar")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(10.))
                    .child(self.nav("home", "Home", Route::Home, &route, cx))
                    .child(heading("Library", &t))
                    .child(self.nav("artist", "Artists", Route::Artists, &route, cx))
                    .child(self.nav("album", "Albums", Route::Albums, &route, cx))
                    .child(self.nav("song", "Songs", Route::Songs, &route, cx))
                    .child(heading("Playlists", &t))
                    .children(self.playlists.clone().into_iter().map(|p| {
                        let to = Route::Playlist(p.id.clone());
                        let selected = to == route;
                        div()
                            .id(SharedString::from(format!("side-{}", p.id)))
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .h(px(36.))
                            .px(px(7.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(selected, |el| el.bg(t.selected))
                            .when(!selected, |el| el.hover(move |s| s.bg(t.hover)))
                            .child(self.cover(p.art.as_ref(), px(26.), px(5.), cx))
                            .child(div().min_w_0().truncate().child(p.title.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| this.go(to.clone(), cx)))
                    }))
                    .child(div().h(px(12.))),
            )
            .when_some(self.render_setup_card(cx), |el, c| el.child(c))
            .child(
                div().flex_none().p(px(10.)).border_t_1().border_color(t.line).child(
                    div()
                        .id("account")
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .p(px(6.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.hover))
                        .child(
                            div()
                                .size(px(28.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(linear_gradient(
                                    160.,
                                    linear_color_stop(rgb(0xff7a8a), 0.),
                                    linear_color_stop(rgb(0xfa233b), 1.),
                                ))
                                .text_color(white())
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(self.user.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()),
                        )
                        .child(div().min_w_0().truncate().child(self.user.name.clone()))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.popup = Some(Popup::Account { at: ev.position });
                            cx.notify();
                        })),
                ),
            )
    }

    fn nav(&self, name: &'static str, label: &'static str, to: Route, current: &Route, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let selected = to == *current;
        div()
            .id(label)
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(32.))
            .px(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .bg(t.selected.opacity(self.anim.to(format!("nav-{label}"), f32::from(selected))))
            .when(selected, |el| el.font_weight(FontWeight::MEDIUM))
            .when(!selected, |el| el.hover(move |s| s.bg(t.hover)))
            .child(icon(name, 17., t.accent))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.go(to.clone(), cx)))
    }
}

fn heading(label: &'static str, t: &Theme) -> Div {
    div()
        .px(px(8.))
        .pt(px(18.))
        .pb(px(5.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.dim)
        .child(label)
}
