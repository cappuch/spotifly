use gpui::{Hsla, Window, WindowAppearance, hsla, rgb};

/// Solid where there's no blur to show through.
const GLASS: f32 = if crate::platform::BLUR { 0.64 } else { 1. };

/// Colours for the current system appearance.
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Hsla,
    pub sidebar: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    /// Over a backdrop blur.
    pub glass: Hsla,
    pub edge: Hsla,
    pub text: Hsla,
    pub dim: Hsla,
    pub faint: Hsla,
    pub line: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub field: Hsla,
    pub accent: Hsla,
    pub placeholder: Hsla,
}

impl Theme {
    pub fn of(window: &Window) -> Theme {
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        #[cfg(debug_assertions)]
        let dark = std::env::var("GPUI_SPOT_LIGHT").is_err() && dark;
        let ink = |a| if dark { hsla(0., 0., 1., a) } else { hsla(0., 0., 0., a) };
        Theme {
            dark,
            bg: if dark { rgb(0x1c1c1e) } else { rgb(0xffffff) }.into(),
            sidebar: if dark { hsla(240. / 360., 0.03, 0.11, 1.) } else { hsla(0., 0., 0.96, 1.) },
            panel: if dark { rgb(0x202022) } else { rgb(0xfafafa) }.into(),
            raised: if dark { hsla(240. / 360., 0.02, 0.19, 1.) } else { hsla(0., 0., 1., 1.) },
            glass: if dark { hsla(240. / 360., 0.04, 0.14, GLASS) } else { hsla(0., 0., 1., GLASS) },
            edge: if dark { hsla(0., 0., 1., 0.13) } else { hsla(0., 0., 0., 0.09) },
            text: ink(if dark { 0.94 } else { 0.88 }),
            dim: ink(0.55),
            faint: ink(0.3),
            line: ink(0.1),
            hover: ink(0.07),
            selected: ink(0.11),
            field: ink(0.08),
            accent: if dark { rgb(0xfa586a) } else { rgb(0xfa233b) }.into(),
            placeholder: if dark { rgb(0x2f2f32) } else { rgb(0xe8e8ea) }.into(),
        }
    }
}
