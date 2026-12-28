//! Cinder's keybinds: what each one does, the keys it comes with, and the ones the user picked instead.
//!
//! settings.json keeps only the picked ones, by the action's id: "Ctrl+Shift+G", or "" for none.

use crate::app::{PAGES, Page, page_shown};
use egui::{Event, Key, Modifiers};
use std::collections::BTreeMap;

pub type Saved = BTreeMap<String, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Open(Page),
    Record,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Windows: hides and shows the game overlay, also while a game has the keyboard.
    Overlay,
    Quit,
}

/// Every keybind in the order Settings lists them: its id in settings.json (never changed) and the keys it comes with.
/// The pages' go down the sidebar as it was when they were given out: a page added or moved since never moves them.
const ALL: [(Action, &str, &str); 21] = [
    (Action::Open(Page::Overview), "overview", "Ctrl+1"),
    (Action::Open(Page::Performance), "performance", "Ctrl+2"),
    (Action::Open(Page::Processes), "processes", "Ctrl+3"),
    (Action::Open(Page::Sensors), "sensors", "Ctrl+4"),
    (Action::Open(Page::Network), "network", "Ctrl+5"),
    (Action::Open(Page::History), "history", "Ctrl+6"),
    (Action::Open(Page::System), "system", "Ctrl+7"),
    (Action::Open(Page::Display), "display", "Ctrl+8"),
    (Action::Open(Page::Drives), "drives", "Ctrl+9"),
    (Action::Open(Page::Games), "games", ""),
    (Action::Open(Page::Health), "health", ""),
    (Action::Open(Page::Tuning), "tuning", ""),
    (Action::Open(Page::Stress), "stress", ""),
    (Action::Open(Page::Overlay), "game-overlay", ""),
    (Action::Open(Page::Settings), "settings", "Ctrl+Comma"),
    (Action::Record, "record", "Ctrl+R"),
    (Action::ZoomIn, "zoom-in", "Ctrl+Plus"),
    (Action::ZoomOut, "zoom-out", "Ctrl+Minus"),
    (Action::ZoomReset, "zoom-reset", "Ctrl+0"),
    (Action::Overlay, "overlay-toggle", "Alt+Shift+F9"),
    (Action::Quit, "quit", "Ctrl+Q"),
];

/// The keybinds this PC has.
pub fn all() -> impl Iterator<Item = Action> {
    ALL.iter().map(|a| a.0).filter(|a| match a {
        Action::Open(p) => page_shown(*p),
        Action::Overlay => cfg!(windows), // MangoHud has keys of its own on Linux
        _ => true,
    })
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Action::Open(page) => PAGES.iter().find(|p| p.0 == page).map_or("", |p| p.2),
            Action::Record => "Start or stop recording",
            Action::ZoomIn => "Zoom in",
            Action::ZoomOut => "Zoom out",
            Action::ZoomReset => "Reset zoom",
            Action::Overlay => "Toggle overlay",
            Action::Quit => "Quit Cinder",
        }
    }

    fn row(self) -> (&'static str, Option<Chord>) {
        ALL.iter().find(|a| a.0 == self).map_or(("", None), |a| (a.1, Chord::parse(a.2)))
    }

    pub fn default(self) -> Option<Chord> {
        self.row().1
    }
}

/// A key with the modifiers held down for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

impl std::fmt::Display for Chord {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(self.key.name())
    }
}

impl Chord {
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts: Vec<&str> = s.split('+').map(str::trim).collect();
        let key = Key::from_name(parts.pop()?)?;
        let mut m = Modifiers::NONE;
        for p in parts {
            match p {
                "Ctrl" => m.ctrl = true,
                "Alt" => m.alt = true,
                "Shift" => m.shift = true,
                _ => return None,
            }
        }
        Some(Self::pressed(key, None, m))
    }

    /// What was pressed, under the one name it has here: a digit's key with Shift is that digit with Shift, whatever
    /// it types, and a sign that takes Shift on some keyboards goes without it (Ctrl and + is Ctrl+Plus on all of them,
    /// and = is the same key without Shift).
    fn pressed(key: Key, physical: Option<Key>, m: Modifiers) -> Self {
        let mut c = Chord { ctrl: m.ctrl || m.command, alt: m.alt, shift: m.shift, key };
        if c.shift && let Some(p) = physical.filter(|p| digit(*p)) {
            c.key = p;
        }
        if c.key == Key::Equals && !c.shift {
            c.key = Key::Plus;
        }
        if matches!(c.key, Key::Plus | Key::Colon | Key::Pipe | Key::Questionmark | Key::Exclamationmark | Key::OpenCurlyBracket | Key::CloseCurlyBracket) {
            c.shift = false;
        }
        c
    }

    /// Why `action` can't have these keys.
    pub fn refused(self, action: Action) -> Option<&'static str> {
        let k = self.key;
        let page = matches!(k, Key::PageUp | Key::PageDown);
        if !(letter(k) || digit(k) || sign(k) || function(k) > 0 || page) {
            return Some("Cinder can't use that key. Try a letter, a digit, a sign or F1 to F24.");
        }
        if self.alt && k == Key::F4 {
            return Some("Alt+F4 closes windows. Try other keys.");
        }
        if self.ctrl && !self.alt && matches!(k, Key::A | Key::C | Key::V | Key::X | Key::Y | Key::Z) {
            return Some("Text fields need those keys to copy, paste and undo. Try other keys.");
        }
        if !self.ctrl && !self.alt && function(k) == 0 {
            return Some("Hold Ctrl or Alt with it. Only F1 to F24 work without.");
        }
        if action == Action::Overlay {
            if k == Key::F12 {
                return Some("Windows keeps F12 for itself. Try other keys.");
            }
            if self.windows().is_none() {
                return Some("The overlay's keybind needs a letter, a digit or F1 to F24.");
            }
        }
        None
    }

    /// Windows' numbers for it: the modifiers (MOD_ALT, MOD_CONTROL, MOD_SHIFT) and the virtual key. None for signs, which
    /// sit on other keys from one keyboard to the next.
    pub fn windows(self) -> Option<(u32, u32)> {
        let vk = match self.key {
            k if letter(k) || digit(k) => k.name().bytes().next()? as u32, // 'A' to 'Z' and '0' to '9' are their own
            Key::PageUp => 0x21,
            Key::PageDown => 0x22,
            k if function(k) > 0 => 0x6F + function(k), // VK_F1 is 0x70
            _ => return None,
        };
        Some((self.alt as u32 | (self.ctrl as u32) << 1 | (self.shift as u32) << 2, vk))
    }
}

fn letter(k: Key) -> bool {
    matches!(k.name().as_bytes(), [b'A'..=b'Z'])
}

fn digit(k: Key) -> bool {
    matches!(k.name().as_bytes(), [b'0'..=b'9'])
}

fn sign(k: Key) -> bool {
    use Key::*;
    matches!(k, Colon | Comma | Backslash | Slash | Pipe | Questionmark | Exclamationmark | OpenBracket | CloseBracket | OpenCurlyBracket | CloseCurlyBracket | Backtick | Minus | Period | Plus | Equals | Semicolon | Quote)
}

/// F1 to F24's number; 0 for any other key.
fn function(k: Key) -> u32 {
    k.name().strip_prefix('F').and_then(|n| n.parse().ok()).filter(|n| (1..=24).contains(n)).unwrap_or(0)
}

fn modifier(k: Key) -> bool {
    use Key::*;
    matches!(k, ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight | SuperLeft | SuperRight | CapsLock | NumLock | ScrollLock | Fn)
}

/// Each keybind with its keys. No two have the same: what the user picked comes before what others come with, and a
/// saved text that isn't keys (somebody edited the file) counts as nothing picked.
pub fn resolve(saved: &Saved) -> Vec<(Action, Option<Chord>)> {
    let picked = |a: Action| match saved.get(a.row().0).map(String::as_str) {
        None => None,
        Some("") => Some(None),
        Some(s) => Chord::parse(s).filter(|c| c.refused(a).is_none()).map(Some),
    };
    let mut out: Vec<(Action, Option<Chord>)> = all().map(|a| (a, None)).collect();
    for from_user in [true, false] {
        for i in 0..out.len() {
            let a = out[i].0;
            let keys = match (picked(a), from_user) {
                (Some(k), true) => k,
                (None, false) => a.default(),
                _ => continue,
            };
            if keys.is_some() && !out.iter().any(|o| o.1 == keys) {
                out[i].1 = keys;
            }
        }
    }
    out
}

pub fn of(saved: &Saved, action: Action) -> Option<Chord> {
    resolve(saved).into_iter().find(|k| k.0 == action)?.1
}

/// The keys as text; empty when there are none.
pub fn text(saved: &Saved, action: Action) -> String {
    of(saved, action).map(|c| c.to_string()).unwrap_or_default()
}

/// " (Ctrl+R)" for the end of a button's hover text; nothing when there are no keys.
pub fn hint(saved: &Saved, action: Action) -> String {
    of(saved, action).map(|c| format!(" ({c})")).unwrap_or_default()
}

/// Gives `action` these keys, or none. The one that had them is left without, and returned.
pub fn assign(saved: &mut Saved, action: Action, keys: Option<Chord>) -> Option<Action> {
    let before = keys.and_then(|_| resolve(saved).into_iter().find(|k| k.1 == keys && k.0 != action)).map(|k| k.0);
    for (a, keys) in before.map(|b| (b, None)).into_iter().chain([(action, keys)]) {
        let (id, default) = a.row();
        if keys == default {
            saved.remove(id);
        } else {
            saved.insert(id.into(), keys.map(|k| k.to_string()).unwrap_or_default());
        }
    }
    before
}

/// Takes the pressed keybinds out of this frame's input, with the letter such a key would also type.
pub fn take(events: &mut Vec<Event>, keys: &[(Action, Option<Chord>)]) -> Vec<Action> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < events.len() {
        let hit = match &events[i] {
            Event::Key { key, physical_key, pressed: true, repeat, modifiers } => {
                let c = Chord::pressed(*key, *physical_key, *modifiers);
                keys.iter().find(|k| k.1 == Some(c)).map(|k| (k.0, *repeat))
            }
            _ => None,
        };
        let Some((action, repeat)) = hit else {
            i += 1;
            continue;
        };
        events.remove(i);
        if matches!(events.get(i), Some(Event::Text(_))) {
            events.remove(i);
        }
        // held down, only zoom goes on: a recording would start and stop
        if !repeat || matches!(action, Action::ZoomIn | Action::ZoomOut) {
            out.push(action);
        }
    }
    out
}

#[derive(PartialEq, Debug)]
pub enum Caught {
    Keys(Chord),
    Cancel,
    /// Ctrl+C, X or V, which arrive as what they do.
    Clipboard,
}

/// While Settings waits for new keys: the ones pressed. Nothing else gets the keyboard then.
pub fn catch(events: &mut Vec<Event>) -> Option<Caught> {
    let mut caught = None;
    events.retain(|e| {
        let new = match e {
            Event::Key { pressed: true, repeat: false, key: Key::Escape, .. } | Event::WindowFocused(false) => Some(Caught::Cancel),
            Event::Key { pressed: true, repeat: false, key, physical_key, modifiers } if !modifier(*key) => Some(Caught::Keys(Chord::pressed(*key, *physical_key, *modifiers))),
            Event::Copy | Event::Cut | Event::Paste(_) => Some(Caught::Clipboard),
            _ => None,
        };
        if caught.is_none() {
            caught = new;
        }
        !matches!(e, Event::Key { pressed: true, .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_))
    });
    caught
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> Chord {
        Chord::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    fn press(key: Key, physical: Option<Key>, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: physical, pressed: true, repeat: false, modifiers }
    }

    const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, shift: true, ..Modifiers::NONE };

    #[test]
    fn every_page_and_keybind_is_listed_once() {
        for (page, ..) in PAGES {
            assert_eq!(ALL.iter().filter(|a| a.0 == Action::Open(page)).count(), 1, "{page:?}");
        }
        for (i, (a, id, keys)) in ALL.iter().enumerate() {
            assert!(!a.name().is_empty() && ALL[..i].iter().all(|b| b.1 != *id && (keys.is_empty() || b.2 != *keys)), "{id}");
            // the ones it comes with are ones it would take, and read as they're written
            if !keys.is_empty() {
                assert_eq!((c(keys).to_string().as_str(), c(keys).refused(*a)), (*keys, None));
            }
        }
    }

    #[test]
    fn keys_survive_the_settings_file() {
        for key in Key::ALL {
            for bits in 0..8 {
                let m = Modifiers { ctrl: bits & 1 != 0, alt: bits & 2 != 0, shift: bits & 4 != 0, ..Modifiers::NONE };
                let k = Chord::pressed(*key, None, m);
                if k.refused(Action::Record).is_none() {
                    assert_eq!(Chord::parse(&k.to_string()), Some(k), "{k}");
                }
            }
        }
        for bad in ["", "Ctrl+", "Ctrl+Example", "Hyper+G", "+", "Ctrl"] {
            assert_eq!(Chord::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_picked_key_moves_and_leaves_the_other_without() {
        let mut s = Saved::new();
        assert_eq!((text(&s, Action::Record), text(&s, Action::Open(Page::Games)), hint(&s, Action::Record)), ("Ctrl+R".into(), String::new(), " (Ctrl+R)".into()));
        assert_eq!(assign(&mut s, Action::Open(Page::Games), Some(c("Ctrl+Shift+G"))), None);
        assert_eq!(assign(&mut s, Action::Open(Page::Games), Some(c("Ctrl+R"))), Some(Action::Record));
        assert_eq!((text(&s, Action::Open(Page::Games)), of(&s, Action::Record), hint(&s, Action::Record)), ("Ctrl+R".into(), None, String::new()));
        // back to what it comes with, which takes it back
        assert_eq!(assign(&mut s, Action::Record, Action::Record.default()), Some(Action::Open(Page::Games)));
        assert!(s.is_empty(), "{s:?}");
        // none at all stays none
        assign(&mut s, Action::Quit, None);
        assert_eq!((of(&s, Action::Quit), s.get("quit").map(String::as_str)), (None, Some("")));
    }

    #[test]
    fn an_edited_file_never_gives_two_the_same_keys() {
        let s: Saved = [("games", "Ctrl+1"), ("health", "Ctrl+1"), ("record", "Example"), ("quit", "Q"), ("not-one-of-ours", "Ctrl+T")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        let keys = resolve(&s);
        let with: Vec<Chord> = keys.iter().filter_map(|k| k.1).collect();
        assert!(with.iter().enumerate().all(|(i, k)| !with[..i].contains(k)), "{keys:?}");
        assert_eq!((text(&s, Action::Open(Page::Games)), of(&s, Action::Open(Page::Health)), of(&s, Action::Open(Page::Overview))), ("Ctrl+1".into(), None, None));
        assert_eq!((text(&s, Action::Record), text(&s, Action::Quit)), ("Ctrl+R".into(), "Ctrl+Q".into()), "not keys, or ones that can't be used: as it comes");
    }

    #[test]
    fn a_key_is_the_same_on_every_keyboard() {
        // + is Shift and = on a US keyboard, a key of its own on a German one and on the number pad
        for (key, physical, m) in [(Key::Plus, Some(Key::Equals), CTRL_SHIFT), (Key::Equals, Some(Key::Equals), Modifiers::CTRL), (Key::Plus, Some(Key::CloseBracket), Modifiers::CTRL), (Key::Plus, Some(Key::Plus), Modifiers::COMMAND)] {
            assert_eq!(Chord::pressed(key, physical, m), c("Ctrl+Plus"));
        }
        // Shift and 1 types !, and on a German keyboard Shift and 7 types /
        assert_eq!(Chord::pressed(Key::Exclamationmark, Some(Key::Num1), CTRL_SHIFT), c("Ctrl+Shift+1"));
        assert_eq!(Chord::pressed(Key::Slash, Some(Key::Num7), CTRL_SHIFT), c("Ctrl+Shift+7"));
    }

    #[test]
    fn only_the_exact_keys_count() {
        let keys = resolve(&Saved::new());
        let mut ev = vec![press(Key::R, None, CTRL_SHIFT), press(Key::R, None, Modifiers::NONE), press(Key::R, None, Modifiers::CTRL), Event::Text("r".into()), Event::Text("x".into())];
        assert_eq!(take(&mut ev, &keys), [Action::Record]);
        assert_eq!(ev, [press(Key::R, None, CTRL_SHIFT), press(Key::R, None, Modifiers::NONE), Event::Text("x".into())]);
        // held down
        let held = |key| Event::Key { key, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::CTRL };
        assert_eq!(take(&mut vec![held(Key::R), held(Key::Plus)], &keys), [Action::ZoomIn]);
    }

    #[test]
    fn new_keys_are_caught_and_go_nowhere_else() {
        let mut ev = vec![press(Key::ControlLeft, None, Modifiers::CTRL), press(Key::Q, None, Modifiers::CTRL), Event::Text("q".into())];
        assert_eq!((catch(&mut ev), ev.len()), (Some(Caught::Keys(c("Ctrl+Q"))), 0));
        assert_eq!(catch(&mut vec![press(Key::ShiftLeft, None, Modifiers::SHIFT)]), None);
        assert_eq!(catch(&mut vec![press(Key::Escape, None, Modifiers::NONE)]), Some(Caught::Cancel));
        assert_eq!(catch(&mut vec![Event::Copy]), Some(Caught::Clipboard));
    }

    #[test]
    fn keys_that_would_get_in_the_way_are_refused() {
        for bad in ["G", "Shift+G", "Ctrl+C", "Ctrl+Shift+Z", "Alt+F4", "Ctrl+Enter", "Ctrl+Left", "PageUp"] {
            assert!(c(bad).refused(Action::Record).is_some(), "{bad}");
        }
        for good in ["Ctrl+G", "Alt+G", "F5", "Shift+F5", "Ctrl+Alt+C", "Ctrl+PageUp", "Ctrl+Slash", "F12"] {
            assert_eq!(c(good).refused(Action::Record), None, "{good}");
        }
        assert!(c("F12").refused(Action::Overlay).is_some() && c("Ctrl+Slash").refused(Action::Overlay).is_some());
        // Windows' numbers: MOD_ALT 1, MOD_CONTROL 2, MOD_SHIFT 4; VK_F9 0x78
        assert_eq!((c("Alt+Shift+F9").windows(), c("Ctrl+K").windows(), c("Ctrl+Alt+7").windows()), (Some((5, 0x78)), Some((2, 0x4B)), Some((3, 0x37))));
    }
}
