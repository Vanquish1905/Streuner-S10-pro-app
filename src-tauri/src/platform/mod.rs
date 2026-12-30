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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Browser {
    pub id: String,
    pub name: String,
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

/// A song or video. Times are in seconds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    /// Where the picture is, or anything that differs between pictures.
    pub cover: String,
    pub at: f64,
    /// 0 if unknown, for example for radio.
    pub length: f64,
    pub playing: bool,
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
    tap_for(shortcut, 25)
}

/// Games read the keyboard once per picture, so they need keys to stay down a little longer.
pub fn tap_for(shortcut: &str, ms: u64) -> Res {
    press(shortcut, true)?;
    std::thread::sleep(std::time::Duration::from_millis(ms));
    press(shortcut, false)
}

/// Like `codes`, but turns characters ("Char5b" is "[") into the keys that type them on this keyboard.
/// Programs such as GIMP and Photoshop look for the character, which sits elsewhere on every layout.
fn resolve(shortcut: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for c in codes(shortcut) {
        match character(c) {
            Some(ch) => v.extend(char_keys(ch).or_else(|| us_keys(ch)).unwrap_or_else(|| vec![c.into()])),
            None => v.push(c.into()),
        }
    }
    v
}

pub fn mouse_click(button: &str) -> Res {
    let (b, n) = if button == "double" { ("left", 2) } else { (button, 1) };
    for _ in 0..n {
        mouse_button(b, true)?;
        std::thread::sleep(std::time::Duration::from_millis(20));
        mouse_button(b, false)?;
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Ok(())
}

/// How a browser is told to open a private window. `name` is its file or start command.
fn private_flag(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    [
        (&["msedge", "microsoft-edge", "microsoft.edge"][..], "--inprivate"),
        (&["firefox", "librewolf", "waterfox", "floorp", "zen", "palemoon", "mullvad", "icecat"], "-private-window"),
        (&["chrome", "chromium", "brave", "vivaldi", "thorium", "helium", "yandex", "ungoogled"], "--incognito"),
        (&["opera"], "--private"),
        (&["epiphany"], "--incognito-mode"),
        (&["falkon"], "--private-browsing"),
    ].into_iter().find(|b| b.0.iter().any(|n| name.contains(n))).map(|b| b.1)
}

const NO_BROWSER: &str = "The browser of this key is no longer installed";
const NO_PRIVATE: &str = "This browser can't be told to open a private window. This works with Chrome, Edge, Firefox, Brave, Opera, Vivaldi and similar browsers.";

/// A window: its number and what its program is called, lower case.
pub type Window = (u64, Vec<String>);

/// Starts something and brings its window to the front. Without this, systems tend to open windows behind the one
/// in use, because the start comes from a program in the background.
pub fn in_front(names: Vec<String>, start: impl FnOnce() -> Res) -> Res {
    use std::{sync::atomic::{AtomicU32, Ordering::Relaxed}, time::{Duration, Instant}};
    static LAST: AtomicU32 = AtomicU32::new(0);
    let me = LAST.fetch_add(1, Relaxed) + 1;
    allow_front();
    let before = windows();
    let was = front_window();
    start()?;
    std::thread::spawn(move || {
        let begin = Instant::now();
        let mut end = begin + Duration::from_secs(12);
        let mut raised: Vec<u64> = vec![];
        // Something started later is more important.
        while Instant::now() < end && LAST.load(Relaxed) == me {
            std::thread::sleep(Duration::from_millis(150));
            let front = front_window();
            if !raised.is_empty() && front != was && front.is_some_and(|f| !raised.contains(&f)) && !fresh(&before, &windows(), front) {
                return; // the user went on to another window
            }
            let old = raised.is_empty() && begin.elapsed() > Duration::from_millis(1500);
            if let Some(w) = pick(&before, &windows(), &names, &raised, old) {
                if front != Some(w) {
                    raise(w);
                }
                if raised.is_empty() {
                    end = Instant::now() + Duration::from_secs(6); // the real window may follow a start picture
                }
                raised.push(w);
            }
        }
    });
    Ok(())
}

fn fresh(before: &[Window], now: &[Window], w: Option<u64>) -> bool {
    now.iter().any(|x| Some(x.0) == w) && !before.iter().any(|x| Some(x.0) == w)
}

/// The window to bring to the front: a new one, or (with `old`) one that the program already had.
fn pick(before: &[Window], now: &[Window], names: &[String], raised: &[u64], old: bool) -> Option<u64> {
    let ours = |w: &&Window| w.1.iter().any(|a| names.iter().any(|b| {
        a == b || a.len() > 3 && b.len() > 3 && (a.contains(b.as_str()) || b.contains(a.as_str()))
    }));
    let new: Vec<&Window> = now.iter().filter(|w| !raised.contains(&w.0) && !before.iter().any(|b| b.0 == w.0)).collect();
    new.iter().copied().find(|w| ours(w))
        // Programs often have a different name than their file, so the first new window counts as well.
        .or(new.first().copied().filter(|_| raised.is_empty()))
        .or_else(|| now.iter().filter(|_| old).find(ours))
        .map(|w| w.0)
}

fn character(code: &str) -> Option<char> {
    code.strip_prefix("Char").and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32)
}

/// Where a character is on a US keyboard, in case the system doesn't tell.
fn us_keys(c: char) -> Option<Vec<String>> {
    let (code, shift) = match c {
        '[' => ("BracketLeft", false), ']' => ("BracketRight", false), '{' => ("BracketLeft", true),
        '}' => ("BracketRight", true), '<' => ("Comma", true), '>' => ("Period", true), '\\' => ("Backslash", false),
        '/' => ("Slash", false), ',' => ("Comma", false), '.' => ("Period", false), '-' => ("Minus", false),
        '+' => ("Equal", true), '=' => ("Equal", false), ';' => ("Semicolon", false), '`' => ("Backquote", false),
        _ => return None,
    };
    Some(shift.then_some("ShiftLeft").into_iter().chain([code]).map(String::from).collect())
}

/// Text of a tile in at most `rows` lines of about `cols` letters.
pub fn lines(s: &str, cols: usize, rows: usize) -> String {
    let mut out: Vec<String> = vec![String::new()];
    for w in s.split_whitespace() {
        let last = out.last_mut().unwrap();
        if last.is_empty() {
            *last = w.into();
        } else if last.chars().count() + w.chars().count() < cols {
            last.push(' ');
            last.push_str(w);
        } else {
            out.push(w.into());
        }
    }
    let cut = out.len() > rows;
    out.truncate(rows);
    for l in &mut out {
        if l.chars().count() > cols + 2 {
            *l = l.chars().take(cols + 1).chain(['…']).collect();
        }
    }
    if cut {
        out.last_mut().unwrap().push('…');
    }
    out.join("\n")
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
    fn browsers_with_private_windows() {
        let f = |n| private_flag(n);
        assert_eq!(f("C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"), Some("--incognito"));
        assert_eq!(f("msedge.exe"), Some("--inprivate"));
        assert_eq!(f("/usr/bin/flatpak run --command=firefox org.mozilla.firefox"), Some("-private-window"));
        assert_eq!(f("opera.exe"), Some("--private"));
        assert_eq!(f("notepad.exe"), None);
    }

    #[test]
    fn the_right_window_comes_to_the_front() {
        let w = |id, name: &str| (id, vec![name.to_string()]);
        let names = ["firefox".to_string()];
        let before = [w(1, "code"), w(2, "firefox")];
        assert_eq!(pick(&before, &before, &names, &[], false), None, "wait for a new window first");
        assert_eq!(pick(&before, &before, &names, &[], true), Some(2), "it was already open");
        let now = [w(1, "code"), w(2, "firefox"), w(3, "popup"), w(4, "org.mozilla.firefox")];
        assert_eq!(pick(&before, &now, &names, &[], false), Some(4));
        assert_eq!(pick(&before, &now, &names, &[4], false), None, "only once");
        assert_eq!(pick(&before, &now, &[], &[], false), Some(3));
        assert_eq!(pick(&before, &before, &[], &[], true), None);
    }

    #[test]
    fn characters_become_keys() {
        assert_eq!(character("Char5b"), Some('['));
        assert_eq!(character("KeyA"), None);
        assert_eq!(us_keys('{').unwrap(), ["ShiftLeft", "BracketLeft"]);
        let keys = resolve("ControlLeft+Char5d|Ctrl+]");
        assert_eq!(keys[0], "ControlLeft");
        assert!(keys[1..].iter().all(|k| has_key(k)), "{keys:?}");
    }

    #[test]
    fn long_texts_are_cut() {
        assert_eq!(lines("Never Gonna Give You Up", 10, 2), "Never\nGonna Give…");
        assert_eq!(lines("short", 10, 2), "short");
    }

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
            .chain((1..=8).map(|d| format!("Own{d}")))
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
