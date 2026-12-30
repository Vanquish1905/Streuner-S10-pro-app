//! Everything the user configures, stored as one JSON file plus an `assets` folder.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::protocol::{KEYS, STRIP};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Action {
    pub kind: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub p: Map<String, Value>,
}

impl Action {
    pub fn is_none(&self) -> bool {
        self.kind.is_empty()
    }
    pub fn str(&self, k: &str) -> &str {
        self.p.get(k).and_then(Value::as_str).unwrap_or("")
    }
    pub fn num(&self, k: &str, default: f64) -> f64 {
        match self.p.get(k) {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(default),
            Some(Value::String(s)) => s.trim().parse().unwrap_or(default),
            _ => default,
        }
    }
    pub fn bool(&self, k: &str) -> bool {
        self.p.get(k).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn action(&self, k: &str) -> Action {
        self.p.get(k).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
    }
    pub fn steps(&self) -> Vec<Action> {
        self.p.get("steps").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
    }
    /// Visits this action and everything nested in it.
    pub fn walk(&self, f: &mut impl FnMut(&Action)) {
        f(self);
        for s in self.steps() {
            s.walk(f);
        }
        for k in ["a", "b"] {
            let n = self.action(k);
            if !n.kind.is_empty() {
                n.walk(f);
            }
        }
    }
}

/// One LCD key or touch strip segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tile {
    pub title: String,
    pub title_pos: String,
    pub title_size: u32,
    pub title_color: String,
    pub bg: String,
    /// `lucide:name`, `brand:name` or `file:name-in-assets`; empty = icon of the action.
    pub icon: String,
    /// The app picked the icon (program or website logo), so it may replace it again.
    pub icon_auto: bool,
    /// Shown while the action is "on" (muted, live, ...).
    pub icon_on: String,
    pub icon_color: String,
    pub icon_scale: u32,
    pub press: Action,
    /// Runs instead of `press` when the key is held for half a second.
    pub hold: Action,
}

impl Default for Tile {
    fn default() -> Self {
        Self {
            title: String::new(),
            title_pos: "bottom".into(),
            title_size: 16,
            title_color: "#ffffff".into(),
            bg: "#16181d".into(),
            icon: String::new(),
            icon_auto: false,
            icon_on: String::new(),
            icon_color: String::new(),
            icon_scale: 100,
            press: Action::default(),
            hold: Action::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dial {
    pub left: Action,
    pub right: Action,
    pub press: Action,
    /// Runs when the knob is held down without turning it.
    #[serde(skip_serializing_if = "Action::is_none")]
    pub hold: Action,
    /// Turning while the knob is held down.
    #[serde(skip_serializing_if = "Action::is_none")]
    pub push_left: Action,
    #[serde(skip_serializing_if = "Action::is_none")]
    pub push_right: Action,
    /// Shown on the touch strip while turning. Empty = name of the action.
    pub name: String,
    /// How many times a turn counts.
    pub speed: u32,
    /// Quick turns count more.
    pub accel: bool,
    /// Further functions for turning, chosen with "Switch knob function".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Turn>,
}

/// Another function of a knob.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Turn {
    pub name: String,
    pub left: Action,
    pub right: Action,
}

/// Where a picture sits on the panel. Kept in front of its name: `view:x,y,zoom|file:...`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// The point of the picture in the middle of the panel; 0 is its left or top edge, 1 the other one.
    pub x: f64,
    pub y: f64,
    /// At 1 the picture just fills the panel.
    pub zoom: f64,
}

impl Default for View {
    fn default() -> Self {
        Self { x: 0.5, y: 0.5, zoom: 1.0 }
    }
}

/// A name as (its view including the `|`, the picture itself).
pub fn cut_view(name: &str) -> (&str, &str) {
    match name.find('|') {
        Some(i) if name.starts_with("view:") => name.split_at(i + 1),
        _ => ("", name),
    }
}

impl View {
    pub fn of(name: &str) -> Self {
        let v: Vec<f64> = cut_view(name).0.trim_start_matches("view:").trim_end_matches('|').split(',').filter_map(|n| n.parse().ok()).collect();
        match v[..] {
            [x, y, zoom] if v.iter().all(|n| n.is_finite()) => Self { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0), zoom: zoom.clamp(0.05, 20.0) },
            _ => Self::default(),
        }
    }
}

impl Page {
    pub fn backgrounds(&self) -> Vec<&String> {
        std::iter::once(&self.wallpaper).chain(&self.wallpapers).filter(|w| !w.is_empty()).collect()
    }
}

impl Dial {
    pub fn actions(&self) -> impl Iterator<Item = &Action> {
        [&self.left, &self.right, &self.press, &self.hold, &self.push_left, &self.push_right]
            .into_iter().chain(self.more.iter().flat_map(|t| [&t.left, &t.right]))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub id: String,
    pub name: String,
    /// Set for folders: the page that "back" returns to.
    pub parent: Option<String>,
    pub keys: Vec<Option<Tile>>,
    pub strip: Vec<Option<Tile>>,
    pub dials: Vec<Dial>,
    /// Picture behind all keys of this page.
    pub wallpaper: String,
    /// More of them, to switch between with a key or knob.
    pub wallpapers: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Switch to this profile while one of these programs is in front.
    pub apps: Vec<String>,
    pub pages: Vec<Page>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screen {
    /// `picture`, `clock`, `boot` (the device's own boot picture), `off` or `none`.
    pub mode: String,
    pub picture: String,
}

impl Default for Screen {
    fn default() -> Self {
        Self { mode: "none".into(), picture: String::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub brightness: u8,
    pub led_on: bool,
    pub led_color: String,
    pub lock: Screen,
    /// Ignore the keys while the PC is locked.
    pub lock_input: bool,
    pub idle: Screen,
    pub idle_minutes: u32,
    pub boot_picture: String,
    /// Send full-device pictures as one image. Only some firmwares support it.
    pub seamless: bool,
    /// Pictures a second of videos behind the keys.
    pub video_fps: u32,
    /// How much darker a video is behind a key, in percent.
    pub video_dim: u32,
    /// Volume of the soundboard in percent, up to 200.
    pub sound_volume: u32,
    /// Where sounds play as well, so others hear them. "virtual" = our own microphone on Linux.
    pub sound_out: String,
    pub swipe_pages: bool,
    pub swipe_invert: bool,
    pub auto_profile: bool,
    pub auto_update: bool,
    pub obs_enabled: bool,
    pub obs_host: String,
    pub obs_port: u16,
    /// Show on the touch strip what a knob does while it is turned.
    pub knob_display: bool,
    pub ha_url: String,
    /// The profile whose key names Minecraft shows. Empty = not used.
    pub mc_profile: String,
    pub theme: String,
    pub onboarded: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            brightness: 70,
            led_on: false,
            led_color: "#5b8cff".into(),
            lock: Screen::default(),
            lock_input: true,
            idle: Screen::default(),
            idle_minutes: 10,
            boot_picture: String::new(),
            seamless: false,
            video_fps: 15,
            video_dim: 25,
            sound_volume: 100,
            sound_out: String::new(),
            swipe_pages: true,
            swipe_invert: false,
            auto_profile: true,
            auto_update: true,
            obs_enabled: false,
            obs_host: "127.0.0.1".into(),
            obs_port: 4455,
            knob_display: true,
            ha_url: String::new(),
            mc_profile: String::new(),
            theme: "dark".into(),
            onboarded: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub settings: Settings,
    pub profiles: Vec<Profile>,
    pub active_profile: String,
    /// Sounds the user added to the soundboard.
    pub sounds: Vec<Sound>,
    /// Favourite sounds, own and ready-made ones.
    pub sound_favs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    /// "file:" and its name in the assets.
    pub file: String,
    pub name: String,
    pub icon: String,
    /// In percent, up to 200.
    pub volume: u32,
    /// Where it starts and ends in seconds; an end of 0 means all of it.
    pub start: f32,
    pub end: f32,
    pub secs: f32,
}

impl Default for Sound {
    fn default() -> Self {
        Self { file: String::new(), name: String::new(), icon: String::new(), volume: 100, start: 0.0, end: 0.0, secs: 0.0 }
    }
}

/// Kept in a separate file that is never sent to the GUI or exported.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Secrets {
    pub obs_password: String,
    pub github_token: String,
    pub ha_token: String,
}

pub fn act(kind: &str, p: Value) -> Action {
    Action { kind: kind.into(), p: p.as_object().cloned().unwrap_or_default() }
}

fn read(b: &[u8]) -> serde_json::Result<Config> {
    let mut v: Value = serde_json::from_slice(b)?;
    modernize(&mut v);
    serde_json::from_value(v)
}

/// Turns actions of older versions into what replaced them, also inside multi actions.
pub fn modernize(v: &mut Value) {
    match v {
        Value::Array(l) => l.iter_mut().for_each(modernize),
        Value::Object(m) => {
            match m.get("kind").and_then(Value::as_str) {
                Some("discord.input") => {
                    let p = m.get("p").cloned().unwrap_or_default();
                    let n = p["value"].as_f64().unwrap_or(5.0);
                    let (kind, k) = match p["mode"].as_str() {
                        Some("down") => ("mic.down", "step"),
                        Some("set") => ("mic.set", "value"),
                        _ => ("mic.up", "step"),
                    };
                    m.insert("kind".into(), kind.into());
                    m.insert("p".into(), serde_json::json!({k: n}));
                }
                // Only folders were possible.
                Some("sound.random") if m.get("p").is_some_and(|p| p["from"].is_null()) => {
                    m["p"]["from"] = "folder".into();
                }
                // Discord has no keybind for this.
                Some("discord.noise") => {
                    m.insert("kind".into(), "".into());
                }
                _ => {}
            }
            m.values_mut().for_each(modernize);
        }
        _ => {}
    }
}

impl Config {
    /// Repairs anything a hand-edited or older file may be missing.
    pub fn normalize(&mut self) {
        if self.profiles.is_empty() {
            self.profiles.push(starter_profile());
        }
        for prof in &mut self.profiles {
            if prof.pages.is_empty() {
                prof.pages.push(Page { id: "home".into(), name: "Home".into(), ..Default::default() });
            }
            let ids: Vec<String> = prof.pages.iter().map(|p| p.id.clone()).collect();
            for page in &mut prof.pages {
                page.keys.resize(KEYS, None);
                page.strip.resize(STRIP, None);
                page.dials.resize(STRIP, Dial::default());
                if page.parent.as_ref().is_some_and(|p| !ids.contains(p) || *p == page.id) {
                    page.parent = None;
                }
            }
            if prof.pages.iter().all(|p| p.parent.is_some()) {
                prof.pages[0].parent = None;
            }
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile) {
            self.active_profile = self.profiles[0].id.clone();
        }
        self.settings.brightness = self.settings.brightness.min(100);
        self.settings.idle_minutes = self.settings.idle_minutes.max(1);
    }

    pub fn uses(&self, prefix: &str) -> bool {
        let mut found = false;
        let mut f = |a: &Action| found |= a.kind.starts_with(prefix);
        for page in self.profiles.iter().flat_map(|p| &p.pages) {
            for t in page.keys.iter().chain(&page.strip).flatten() {
                t.press.walk(&mut f);
                t.hold.walk(&mut f);
            }
            for d in &page.dials {
                for a in d.actions() {
                    a.walk(&mut f);
                }
            }
        }
        found
    }
}

fn starter_profile() -> Profile {
    use serde_json::json;
    let t = |kind: &str, title: &str, p: Value| {
        Some(Tile { title: title.into(), press: act(kind, p), ..Default::default() })
    };
    let dial = |l: Action, r: Action, p: Action| Dial { left: l, right: r, press: p, ..Default::default() };
    let step = |kind: &str| act(kind, json!({"step": 2}));
    Profile {
        id: "main".into(),
        name: "Main".into(),
        apps: vec![],
        pages: vec![Page {
            id: "home".into(),
            name: "Home".into(),
            keys: vec![
                t("mic.mute", "Mic", json!({"mode": "toggle"})),
                t("vol.mute", "Sound", json!({"mode": "toggle"})),
                t("media.prev", "", json!({})),
                t("media.play", "", json!({})),
                t("media.next", "", json!({})),
                t("web.open", "YouTube", json!({"url": "https://www.youtube.com"}))
                    .map(|t| Tile { icon: "brand:youtube".into(), icon_auto: true, ..t }),
                t("sys.files", "Files", json!({})),
                t("sys.screenshot", "Screenshot", json!({})),
                t("info.clock", "", json!({"seconds": false})),
                t("sys.lock", "Lock", json!({})),
            ],
            strip: vec![
                t("info.volume", "Volume", json!({})),
                t("info.mic", "Mic", json!({})),
                t("info.cpu", "CPU", json!({})),
                t("info.ram", "Memory", json!({})),
            ],
            dials: vec![
                dial(step("vol.down"), step("vol.up"), act("vol.mute", json!({"mode": "toggle"}))),
                dial(step("mic.down"), step("mic.up"), act("mic.mute", json!({"mode": "toggle"}))),
                dial(
                    act("deck.brightness", json!({"mode": "down", "value": 5})),
                    act("deck.brightness", json!({"mode": "up", "value": 5})),
                    act("deck.sleep", json!({})),
                ),
                dial(act("page.prev", json!({})), act("page.next", json!({})), act("page.first", json!({}))),
            ],
            ..Default::default()
        }],
    }
}

/// Where everything lives on disk.
#[derive(Clone)]
pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(dir.join("assets"))?;
        Ok(Self { dir })
    }

    pub fn load(&self) -> Config {
        let path = self.dir.join("config.json");
        let mut cfg = match fs::read(&path) {
            Ok(b) => read(&b).unwrap_or_else(|e| {
                // Never lose a broken file: keep it next to the new one.
                eprintln!("config.json is damaged ({e}), starting fresh");
                let _ = fs::rename(&path, self.dir.join("config.damaged.json"));
                Config::default()
            }),
            Err(_) => Config::default(),
        };
        cfg.normalize();
        cfg
    }

    pub fn save(&self, cfg: &Config) -> io::Result<()> {
        write_atomic(&self.dir.join("config.json"), &serde_json::to_vec_pretty(cfg)?, false)
    }

    pub fn secrets(&self) -> Secrets {
        let Ok(b) = fs::read_to_string(self.dir.join("secrets.json")) else { return Secrets::default() };
        let s = serde_json::from_str(&b).unwrap_or_default();
        if b.contains("\"discord_") {
            let _ = self.save_secrets(&s); // forget the logins of older versions
        }
        s
    }

    pub fn save_secrets(&self, s: &Secrets) -> io::Result<()> {
        write_atomic(&self.dir.join("secrets.json"), &serde_json::to_vec_pretty(s)?, true)
    }

    /// Path of an asset. Rejects anything that is not a plain file name.
    pub fn asset(&self, name: &str) -> Option<PathBuf> {
        let ok = !name.is_empty()
            && !name.starts_with('.')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        ok.then(|| self.dir.join("assets").join(name))
    }

    /// Stores bytes under their hash, so the same picture is only kept once.
    pub fn add_asset(&self, data: &[u8], ext: &str) -> io::Result<String> {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(data);
        let name = format!("{}.{ext}", hex(&hash[..12]));
        let path = self.dir.join("assets").join(&name);
        if !path.exists() {
            write_atomic(&path, data, false)?;
        }
        Ok(name)
    }

    /// Moves a finished file into the assets, under its hash.
    pub fn adopt(&self, from: &Path, ext: &str) -> io::Result<String> {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        io::copy(&mut fs::File::open(from)?, &mut h)?;
        let name = format!("{}.{ext}", hex(&h.finalize()[..12]));
        fs::rename(from, self.dir.join("assets").join(&name))?;
        Ok(name)
    }

    /// Deletes pictures nothing refers to any more.
    pub fn sweep_assets(&self, cfg: &Config) {
        let text = serde_json::to_string(cfg).unwrap_or_default();
        for e in fs::read_dir(self.dir.join("assets")).into_iter().flatten().flatten() {
            if !e.file_name().to_str().is_some_and(|n| text.contains(n)) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn write_atomic(path: &Path, data: &[u8], private: bool) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut f = o.open(&tmp)?;
    io::Write::write_all(&mut f, data)?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(n: &str) -> Store {
        let d = std::env::temp_dir().join(format!("s10-test-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        Store::new(d).unwrap()
    }

    #[test]
    fn roundtrip_and_repair() {
        let s = store("cfg");
        let mut c = s.load();
        assert_eq!(c.profiles[0].pages[0].keys.len(), KEYS);
        c.profiles[0].pages[0].parent = Some("gone".into());
        c.active_profile = "gone".into();
        s.save(&c).unwrap();
        let c = s.load();
        assert_eq!(c.active_profile, "main");
        assert_eq!(c.profiles[0].pages[0].parent, None);
        fs::write(s.dir.join("config.json"), "{oops").unwrap();
        assert_eq!(s.load().profiles.len(), 1);
        assert!(s.dir.join("config.damaged.json").exists());
        fs::remove_dir_all(s.dir).unwrap();
    }

    #[test]
    fn assets() {
        let s = store("assets");
        let a = s.add_asset(b"one", "png").unwrap();
        let b = s.add_asset(b"two", "png").unwrap();
        assert_eq!(s.add_asset(b"one", "png").unwrap(), a);
        for bad in ["../x", "a/b", "", ".x", "a\\b"] {
            assert!(s.asset(bad).is_none(), "{bad}");
        }
        let mut c = Config::default();
        c.settings.lock.picture = format!("file:{a}");
        s.sweep_assets(&c);
        assert!(s.asset(&a).unwrap().exists());
        assert!(!s.asset(&b).unwrap().exists());
        fs::remove_dir_all(s.dir).unwrap();
    }

    #[test]
    fn finds_nested_actions() {
        let mut c = Config::default();
        c.normalize();
        assert!(!c.uses("obs."));
        c.profiles[0].pages[0].dials[0].press = act(
            "flow.multi",
            serde_json::json!({"steps": [{"kind": "flow.toggle", "p": {"a": {"kind": "obs.record"}}}]}),
        );
        assert!(c.uses("obs."));
    }

    #[test]
    fn older_discord_actions_become_ones_that_need_no_login() {
        let c = read(br#"{"settings":{"discord_enabled":true,"discord_client_id":"1"},"profiles":[{"id":"p","pages":[{"id":"g","keys":[
            {"press":{"kind":"flow.multi","p":{"steps":[{"kind":"discord.input","p":{"mode":"down","value":7}}]}}},
            {"press":{"kind":"discord.noise"}},{"press":{"kind":"discord.mute"}}]}]}]}"#).unwrap();
        let k = &c.profiles[0].pages[0].keys;
        assert_eq!(k[0].as_ref().unwrap().press.p["steps"][0], serde_json::json!({"kind": "mic.down", "p": {"step": 7.0}}));
        assert_eq!((k[1].as_ref().unwrap().press.kind.as_str(), k[2].as_ref().unwrap().press.kind.as_str()), ("", "discord.mute"));
    }
}
