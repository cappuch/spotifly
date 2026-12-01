// No console window beside the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod art;
mod anim;
#[cfg(target_os = "macos")]
mod audio;
#[cfg(not(target_os = "macos"))]
#[path = "audio_other.rs"]
mod audio;
mod auth;
mod dsp;
mod settings;
mod backend;
mod demo;
mod engine;
mod lyrics;
#[cfg(test)]
mod mock_test;
mod model;
mod platform;
mod player;
mod theme;
mod ui;

use gpui::*;
use rust_embed::RustEmbed;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "assets"]
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Assets::get(path).map(|f| f.data))
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Assets::iter().filter(|p| p.starts_with(path)).map(|p| p.to_string().into()).collect())
    }
}

fn main() {
    let demo = std::env::args().any(|a| a == "--demo");
    Application::new().with_assets(Assets).run(move |cx| {
        gpui_component::init(cx);
        ui::bind(cx);
        let bounds = Bounds::centered(None, size(px(1380.), px(860.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(980.), px(620.))),
            titlebar: Some(TitlebarOptions {
                title: Some("gpui-spot".into()),
                // Other systems keep their own title bar.
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: Some(point(px(19.), px(19.))),
            }),
            window_background: if cfg!(target_os = "macos") {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Opaque
            },
            window_decorations: Some(WindowDecorations::Server),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| ui::Workspace::new(demo, window, cx));
            cx.new(|cx| gpui_component::Root::new(view, window, cx))
        })
        .expect("failed to open the window");
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
