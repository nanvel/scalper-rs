use crate::models::Color;
use chrono::{Local, Timelike};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum Theme {
    Light,
    #[default]
    Dark,
    Auto,
}

pub struct ColorSchema {
    pub background: Color,
    pub status_bar_background: Color,

    pub bullish_candle: Color,
    pub bearish_candle: Color,
    pub bid_bar: Color,
    pub ask_bar: Color,
    pub volume_buy: Color,
    pub volume_sell: Color,
    pub open_interest: Color,
    pub alert: Color,

    pub text_light: Color,

    pub border: Color,
    pub crosshair: Color,
    pub scale_bar: Color,
    pub sl_line: Color,

    pub status_ok: Color,
    pub status_warning: Color,
    pub status_critical: Color,
}

impl ColorSchema {
    pub fn dark() -> Self {
        Self {
            // Base colors
            background: Color::new(17, 24, 39, 255), // #111827
            status_bar_background: Color::new(22, 30, 46, 255), // #161E2E

            // Candles
            bullish_candle: Color::new(34, 197, 94, 255), // #22C55E
            bearish_candle: Color::new(239, 68, 68, 255), // #EF4444

            // Order book bars
            bid_bar: Color::new(34, 197, 94, 200), // #22C55E
            ask_bar: Color::new(239, 68, 68, 200), // #EF4444

            volume_buy: Color::new(34, 197, 94, 128), // #22C55E at 50% opacity
            volume_sell: Color::new(239, 68, 68, 128), // #EF4444 at 50% opacity

            open_interest: Color::new(148, 163, 184, 128), // #94A3B8 at 50% opacity

            alert: Color::new(255, 255, 255, 128), // #FFFFFF at 50% opacity

            // Text colors
            text_light: Color::new(229, 231, 235, 255), // #E5E7EB

            // UI elements
            border: Color::new(55, 65, 81, 255),       // #374151
            crosshair: Color::new(156, 163, 175, 255), // #9CA3AF
            scale_bar: Color::new(139, 92, 246, 255),  // #8B5CF6
            sl_line: Color::new(220, 38, 38, 255),     // #DC2626

            // status
            status_ok: Color::new(16, 185, 129, 255), // #10B981
            status_warning: Color::new(251, 146, 60, 255), // #FB923C
            status_critical: Color::new(248, 113, 113, 255), // #F87171
        }
    }

    pub fn light() -> Self {
        Self {
            // Base colors
            background: Color::new(255, 255, 255, 255), // #FFFFFF
            status_bar_background: Color::new(245, 245, 245, 255), // #F5F5F5

            // Candles
            bullish_candle: Color::new(16, 185, 129, 255), // #10B981
            bearish_candle: Color::new(239, 68, 68, 255),  // #EF4444

            // Order book bars
            bid_bar: Color::new(16, 185, 129, 200), // #10B981
            ask_bar: Color::new(239, 68, 68, 200),  // #EF4444

            volume_buy: Color::new(16, 185, 129, 128), // #10B981 at 50% opacity
            volume_sell: Color::new(239, 68, 68, 128), // #EF4444 at 50% opacity

            open_interest: Color::new(100, 116, 139, 128), // #64748B at 50% opacity

            alert: Color::new(0, 0, 0, 128), // #000000 at 50% opacity

            // Text colors
            text_light: Color::new(31, 41, 55, 255), // #1F2937

            // UI elements
            border: Color::new(220, 220, 220, 255), // #DCDCDC
            crosshair: Color::new(107, 114, 128, 255), // #6B7280
            scale_bar: Color::new(139, 92, 246, 255), // #8B5CF6
            sl_line: Color::new(220, 38, 38, 255),  // #DC2626

            // status
            status_ok: Color::new(5, 150, 105, 255), // #059669
            status_warning: Color::new(234, 88, 12, 255), // #EA580C
            status_critical: Color::new(220, 38, 38, 255), // #DC2626
        }
    }

    /// The schema for a resolved theme: `Auto` is treated as dark; resolve it first.
    pub fn for_theme(theme: Theme) -> Self {
        match theme.resolve_now() {
            Theme::Light => Self::light(),
            Theme::Dark | Theme::Auto => Self::dark(),
        }
    }
}

impl Theme {
    /// `Light` or `Dark`: `Auto` is light from 06:00 to 19:59 local time, dark otherwise.
    pub fn resolve(self, hour: u32) -> Theme {
        match self {
            Theme::Auto if (6..20).contains(&hour) => Theme::Light,
            Theme::Auto => Theme::Dark,
            theme => theme,
        }
    }

    pub fn resolve_now(self) -> Theme {
        self.resolve(Local::now().hour())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_is_light_during_the_day() {
        assert_eq!(Theme::Auto.resolve(6), Theme::Light);
        assert_eq!(Theme::Auto.resolve(19), Theme::Light);
    }

    #[test]
    fn auto_is_dark_at_night() {
        assert_eq!(Theme::Auto.resolve(20), Theme::Dark);
        assert_eq!(Theme::Auto.resolve(0), Theme::Dark);
        assert_eq!(Theme::Auto.resolve(5), Theme::Dark);
    }

    #[test]
    fn fixed_themes_ignore_the_hour() {
        assert_eq!(Theme::Light.resolve(23), Theme::Light);
        assert_eq!(Theme::Dark.resolve(12), Theme::Dark);
    }
}
