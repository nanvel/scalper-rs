//! Key bindings: the one table that drives input handling (`app::Input`), the help
//! overlay (`H`) and, through a test, the README's Usage section.

use crate::app::Command;
use minifb::Key;
use rust_decimal::Decimal;

/// Whether the quit keys, Ctrl + Q or Cmd + Q, are held. Checked by the main loop itself
/// rather than turned into a command.
pub fn quit_requested(is_down: impl Fn(Key) -> bool) -> bool {
    is_down(Key::Q)
        && [
            Key::LeftCtrl,
            Key::RightCtrl,
            Key::LeftSuper,
            Key::RightSuper,
        ]
        .into_iter()
        .any(is_down)
}

/// Where a click binding applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickArea {
    Any,
    /// Everywhere but the volume pane.
    Chart,
    /// The volume pane.
    Volume,
}

/// What fires a binding.
pub enum Trigger {
    /// A key press (no repeat). With `shift`, Shift must be held; otherwise it is ignored.
    Key {
        key: Key,
        shift: bool,
        command: Command,
    },
    /// A left click in `area` with exactly these modifiers; the command gets the price under
    /// the cursor, or the volume for `ClickArea::Volume`.
    Click {
        area: ClickArea,
        ctrl: bool,
        shift: bool,
        command: fn(Decimal) -> Command,
    },
}

pub struct Binding {
    /// Keys as shown in the help overlay.
    pub keys: &'static str,
    pub description: &'static str,
    /// Empty for keys handled outside the command layer (`quit_requested`).
    pub triggers: &'static [Trigger],
}

const fn key(key: Key, command: Command) -> Trigger {
    Trigger::Key {
        key,
        shift: false,
        command,
    }
}

const fn shift_key(key: Key, command: Command) -> Trigger {
    Trigger::Key {
        key,
        shift: true,
        command,
    }
}

/// In the order the help overlay lists them.
pub const BINDINGS: &[Binding] = &[
    Binding {
        keys: "+  /  -",
        description: "market buy / sell (lot x multiplier)",
        triggers: &[
            key(Key::Equal, Command::MarketBuy),
            key(Key::Minus, Command::MarketSell),
        ],
    },
    Binding {
        keys: "0",
        description: "cancel all orders, flatten the position",
        triggers: &[key(Key::Key0, Command::Flat)],
    },
    Binding {
        keys: "R",
        description: "reverse the position",
        triggers: &[key(Key::R, Command::Reverse)],
    },
    Binding {
        keys: "1 2 3 4",
        description: "choose lot multiplier",
        triggers: &[
            key(Key::Key1, Command::SetLotMultiplier(0)),
            key(Key::Key2, Command::SetLotMultiplier(1)),
            key(Key::Key3, Command::SetLotMultiplier(2)),
            key(Key::Key4, Command::SetLotMultiplier(3)),
        ],
    },
    Binding {
        keys: "Ctrl + click",
        description: "limit order (Ctrl also locks the view)",
        triggers: &[Trigger::Click {
            area: ClickArea::Any,
            ctrl: true,
            shift: false,
            command: Command::Limit,
        }],
    },
    Binding {
        keys: "Ctrl + Shift + click",
        description: "stop order",
        triggers: &[Trigger::Click {
            area: ClickArea::Any,
            ctrl: true,
            shift: true,
            command: Command::Stop,
        }],
    },
    Binding {
        keys: "Shift + click",
        description: "price alert",
        triggers: &[Trigger::Click {
            area: ClickArea::Chart,
            ctrl: false,
            shift: true,
            command: Command::AddAlert,
        }],
    },
    Binding {
        keys: "Shift + click volume",
        description: "volume alert for the current interval",
        triggers: &[Trigger::Click {
            area: ClickArea::Volume,
            ctrl: false,
            shift: true,
            command: Command::SetVolumeAlert,
        }],
    },
    Binding {
        keys: "C",
        description: "cancel all orders, clear alerts",
        triggers: &[key(Key::C, Command::CancelAll)],
    },
    Binding {
        keys: "Backspace",
        description: "dismiss the red status box",
        triggers: &[key(Key::Backspace, Command::DismissError)],
    },
    Binding {
        keys: "Shift + Up / Down",
        description: "zoom price out / in",
        triggers: &[
            shift_key(Key::Up, Command::ScaleOut),
            shift_key(Key::Down, Command::ScaleIn),
        ],
    },
    Binding {
        keys: "Shift + Left / Right",
        description: "change interval",
        triggers: &[
            shift_key(Key::Right, Command::IntervalUp),
            shift_key(Key::Left, Command::IntervalDown),
        ],
    },
    Binding {
        keys: "N",
        description: "reset order flow and volume scale",
        triggers: &[key(Key::N, Command::ResetVolume)],
    },
    Binding {
        keys: "H",
        description: "show / hide this help",
        triggers: &[key(Key::H, Command::ToggleHelp)],
    },
    Binding {
        keys: "Esc",
        description: "close this help",
        triggers: &[key(Key::Escape, Command::CloseHelp)],
    },
    Binding {
        keys: "Ctrl + Q / Cmd + Q",
        description: "exit the app",
        triggers: &[],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The README's `Usage:` list, up to the next heading.
    fn readme_usage() -> &'static str {
        let readme = include_str!("../README.md");
        let start = readme.find("\nUsage").expect("README has a Usage section");
        let rest = &readme[start..];
        let end = rest.find("\n## ").unwrap_or(rest.len());
        &rest[..end]
    }

    #[test]
    fn readme_usage_lists_every_binding() {
        let usage = readme_usage();
        let missing: Vec<&str> = BINDINGS
            .iter()
            .map(|b| b.description)
            .filter(|d| !usage.contains(d))
            .collect();
        assert!(
            missing.is_empty(),
            "README.md Usage is missing: {missing:?}"
        );
    }

    #[test]
    fn quit_needs_q_and_ctrl_or_cmd() {
        let quits = |held: &[Key]| quit_requested(|k| held.contains(&k));
        for modifier in [
            Key::LeftCtrl,
            Key::RightCtrl,
            Key::LeftSuper,
            Key::RightSuper,
        ] {
            assert!(quits(&[modifier, Key::Q]));
            assert!(!quits(&[modifier]));
        }
        assert!(!quits(&[Key::Q]));
        assert!(!quits(&[Key::LeftShift, Key::Q]));
        assert!(!quits(&[Key::Escape]));
    }

    #[test]
    fn every_command_key_is_bound_once() {
        let mut keys: Vec<(Key, bool)> = BINDINGS
            .iter()
            .flat_map(|b| b.triggers)
            .filter_map(|t| match t {
                Trigger::Key { key, shift, .. } => Some((*key, *shift)),
                Trigger::Click { .. } => None,
            })
            .collect();
        let n = keys.len();
        keys.sort_by_key(|(k, s)| (*k as u32, *s));
        keys.dedup_by_key(|(k, s)| (*k as u32, *s));
        assert_eq!(keys.len(), n);
    }
}
