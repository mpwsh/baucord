//! How the windows look: Settings → Appearance, and what the host says.
//!
//! Slint's globals are per window, so the main window and every stream
//! window have a `Theme` of their own. All of them are set here, from one
//! [`Look`], so no window can miss a part of it.

use client::config::{Highlight, Settings, Theme};
use ui::{HighlightName, ThemeName};

/// What a window's `Theme` is told.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub theme: ThemeName,
    pub highlight: HighlightName,
    /// The text size.
    pub scale: f32,
    /// Sizes for a finger.
    pub touch: bool,
    /// 0 when the system asks for less motion, else 1.
    pub motion: f32,
}

impl Look {
    pub fn of(settings: &Settings) -> Self {
        Self {
            theme: match settings.ui.theme {
                Theme::Graphite => ThemeName::Graphite,
                Theme::Black => ThemeName::Black,
            },
            highlight: match settings.ui.highlight {
                Highlight::Own => HighlightName::Own,
                Highlight::Cobalt => HighlightName::Cobalt,
                Highlight::Violet => HighlightName::Violet,
                Highlight::Cyan => HighlightName::Cyan,
            },
            scale: settings.ui.text_scale,
            touch: crate::app::SINGLE_WINDOW_HOST,
            motion: if crate::host::reduced_motion() {
                0.0
            } else {
                1.0
            },
        }
    }

    pub fn push(self, theme: &ui::Theme) {
        theme.set_theme(self.theme);
        theme.set_highlight_name(self.highlight);
        theme.set_scale(self.scale);
        theme.set_touch(self.touch);
        theme.set_motion(self.motion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_look_follows_the_settings() {
        let mut settings = Settings::default();
        let own = Look::of(&settings);
        assert_eq!(own.theme, ThemeName::Graphite);
        assert_eq!(own.highlight, HighlightName::Cobalt);
        settings.ui.theme = Theme::Black;
        settings.ui.highlight = Highlight::Cyan;
        settings.ui.text_scale = 1.3;
        let picked = Look::of(&settings);
        assert_eq!(picked.theme, ThemeName::Black);
        assert_eq!(picked.highlight, HighlightName::Cyan);
        assert!((picked.scale - 1.3).abs() < f32::EPSILON);
    }
}
