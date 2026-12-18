//! Keyboard shortcuts: parsing `"Ctrl+Shift+Right"` strings from `[keys]`,
//! matching them against input, and capturing new ones in Settings.

use egui::{Event, InputState, Key, Modifiers, PointerButton};

use crate::config::{Action, Keymap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Key(Key),
    Mouse(PointerButton),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub mods: Modifiers,
    pub trigger: Trigger,
}

impl Shortcut {
    pub fn parse(s: &str) -> Option<Self> {
        let parts: Vec<&str> = s.split('+').map(str::trim).collect();
        // "Ctrl++" style: a trailing empty part means the key is '+'.
        let (key, mods_parts) = match parts.as_slice() {
            [rest @ .., "", ""] => ("Plus", rest),
            [rest @ .., last] => (*last, rest),
            [] => return None,
        };
        let mut mods = Modifiers::NONE;
        for m in mods_parts {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmd" | "super" => {
                    mods.ctrl = true;
                    mods.command = true;
                }
                "alt" => mods.alt = true,
                "shift" => mods.shift = true,
                _ => return None,
            }
        }
        let trigger = match key.to_ascii_lowercase().as_str() {
            "mouseback" | "mouse4" => Trigger::Mouse(PointerButton::Extra1),
            "mouseforward" | "mouse5" => Trigger::Mouse(PointerButton::Extra2),
            _ => {
                let k = Key::from_name(key)
                    .or_else(|| Key::from_name(&key.to_ascii_uppercase()))
                    .or_else(|| Key::from_name(&capitalise(key)))?;
                Trigger::Key(k)
            }
        };
        Some(Self { mods, trigger })
    }

    /// Canonical text form (what's written to `theme.toml`).
    pub fn format(&self) -> String {
        let mut s = String::new();
        if self.mods.ctrl || self.mods.command {
            s.push_str("Ctrl+");
        }
        if self.mods.alt {
            s.push_str("Alt+");
        }
        if self.mods.shift {
            s.push_str("Shift+");
        }
        s.push_str(match self.trigger {
            Trigger::Key(k) => k.name(),
            Trigger::Mouse(PointerButton::Extra1) => "MouseBack",
            Trigger::Mouse(PointerButton::Extra2) => "MouseForward",
            Trigger::Mouse(_) => "Mouse",
        });
        s
    }

    /// Human-friendly label (arrows as symbols, mouse buttons spelled out).
    pub fn label(&self) -> String {
        let f = self.format();
        f.replace("Right", "→")
            .replace("Left", "←")
            .replace("Up", "↑")
            .replace("Down", "↓")
            .replace("MouseBack", "Mouse back")
            .replace("MouseForward", "Mouse forward")
            .replace("Slash", "/")
            .replace("Comma", ",")
    }

    fn mod_count(&self) -> u8 {
        (self.mods.ctrl || self.mods.command) as u8 + self.mods.alt as u8 + self.mods.shift as u8
    }

    /// Plain keys (no Ctrl/Alt) would interfere with typing in text fields.
    fn types_text(&self) -> bool {
        matches!(self.trigger, Trigger::Key(_))
            && !(self.mods.ctrl || self.mods.command || self.mods.alt)
    }

    fn consume(&self, i: &mut InputState) -> bool {
        match self.trigger {
            Trigger::Key(k) => {
                // consume_key ignores extra Shift/Alt, so require them exactly.
                if i.modifiers.shift != self.mods.shift || i.modifiers.alt != self.mods.alt {
                    return false;
                }
                i.consume_key(self.mods, k)
            }
            Trigger::Mouse(b) => {
                i.pointer.button_pressed(b)
                    && i.modifiers.ctrl == self.mods.ctrl
                    && i.modifiers.alt == self.mods.alt
                    && i.modifiers.shift == self.mods.shift
            }
        }
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f
            .to_uppercase()
            .chain(c.flat_map(char::to_lowercase))
            .collect(),
        None => String::new(),
    }
}

/// Actions triggered this frame. `typing` = a text field has focus.
pub fn triggered(keys: &Keymap, i: &mut InputState, typing: bool) -> Vec<Action> {
    let mut all: Vec<(Action, Shortcut)> = Action::ALL
        .into_iter()
        .flat_map(|a| {
            keys.get(a)
                .iter()
                .filter_map(|s| Shortcut::parse(s))
                .map(move |s| (a, s))
        })
        .filter(|(_, s)| !(typing && s.types_text()))
        .collect();
    // Most specific first, so Ctrl+Shift+X wins over Ctrl+X.
    all.sort_by_key(|(_, s)| std::cmp::Reverse(s.mod_count()));
    let mut out = Vec::new();
    for (a, s) in all {
        if !out.contains(&a) && s.consume(i) {
            out.push(a);
        }
    }
    out
}

/// While recording a shortcut: the first non-modifier key or side mouse
/// button pressed this frame. `Err(())` = Escape (cancel).
pub fn capture(i: &mut InputState) -> Option<Result<Shortcut, ()>> {
    for b in [PointerButton::Extra1, PointerButton::Extra2] {
        if i.pointer.button_pressed(b) {
            return Some(Ok(Shortcut {
                mods: i.modifiers,
                trigger: Trigger::Mouse(b),
            }));
        }
    }
    let mut found = None;
    for e in &i.events {
        if let Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = e
        {
            found = Some(if *key == Key::Escape && modifiers.is_none() {
                Err(())
            } else {
                Ok(Shortcut {
                    mods: *modifiers,
                    trigger: Trigger::Key(*key),
                })
            });
            break;
        }
    }
    if found.is_some() {
        // Don't let the key also reach widgets / other shortcuts.
        i.events
            .retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_)));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_format_round_trip() {
        for s in [
            "Space",
            "Ctrl+Right",
            "Alt+Shift+B",
            "Slash",
            "Ctrl+Comma",
            "MouseBack",
            "Shift+Left",
        ] {
            let sc = Shortcut::parse(s).unwrap_or_else(|| panic!("parse {s}"));
            assert_eq!(sc.format(), s);
        }
        assert_eq!(Shortcut::parse("ctrl+f").unwrap().format(), "Ctrl+F");
        assert_eq!(Shortcut::parse("/").unwrap().format(), "Slash");
        assert!(Shortcut::parse("Hyper+X").is_none());
        assert!(Shortcut::parse("Ctrl+NotAKey").is_none());
    }

    /// Every default shortcut must parse.
    #[test]
    fn defaults_parse() {
        for a in Action::ALL {
            for d in a.defaults() {
                assert!(Shortcut::parse(d).is_some(), "{} default {d}", a.id());
            }
        }
    }
}
