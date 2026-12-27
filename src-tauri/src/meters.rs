//! Volume and loudness of every program that plays sound. Only looks while the deck shows any of it.

use std::{
    collections::HashMap,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use crate::{
    config::Action,
    hub::{Shared, Status},
    platform::{self as os, Level},
    render::{self, Pic},
};

/// Loudness goes from 0 to this, so that a tile is only redrawn when it looks different.
pub const STEPS: u8 = 16;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppSound {
    /// Lower case, without extension. The first one is the program itself.
    pub names: Vec<String>,
    pub level: Level,
    pub loud: u8,
    pub logo: Option<Pic>,
}

impl AppSound {
    pub fn title(&self) -> String {
        let n = self.names.first().map(String::as_str).unwrap_or("");
        match n {
            "msedge" => "Edge".into(),
            "obs" | "obs64" => "OBS".into(),
            "vlc" => "VLC".into(),
            "webrtc voiceengine" => "Discord".into(),
            _ => n.chars().take(1).flat_map(char::to_uppercase).chain(n.chars().skip(1)).collect(),
        }
    }
}

/// Discord goes by several names in the list of programs that play sound.
pub const DISCORD: [&str; 5] = ["discord", "discordcanary", "discordptb", "vesktop", "webrtc voiceengine"];

pub fn plain(name: &str) -> String {
    name.trim().to_lowercase().trim_end_matches(".exe").to_string()
}

fn is(names: &[String], want: &str) -> bool {
    let want = plain(want);
    names.contains(&want) || want == "discord" && names.iter().any(|n| DISCORD.contains(&n.as_str()))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Out,
    Mic,
    App(String),
}

/// What the visible page needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Want {
    pub apps: bool,
    pub front: bool,
    pub out: bool,
    pub mic: bool,
    pub loud_front: bool,
    pub loud_apps: Vec<String>,
    pub loud_slots: Vec<usize>,
}

impl Want {
    pub fn add(&mut self, a: &Action, shown: bool) {
        let meter = shown && a.p.get("meter").and_then(|v| v.as_bool()).unwrap_or(true);
        match a.kind.as_str() {
            "info.app_volume" | "vol.app" | "discord.output" => {
                self.apps = true;
                if meter && a.kind == "info.app_volume" {
                    self.loud_apps.push(a.str("app").into());
                }
            }
            "info.front_volume" | "vol.front" => {
                (self.apps, self.front) = (true, true);
                self.loud_front |= meter && a.kind == "info.front_volume";
            }
            "info.mixer" | "vol.mixer" => {
                self.apps = true;
                if meter && a.kind == "info.mixer" {
                    self.loud_slots.push(slot(a));
                }
            }
            "info.loud" if a.str("what") == "mic" => self.mic |= shown,
            "info.loud" => self.out |= shown,
            _ => {}
        }
    }
    fn nothing(&self) -> bool {
        *self == Self::default()
    }
}

pub fn slot(a: &Action) -> usize {
    (a.num("slot", 1.0).clamp(1.0, 32.0) as usize) - 1
}

/// The program an action is about, if it plays sound.
pub fn find<'a>(st: &'a Status, a: &Action) -> Option<&'a AppSound> {
    let by = |n: &str| st.apps.iter().find(|x| !n.trim().is_empty() && is(&x.names, n));
    match a.kind.as_str() {
        "info.mixer" | "vol.mixer" => st.apps.get(slot(a)),
        "info.front_volume" | "vol.front" => by(&st.front),
        "discord.output" => by("discord"),
        _ => by(a.str("app")),
    }
}

/// Wakes the watcher when something else is shown or a volume was changed.
#[derive(Default)]
pub struct Signal {
    state: Mutex<(Want, bool)>,
    wake: Condvar,
}

impl Signal {
    pub fn want(&self, w: Want) {
        let mut s = self.state.lock().unwrap();
        if s.0 != w {
            *s = (w, true);
            self.wake.notify_one();
        }
    }
    /// Volumes may be different now.
    pub fn poke(&self) {
        self.state.lock().unwrap().1 = true;
        self.wake.notify_one();
    }
    /// Waits for `time`, or until something is wanted. Also tells whether to look at the volumes at once.
    fn next(&self, time: Duration) -> (Want, bool) {
        let mut s = self.state.lock().unwrap();
        if s.0.nothing() {
            s = self.wake.wait_while(s, |s| s.0.nothing()).unwrap();
        } else if !s.1 {
            s = self.wake.wait_timeout_while(s, time, |s| !s.1).unwrap().0;
        }
        let out = s.clone();
        s.1 = false;
        out
    }
}

/// A peak from 0.0 to 1.0 the way ears notice it.
pub fn steps(peak: f32) -> u8 {
    if peak < 0.004 {
        return 0;
    }
    (((20.0 * peak.log10() + 48.0) / 48.0).clamp(0.0, 1.0) * STEPS as f32).round() as u8
}

/// Rises at once and falls slowly, like the needle of a real one.
fn fall(old: u8, new: u8) -> u8 {
    new.max(old.saturating_sub(2))
}

pub fn run(hub: Shared) {
    let mut mixer: Option<os::Mixer> = None;
    let mut apps: Vec<AppSound> = Vec::new();
    let mut logos: HashMap<String, Option<Pic>> = HashMap::new();
    let mut ids: Option<HashMap<String, String>> = None;
    let mut looked = Instant::now();
    let (mut out, mut mic, mut front) = (0, 0, String::new());
    let mut wait = Duration::ZERO;
    loop {
        if hub.meters.state.lock().unwrap().0.nothing() {
            mixer = None; // nothing keeps listening in the background
            apps.clear();
        }
        let (want, now) = hub.meters.next(wait);
        let first = mixer.is_none();
        let m = mixer.get_or_insert_with(os::Mixer::new);
        let loud = want.out || want.mic || want.loud_front || !want.loud_apps.is_empty() || !want.loud_slots.is_empty();
        wait = if loud { Duration::from_millis(125) } else { os::Mixer::PAUSE };

        if first || now || looked.elapsed() >= os::Mixer::PAUSE {
            looked = Instant::now();
            if want.front {
                front = os::active_app().unwrap_or_default();
            }
            if want.apps {
                merge(&mut apps, m.apps());
            }
        }
        // Looking for icons can take a moment, so only one per round.
        if let Some(a) = apps.iter_mut().find(|a| a.logo.is_none() && !logos.contains_key(&a.names[0])) {
            let ids = ids.get_or_insert_with(|| os::list_apps().into_iter().map(|a| (a.exe, a.id)).collect());
            let pic = a.names.iter().find_map(|n| ids.get(n)).and_then(|id| os::app_icon(id))
                .and_then(|(data, _)| render::decode(&data, 64)).map(|i| Pic::new(&i.thumbnail(64, 64)));
            logos.insert(a.names[0].clone(), pic);
        }
        for a in &mut apps {
            if a.logo.is_none() {
                a.logo = logos.get(&a.names[0]).cloned().flatten();
            }
        }

        let mut ask: Vec<Target> = Vec::new();
        let wanted = |i: usize, a: &AppSound| {
            want.loud_slots.contains(&i) || want.loud_front && is(&a.names, &front) || want.loud_apps.iter().any(|w| is(&a.names, w))
        };
        ask.extend(want.out.then_some(Target::Out));
        ask.extend(want.mic.then_some(Target::Mic));
        ask.extend(apps.iter().enumerate().filter(|(i, a)| wanted(*i, a)).map(|(_, a)| Target::App(a.names[0].clone())));
        let peaks = m.peaks(&ask);
        let peak = |t: Target| steps(peaks.get(&t).copied().unwrap_or(0.0));
        out = fall(out, peak(Target::Out));
        mic = fall(mic, peak(Target::Mic));
        for a in &mut apps {
            a.loud = fall(a.loud, if a.level.muted { 0 } else { peak(Target::App(a.names[0].clone())) });
        }
        hub.update(|s| {
            s.apps.clone_from(&apps);
            s.front.clone_from(&front);
            (s.loud_out, s.loud_mic) = (out, mic);
        });
    }
}

/// Keeps every program at its place, so the keys of the mixer don't jump around.
fn merge(old: &mut Vec<AppSound>, new: Vec<(Vec<String>, Level)>) {
    let mut now: Vec<AppSound> = Vec::new();
    for (names, level) in new {
        match now.iter_mut().find(|a| a.names[0] == names[0]) {
            // Several sounds of one program: it is only muted if all of them are.
            Some(a) => {
                a.level.volume = a.level.volume.max(level.volume);
                a.level.muted &= level.muted;
                names.into_iter().for_each(|n| if !a.names.contains(&n) { a.names.push(n) });
            }
            None => now.push(AppSound { names, level, ..Default::default() }),
        }
    }
    old.retain_mut(|o| match now.iter().position(|n| n.names[0] == o.names[0]) {
        Some(i) => {
            let n = now.remove(i);
            (o.level, o.names) = (n.level, n.names);
            true
        }
        None => false,
    });
    old.extend(now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::act;
    use serde_json::json;

    fn app(n: &str, volume: f32) -> (Vec<String>, Level) {
        (vec![n.into()], Level { volume, muted: false })
    }

    #[test]
    fn programs_keep_their_place() {
        let mut v = vec![];
        merge(&mut v, vec![app("b", 0.5), app("a", 0.2), app("b", 0.7)]);
        assert_eq!(v.iter().map(|a| (a.names[0].as_str(), a.level.volume)).collect::<Vec<_>>(), [("b", 0.7), ("a", 0.2)]);
        merge(&mut v, vec![app("0", 1.0), app("a", 0.3), app("b", 0.1)]);
        assert_eq!(v.iter().map(|a| a.names[0].as_str()).collect::<Vec<_>>(), ["b", "a", "0"]);
        merge(&mut v, vec![app("0", 1.0)]);
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn finds_the_right_program() {
        let mut st = Status { front: "game".into(), ..Default::default() };
        merge(&mut st.apps, vec![app("webrtc voiceengine", 0.5), app("game", 0.2), app("spotify", 1.0)]);
        let name = |k: &str, p| find(&st, &act(k, p)).map(|a| a.title());
        assert_eq!(name("info.app_volume", json!({"app": "Spotify.exe"})).as_deref(), Some("Spotify"));
        assert_eq!(name("vol.app", json!({"app": "Discord"})).as_deref(), Some("Discord"));
        assert_eq!(name("info.front_volume", json!({})).as_deref(), Some("Game"));
        assert_eq!(name("info.mixer", json!({"slot": 3})).as_deref(), Some("Spotify"));
        assert_eq!(name("info.mixer", json!({"slot": 9})), None);
        assert_eq!(name("info.app_volume", json!({})), None);
    }

    #[test]
    fn loudness() {
        assert_eq!((steps(0.0), steps(1.0)), (0, STEPS));
        assert!(steps(0.1) > 6 && steps(0.1) < steps(0.5));
        assert_eq!((fall(10, 3), fall(3, 10), fall(1, 0)), (8, 10, 0));
    }

    #[test]
    fn listens_only_to_what_is_shown() {
        let mut w = Want::default();
        w.add(&act("info.clock", json!({})), true);
        assert!(w.nothing());
        w.add(&act("vol.app", json!({"app": "x"})), false);
        assert!(w.apps && w.loud_apps.is_empty());
        w.add(&act("info.app_volume", json!({"app": "x", "meter": false})), true);
        assert!(w.loud_apps.is_empty());
        w.add(&act("info.app_volume", json!({"app": "x"})), true);
        assert_eq!(w.loud_apps, ["x"]);
    }
}
