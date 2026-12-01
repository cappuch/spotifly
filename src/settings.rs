use crate::dsp::Eq;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Visual {
    Aurora,
    Bars,
    Wave,
    Orbit,
}

impl Visual {
    pub const ALL: [Visual; 4] = [Visual::Aurora, Visual::Bars, Visual::Wave, Visual::Orbit];
    pub fn name(self) -> &'static str {
        match self {
            Visual::Aurora => "Aurora",
            Visual::Bars => "Bars",
            Visual::Wave => "Wave",
            Visual::Orbit => "Orbit",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub eq: Eq,
    /// Allow reading the player's audio for visualizers.
    pub live_visuals: bool,
    pub visual: Visual,
    pub bar_visual: bool,
    pub visual_fps: u32,
    pub output: Option<String>,
    pub match_rate: bool,
    /// Megabytes; 0 means unlimited.
    pub cache_mb: u32,
    pub high_res_art: bool,
    pub animations: bool,
    pub blur: f32,
    pub lyric_blur: bool,
    pub sidebar_tint: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            eq: Eq::default(), live_visuals: false, visual: Visual::Aurora, bar_visual: true, visual_fps: 60,
            output: None, match_rate: false, cache_mb: 1024, high_res_art: true, animations: true, blur: 1.,
            lyric_blur: true, sidebar_tint: 0.62,
        }
    }
}

impl Settings {
    fn path() -> Option<std::path::PathBuf> {
        Some(crate::auth::data_dir().ok()?.join("settings.json"))
    }

    pub fn load() -> Settings {
        let text = Self::path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let mut s: Settings = serde_json::from_str(&text).unwrap_or_default();
        s.eq = s.eq.sane();
        s.blur = s.blur.clamp(0., 1.5);
        s.sidebar_tint = s.sidebar_tint.clamp(0., 1.);
        s.visual_fps = if matches!(s.visual_fps, 30 | 60 | 120) { s.visual_fps } else { 60 };
        // The player accepts 0 or at least 100.
        if s.cache_mb != 0 {
            s.cache_mb = s.cache_mb.max(100);
        }
        s
    }

    pub fn save(&self) {
        if let (Some(p), Ok(text)) = (Self::path(), serde_json::to_string_pretty(self)) {
            let tmp = p.with_extension("json.tmp");
            let _ = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(tmp, p));
        }
    }

    pub fn wants_tap(&self) -> bool {
        self.eq.on || self.live_visuals
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_files_keep_defaults() {
        let s: Settings = serde_json::from_str(r#"{"match_rate":true,"eq":{"on":true}}"#).unwrap();
        assert!(s.match_rate && s.eq.on && s.animations && s.cache_mb == 1024);
        assert_eq!(s, serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap());
    }
}
