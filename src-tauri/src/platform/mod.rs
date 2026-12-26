//! Everything that differs between Windows and Linux. Both modules expose the same functions.

use serde::Serialize;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;

pub type Res<T = ()> = Result<T, String>;

#[derive(Debug, Clone, Serialize)]
pub struct App {
    pub id: String,
    pub name: String,
    /// Program name without extension, lower case.
    pub exe: String,
    pub suggested: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub default: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Level {
    /// 0.0 ..= 1.0
    pub volume: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum Change {
    Add(f32),
    Set(f32),
    Mute(Option<bool>),
}

impl Change {
    pub fn volume(self, now: f32) -> Option<f32> {
        match self {
            Change::Add(d) => Some((now + d).clamp(0.0, 1.0)),
            Change::Set(v) => Some(v.clamp(0.0, 1.0)),
            Change::Mute(_) => None,
        }
    }
}

/// `KeyboardEvent.code` names of a stored shortcut ("ControlLeft+KeyM|Ctrl+M").
pub fn codes(shortcut: &str) -> Vec<&str> {
    shortcut.split('|').next().unwrap_or("").split('+').filter(|s| !s.is_empty()).collect()
}

pub fn tap(shortcut: &str) -> Res {
    press(shortcut, true)?;
    std::thread::sleep(std::time::Duration::from_millis(25));
    press(shortcut, false)
}

const KNOWN: &[&str] = &[
    "chrome", "firefox", "msedge", "brave", "opera", "vivaldi", "discord", "spotify", "steam", "obs", "obs64",
    "code", "vesktop", "telegram", "whatsapp", "slack", "teams", "thunderbird", "outlook", "vlc", "gimp",
    "blender", "krita", "epicgameslauncher", "lutris", "heroic", "notepad", "terminal", "konsole",
];

/// Marks well-known and currently running programs, and sorts them to the top.
pub fn rank(mut apps: Vec<App>, running: &std::collections::HashSet<String>) -> Vec<App> {
    for a in &mut apps {
        let name = a.name.to_lowercase();
        a.suggested = (a.exe.len() > 2 && running.contains(&a.exe))
            || KNOWN.contains(&a.exe.as_str())
            || KNOWN.iter().any(|k| name.split([' ', '-']).any(|w| w == *k));
    }
    apps.sort_by_cached_key(|a| (!a.suggested, a.name.to_lowercase()));
    apps.dedup_by(|a, b| a.name == b.name && a.exe == b.exe);
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_codes() {
        assert_eq!(codes("ControlLeft+ShiftLeft+KeyM|Ctrl+Shift+M"), ["ControlLeft", "ShiftLeft", "KeyM"]);
        assert_eq!(codes("NumpadAdd|Num ++"), ["NumpadAdd"]);
        assert!(codes("").is_empty());
    }

    #[test]
    fn ranking() {
        let app = |n: &str, e: &str| App { id: n.into(), name: n.into(), exe: e.into(), suggested: false };
        let r = rank(
            vec![app("Alpha", "alpha"), app("Zed", "zed"), app("Discord", "discord")],
            &["zed".to_string()].into(),
        );
        assert_eq!(r.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Discord", "Zed", "Alpha"]);
    }

    #[test]
    fn volume_changes_stay_in_range() {
        assert_eq!(Change::Add(0.5).volume(0.9), Some(1.0));
        assert_eq!(Change::Add(-0.5).volume(0.1), Some(0.0));
        assert_eq!(Change::Mute(None).volume(0.1), None);
    }

    /// Every key the GUI can record must exist on this platform.
    #[test]
    fn all_common_keys_are_mapped() {
        for c in ('A'..='Z').map(|c| format!("Key{c}"))
            .chain((0..=9).map(|d| format!("Digit{d}")))
            .chain((0..=9).map(|d| format!("Numpad{d}")))
            .chain((1..=24).map(|d| format!("F{d}")))
            .chain("Escape Tab CapsLock Space Enter Backspace Delete Insert Home End PageUp PageDown ArrowUp ArrowDown \
                    ArrowLeft ArrowRight ShiftLeft ShiftRight ControlLeft ControlRight AltLeft AltRight MetaLeft \
                    MetaRight ContextMenu PrintScreen ScrollLock Pause NumLock NumpadAdd NumpadSubtract \
                    NumpadMultiply NumpadDivide NumpadDecimal NumpadEnter Minus Equal BracketLeft BracketRight \
                    Backslash IntlBackslash Semicolon Quote Backquote Comma Period Slash MediaPlayPause \
                    MediaTrackNext MediaTrackPrevious MediaStop AudioVolumeUp AudioVolumeDown AudioVolumeMute"
                .split_whitespace().map(String::from))
        {
            assert!(has_key(&c), "{c}");
        }
    }
}
