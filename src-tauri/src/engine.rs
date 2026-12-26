//! Decides what every tile shows and what every press does. Runs in one thread.

use serde_json::json;
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        atomic::Ordering,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use crate::{
    actions,
    config::{Action, Config, Page, Tile},
    device::Out,
    hub::{Msg, Shared, Status},
    platform as os,
    protocol::{self as proto, Input, KEYS, STRIP, TILES},
    render::{self, Live},
};

const HOLD: Duration = Duration::from_millis(500);
/// Pictures stay below this size, so all keys refresh without a visible delay.
const MAX_JPEG: usize = 12_000;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Overlay {
    Lock,
    Idle,
    /// Switched off with a key.
    Sleep,
}

#[derive(Default)]
struct Watch {
    /// Time collected in finished runs.
    done: Duration,
    since: Option<Instant>,
    rang: bool,
}

impl Watch {
    fn elapsed(&self) -> Duration {
        self.done + self.since.map_or(Duration::ZERO, |s| s.elapsed())
    }
    fn toggle(&mut self) {
        match self.since.take() {
            Some(s) => self.done += s.elapsed(),
            None => self.since = Some(Instant::now()),
        }
    }
}

struct Held {
    tile: Tile,
    since: Instant,
    origin: String,
    fired: bool,
    momentary: bool,
}

pub struct Engine {
    hub: Shared,
    cfg: Config,
    page: String,
    connected: bool,
    overlay: Option<Overlay>,
    /// The deck shows its own boot picture and doesn't listen.
    detached: bool,
    sent: [u64; TILES],
    gui: [u64; TILES],
    held: HashMap<usize, Held>,
    toggles: HashMap<String, bool>,
    watches: HashMap<String, Watch>,
    counters: HashMap<String, f64>,
    alerts: HashMap<usize, Instant>,
    last_input: Instant,
    cpu: (u64, u64),
    ticks: u64,
    /// Profile to return to when the program that triggered a switch is no longer in front.
    auto_from: Option<String>,
    brightness: u8,
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

impl Engine {
    pub fn new(hub: Shared) -> Self {
        let cfg = hub.cfg.read().unwrap().clone();
        let mut e = Engine {
            brightness: cfg.settings.brightness,
            page: String::new(),
            cfg, hub, connected: false, overlay: None, detached: false, sent: [0; TILES], gui: [0; TILES],
            held: HashMap::new(), toggles: HashMap::new(), watches: HashMap::new(), counters: HashMap::new(),
            alerts: HashMap::new(), last_input: Instant::now(), cpu: os::cpu_times(), ticks: 0, auto_from: None,
        };
        e.page = e.first_page();
        e
    }

    pub fn run(mut self, rx: Receiver<Msg>) {
        let mut tick = Instant::now();
        loop {
            let now = Instant::now();
            let mut until = tick;
            for h in self.held.values().filter(|h| !h.fired) {
                until = until.min(h.since + HOLD);
            }
            match rx.recv_timeout(until.saturating_duration_since(now)) {
                Ok(Msg::Quit(done)) => {
                    let _ = self.hub.deck.send(Out::Close(done));
                    return;
                }
                Ok(m) => {
                    self.handle(m);
                    // Handle bursts (fast knob turns, status floods) before drawing once.
                    while let Ok(m) = rx.try_recv() {
                        if let Msg::Quit(done) = m {
                            let _ = self.hub.deck.send(Out::Close(done));
                            return;
                        }
                        self.handle(m);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.check_holds();
            if Instant::now() >= tick {
                tick = Instant::now() + Duration::from_secs(1);
                self.tick();
            }
            self.draw();
        }
    }

    // ------------------------------------------------------------ pages

    fn profile(&self) -> &crate::config::Profile {
        self.cfg.profiles.iter().find(|p| p.id == self.cfg.active_profile).unwrap_or(&self.cfg.profiles[0])
    }

    fn page(&self) -> &Page {
        let p = self.profile();
        p.pages.iter().find(|x| x.id == self.page).unwrap_or(&p.pages[0])
    }

    fn first_page(&self) -> String {
        let p = self.profile();
        p.pages.iter().find(|x| x.parent.is_none()).unwrap_or(&p.pages[0]).id.clone()
    }

    fn goto(&mut self, page: String) {
        if self.profile().pages.iter().any(|p| p.id == page) && page != self.page {
            self.page = page;
            self.release_all();
            self.tell_position();
        }
    }

    fn turn_page(&mut self, d: i32) {
        let parent = self.page().parent.clone();
        let ids: Vec<&String> = self.profile().pages.iter().filter(|p| p.parent == parent).map(|p| &p.id).collect();
        let i = ids.iter().position(|i| **i == self.page).unwrap_or(0) as i32;
        let next = ids[(i + d).rem_euclid(ids.len() as i32) as usize].clone();
        self.goto(next);
    }

    fn set_profile(&mut self, id: &str) {
        if id != self.cfg.active_profile && self.cfg.profiles.iter().any(|p| p.id == id) {
            self.release_all();
            self.cfg.active_profile = id.into();
            self.page = self.first_page();
            let mut c = self.hub.cfg.write().unwrap();
            c.active_profile = id.into();
            let _ = self.hub.store.save(&c);
            drop(c);
            self.tell_position();
        }
    }

    fn tell_position(&self) {
        self.hub.event("position", json!({"profile": self.cfg.active_profile, "page": self.page}));
    }

    /// Never leave a microphone or a key stuck because the page changed under the finger.
    fn release_all(&mut self) {
        for (_, h) in self.held.drain() {
            if h.momentary {
                let hub = self.hub.clone();
                std::thread::spawn(move || report(&hub, &h.origin, actions::momentary(&hub, &h.tile.press, false)));
            }
        }
    }

    // ------------------------------------------------------------ messages

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Input { input, from_gui } => self.input(input, from_gui),
            Msg::Device(d) => {
                self.connected = d.is_some();
                *self.hub.device.lock().unwrap() = d.clone();
                self.hub.event("device", json!(d));
                self.release_all();
                if self.connected {
                    self.last_input = Instant::now();
                    self.start_deck();
                }
            }
            Msg::Config => {
                let old = std::mem::replace(&mut self.cfg, self.hub.cfg.read().unwrap().clone());
                self.hub.renderer.forget_pictures();
                if !self.profile().pages.iter().any(|p| p.id == self.page) {
                    self.page = self.first_page();
                }
                let (a, b) = (&old.settings, &self.cfg.settings);
                let light = a.brightness != b.brightness || a.led_on != b.led_on || a.led_color != b.led_color;
                self.brightness = if a.brightness != b.brightness { b.brightness } else { self.brightness };
                if light {
                    self.send_light();
                }
                self.tell_position();
            }
            Msg::Refresh => {}
            Msg::Deck(a, origin) => self.deck_action(&a, &origin),
            Msg::Failed(origin) => {
                if let Some(i) = self.tile_of(&origin) {
                    self.alerts.insert(i, Instant::now());
                }
            }
            Msg::Goto { profile, page } => {
                self.set_profile(&profile);
                self.goto(page);
            }
            Msg::GuiOpened => {
                self.gui = [0; TILES];
                self.hub.event("device", json!(*self.hub.device.lock().unwrap()));
                self.tell_position();
            }
            Msg::BootPicture(jpeg, done) => match proto::boot_image(&jpeg) {
                Ok(p) if self.connected => {
                    let _ = self.hub.deck.send(Out::Boot(p, done));
                    self.start_deck(); // the deck shows the new picture until it is woken
                }
                Ok(_) => drop(done.send(Err("The deck is not connected".into()))),
                Err(e) => drop(done.send(Err(e))),
            },
            Msg::TestSeamless => {
                let img = image::RgbaImage::from_fn(800, 480, |x, y| {
                    image::Rgba([(x * 255 / 800) as u8, (y * 255 / 480) as u8, 160, 255])
                });
                self.raw(vec![proto::clear_all(), proto::flush()]);
                self.raw(proto::background(&render::encode(&img, 200_000)));
                std::thread::sleep(Duration::from_secs(4));
                self.raw(vec![proto::clear_background()]);
                self.start_deck();
            }
            Msg::Quit(_) => {}
        }
    }

    fn raw(&self, p: Vec<proto::Packet>) {
        if self.connected {
            let _ = self.hub.deck.send(Out::Raw(p));
        }
    }

    /// Wakes the deck and redraws everything.
    fn start_deck(&mut self) {
        self.detached = false;
        self.raw(vec![proto::wake(), proto::clear_all(), proto::flush()]);
        self.send_light();
        self.sent = [0; TILES];
        if let Some(o) = self.overlay {
            self.enter(o);
        }
    }

    fn send_light(&self) {
        let s = &self.cfg.settings;
        let mut p = vec![proto::brightness(self.brightness)];
        if s.led_on {
            let c = render::color(&s.led_color).map_or([255; 3], |c| [c.0[0], c.0[1], c.0[2]]);
            p.extend([proto::led_brightness(100), proto::led_color(c)]);
        } else {
            p.push(proto::led_brightness(0));
        }
        self.raw(p);
    }

    // ------------------------------------------------------------ overlays (locked, idle, off)

    fn screen(&self, o: Overlay) -> (&str, &str) {
        let s = match o {
            Overlay::Lock => &self.cfg.settings.lock,
            Overlay::Idle => &self.cfg.settings.idle,
            Overlay::Sleep => return ("off", ""),
        };
        (&s.mode, &s.picture)
    }

    fn enter(&mut self, o: Overlay) {
        self.overlay = Some(o);
        self.sent = [0; TILES];
        let (mode, picture) = self.screen(o);
        match mode {
            "off" => self.raw(vec![proto::sleep()]),
            "boot" => {
                self.raw(vec![proto::disconnect()]);
                self.detached = true;
            }
            "picture" if self.cfg.settings.seamless => {
                if let Some(p) = self.hub.renderer.panel(picture) {
                    self.raw(vec![proto::clear_all(), proto::flush()]);
                    self.raw(proto::background(&render::encode(&p, 200_000)));
                }
            }
            _ => {}
        }
    }

    fn leave(&mut self) {
        if let Some(o) = self.overlay.take() {
            if self.cfg.settings.seamless && self.screen(o).0 == "picture" {
                self.raw(vec![proto::clear_background()]);
            }
            self.last_input = Instant::now();
            self.start_deck();
        }
    }

    // ------------------------------------------------------------ once per second

    fn tick(&mut self) {
        self.ticks += 1;
        let s = self.cfg.settings.clone();
        let lock_matters = s.lock.mode != "none" || s.lock_input;
        let locked = lock_matters && os::is_locked();
        match (locked, self.overlay) {
            (true, Some(Overlay::Lock)) => {}
            (true, _) => {
                self.release_all();
                self.leave();
                self.enter(Overlay::Lock);
            }
            (false, Some(Overlay::Lock)) => self.leave(),
            (false, None) if s.idle.mode != "none"
                && self.last_input.elapsed() >= Duration::from_secs(s.idle_minutes as u64 * 60) =>
            {
                self.enter(Overlay::Idle)
            }
            _ => {}
        }
        if self.ticks % 2 == 0 {
            let page = self.page();
            let shows = |k: &str| page.keys.iter().chain(&page.strip).flatten().any(|t| t.press.kind == k);
            if shows("info.cpu") || shows("info.ram") {
                let now = os::cpu_times();
                let (busy, all) = (now.0.saturating_sub(self.cpu.0), now.1.saturating_sub(self.cpu.1));
                self.cpu = now;
                let ram = os::memory();
                let mut st = self.hub.status.lock().unwrap();
                if all > 0 {
                    st.cpu = (busy as f32 / all as f32).clamp(0.0, 1.0);
                }
                st.ram = ram;
            }
        }
        if s.auto_profile && !locked && self.cfg.profiles.iter().any(|p| !p.apps.is_empty()) {
            self.auto_profile();
        }
        self.ring_timers();
    }

    fn auto_profile(&mut self) {
        let Some(app) = os::active_app() else { return };
        if app.contains("s10-studio") || app.contains("s10 studio") {
            return; // don't switch away while the user edits a profile
        }
        let hit = self.cfg.profiles.iter()
            .find(|p| p.apps.iter().any(|a| a.trim().trim_end_matches(".exe").eq_ignore_ascii_case(&app)))
            .map(|p| p.id.clone());
        match hit {
            Some(id) if id != self.cfg.active_profile => {
                self.auto_from.get_or_insert(self.cfg.active_profile.clone());
                self.set_profile(&id);
            }
            None => {
                if let Some(id) = self.auto_from.take() {
                    self.set_profile(&id);
                }
            }
            _ => {}
        }
    }

    fn ring_timers(&mut self) {
        let prefix = format!("{}/", self.cfg.active_profile);
        for (origin, w) in &mut self.watches {
            if w.rang || w.since.is_none() || !origin.starts_with(&prefix) {
                continue;
            }
            let Some(t) = find_tile(&self.cfg, origin).filter(|t| t.press.kind == "info.timer") else { continue };
            if w.elapsed() >= timer_length(&t.press) {
                w.rang = true;
                let path = t.press.str("sound").to_string();
                if !path.is_empty() {
                    let _ = self.hub.sound.send(crate::sound::Cmd::Play { path, volume: 1.0, again: "restart".into() });
                }
                self.hub.toast(&format!("{} is done", if t.title.is_empty() { "Countdown" } else { &t.title }));
            }
        }
    }

    // ------------------------------------------------------------ input

    fn origin(&self, slot: &str, i: usize) -> String {
        format!("{}/{}/{slot}{i}", self.cfg.active_profile, self.page().id)
    }

    fn tile_of(&self, origin: &str) -> Option<usize> {
        let rest = origin.strip_prefix(&format!("{}/{}/", self.cfg.active_profile, self.page().id))?;
        let n: usize = rest.get(1..)?.parse().ok()?;
        match &rest[..1] {
            "k" if n < KEYS => Some(n),
            "s" | "d" if n < STRIP => Some(KEYS + n),
            _ => None,
        }
    }

    fn input(&mut self, input: Input, from_gui: bool) {
        if !from_gui {
            self.hub.event("input", json!(input));
        }
        if self.overlay == Some(Overlay::Lock) && self.cfg.settings.lock_input && !from_gui {
            return;
        }
        self.last_input = Instant::now();
        if matches!(self.overlay, Some(Overlay::Idle | Overlay::Sleep)) {
            // The first press only wakes the deck.
            if !matches!(input, Input::Key { down: false, .. } | Input::Push { down: false, .. }) {
                self.leave();
            }
            return;
        }
        match input {
            Input::Key { i, down: true } => {
                let Some(tile) = self.page().keys.get(i).cloned().flatten() else { return };
                self.press(i, tile, self.origin("k", i));
            }
            Input::Key { i, down: false } => self.release(i),
            Input::Touch { i } => {
                if let Some(t) = self.page().strip.get(i).cloned().flatten() {
                    self.start(t.press, self.origin("s", i));
                }
            }
            Input::Turn { i, dir } => {
                let Some(d) = self.page().dials.get(i) else { return };
                let a = if dir > 0 { d.right.clone() } else { d.left.clone() };
                self.start(a, self.origin("d", i));
            }
            Input::Push { i, down: true } => {
                let Some(d) = self.page().dials.get(i) else { return };
                self.start(d.press.clone(), self.origin("d", i));
            }
            Input::Push { .. } => {}
            Input::Swipe { right } => {
                if self.cfg.settings.swipe_pages {
                    // Like on a phone: swiping left shows the next page.
                    self.turn_page(if right != self.cfg.settings.swipe_invert { -1 } else { 1 });
                }
            }
        }
    }

    fn press(&mut self, i: usize, tile: Tile, origin: String) {
        let momentary = actions::is_momentary(&tile.press);
        let waits = !momentary && (!tile.hold.kind.is_empty() || resets(&tile.press.kind));
        if momentary {
            let (hub, a, o) = (self.hub.clone(), tile.press.clone(), origin.clone());
            std::thread::spawn(move || report(&hub, &o, actions::momentary(&hub, &a, true)));
        } else if !waits {
            self.start(tile.press.clone(), origin.clone());
        }
        self.held.insert(i, Held { tile, since: Instant::now(), origin, fired: !waits, momentary });
    }

    fn release(&mut self, i: usize) {
        let Some(h) = self.held.remove(&i) else { return };
        if h.momentary {
            let hub = self.hub.clone();
            std::thread::spawn(move || report(&hub, &h.origin, actions::momentary(&hub, &h.tile.press, false)));
        } else if !h.fired {
            self.start(h.tile.press, h.origin);
        }
    }

    fn check_holds(&mut self) {
        let due: Vec<usize> =
            self.held.iter().filter(|(_, h)| !h.fired && h.since.elapsed() >= HOLD).map(|(i, _)| *i).collect();
        for i in due {
            let h = self.held.get_mut(&i).unwrap();
            h.fired = true;
            let (tile, origin) = (h.tile.clone(), h.origin.clone());
            if !tile.hold.kind.is_empty() {
                self.start(tile.hold, origin);
            } else {
                self.watches.remove(&origin);
                self.counters.remove(&counter_name(&tile.press, &origin));
            }
        }
    }

    fn start(&self, a: Action, origin: String) {
        if a.kind.is_empty() {
            return;
        }
        let hub = self.hub.clone();
        std::thread::spawn(move || report(&hub, &origin, actions::run(&hub, &a, &origin, 0)));
    }

    fn deck_action(&mut self, a: &Action, origin: &str) {
        match a.kind.as_str() {
            "page.next" => self.turn_page(1),
            "page.prev" => self.turn_page(-1),
            "page.first" => self.goto(self.first_page()),
            "page.goto" | "folder.enter" => self.goto(a.str("page").into()),
            "folder.back" => {
                let up = self.page().parent.clone().unwrap_or_else(|| self.first_page());
                self.goto(up);
            }
            "profile.goto" => {
                self.auto_from = None;
                self.set_profile(a.str("profile"));
            }
            "deck.sleep" => self.enter(Overlay::Sleep),
            "deck.brightness" => {
                let v = a.num("value", 10.0) as i32;
                let b = match a.str("mode") {
                    "down" => self.brightness as i32 - v,
                    "set" => v,
                    _ => self.brightness as i32 + v,
                };
                self.brightness = b.clamp(1, 100) as u8;
                self.raw(vec![proto::brightness(self.brightness)]);
                self.hub.event("brightness", json!(self.brightness));
            }
            "info.timer" => {
                let w = self.watches.entry(origin.into()).or_default();
                if w.rang { *w = Watch::default() } else { w.toggle() }
            }
            "info.stopwatch" => self.watches.entry(origin.into()).or_default().toggle(),
            "info.counter" => *self.counters.entry(counter_name(a, origin)).or_default() += a.num("step", 1.0),
            "key.switch" => {
                let keys = if self.flip(origin) { "keys" } else { "keys2" };
                self.start(crate::config::act("key.hotkey", json!({"keys": a.str(keys)})), origin.into());
            }
            "flow.toggle" => {
                let next = a.action(if self.flip(origin) { "a" } else { "b" });
                // Its own origin, so that a switch inside a switch keeps its own state.
                self.start(next, format!("{origin}+"));
            }
            _ => {}
        }
    }

    fn flip(&mut self, origin: &str) -> bool {
        let t = self.toggles.entry(origin.into()).or_default();
        *t = !*t;
        *t
    }

    // ------------------------------------------------------------ drawing

    fn live(&self, a: &Action, origin: &str, st: &Status) -> Live {
        let lit = |on: bool| Live { on, ..Default::default() };
        let pct = |v: f32| format!("{}%", (v * 100.0).round());
        let now = chrono::Local::now();
        let d = &st.discord;
        let o = &st.obs;
        match a.kind.as_str() {
            "vol.mute" => lit(st.out.muted),
            "mic.mute" | "mic.ptt" | "mic.ptm" => lit(st.mic.muted),
            "info.volume" => Live { on: st.out.muted, big: Some(pct(st.out.volume)), bar: Some(st.out.volume) },
            "info.mic" => Live { on: st.mic.muted, big: Some(pct(st.mic.volume)), bar: Some(st.mic.volume) },
            "info.cpu" => Live { on: false, big: Some(pct(st.cpu)), bar: Some(st.cpu) },
            "info.ram" => Live { on: false, big: Some(pct(st.ram)), bar: Some(st.ram) },
            "info.clock" => {
                let f = match (a.bool("h12"), a.bool("seconds")) {
                    (false, false) => "%H:%M",
                    (false, true) => "%H:%M:%S",
                    (true, false) => "%-I:%M\n%p",
                    (true, true) => "%-I:%M:%S\n%p",
                };
                Live { big: Some(now.format(f).to_string()), ..Default::default() }
            }
            "info.date" => Live { big: Some(now.format("%a\n%d.%m.").to_string()), ..Default::default() },
            "info.timer" => {
                let (w, all) = (self.watches.get(origin), timer_length(a));
                let e = w.map_or(Duration::ZERO, Watch::elapsed);
                // Rounded up, so it shows 0:00 exactly when it rings.
                let left = Duration::from_secs(all.saturating_sub(e).as_secs_f64().ceil() as u64);
                Live {
                    on: w.is_some_and(|w| w.rang || w.since.is_some()),
                    big: Some(clock(left)),
                    bar: Some(left.as_secs_f32() / all.as_secs_f32().max(1.0)),
                }
            }
            "info.stopwatch" => {
                let w = self.watches.get(origin);
                Live {
                    on: w.is_some_and(|w| w.since.is_some()),
                    big: Some(clock(w.map_or(Duration::ZERO, Watch::elapsed))),
                    bar: None,
                }
            }
            "info.counter" => {
                let v = self.counters.get(&counter_name(a, origin)).copied().unwrap_or(0.0);
                Live { big: Some(v.to_string()), ..Default::default() }
            }
            "discord.mute" | "discord.ptt" | "discord.ptm" => lit(d.mute || d.deaf),
            "discord.deafen" => lit(d.deaf),
            "discord.noise" => lit(d.noise),
            "discord.mode" => lit(d.push_to_talk),
            "obs.scene" => lit(o.connected && o.scene == a.str("scene")),
            "obs.record" => lit(o.recording),
            "obs.pause" => lit(o.paused),
            "obs.stream" => lit(o.streaming),
            "obs.replay" => lit(o.replay),
            "obs.vcam" => lit(o.vcam),
            "obs.studio" => lit(o.studio),
            "obs.mute" => lit(o.inputs.get(a.str("source")).copied().unwrap_or(false)),
            "flow.toggle" | "key.switch" => lit(self.toggles.get(origin).copied().unwrap_or(false)),
            _ => Live::default(),
        }
    }

    /// Everything that decides how a tile looks.
    fn compose(&self, i: usize, st: &Status) -> (Option<Tile>, String, Live) {
        let page = self.page();
        if self.alerts.contains_key(&i) {
            let t = Tile { icon: "lucide:triangle-alert".into(), icon_color: "#ff5464".into(), ..Default::default() };
            return (Some(t), String::new(), Live::default());
        }
        let (tile, slot, n) = if i < KEYS { (&page.keys[i], "k", i) } else { (&page.strip[i - KEYS], "s", i - KEYS) };
        let live = tile.as_ref().map(|t| self.live(&t.press, &self.origin(slot, n), st)).unwrap_or_default();
        (tile.clone(), page.wallpaper.clone(), live)
    }

    fn compose_overlay(&self, i: usize, o: Overlay) -> (Option<Tile>, String, Live) {
        let (mode, picture) = self.screen(o);
        if mode == "picture" {
            return (None, picture.into(), Live::default());
        }
        if mode != "clock" {
            return (None, String::new(), Live::default());
        }
        let f = match i {
            1 => "%H",
            2 => ":",
            3 => "%M",
            11 => "%A",
            12 => "%d.%m.%Y",
            _ => return (None, String::new(), Live::default()),
        };
        let t = Tile { bg: "#000000".into(), ..Default::default() };
        let big = chrono::Local::now().format(f).to_string();
        (Some(t), String::new(), Live { big: Some(big), ..Default::default() })
    }

    fn draw(&mut self) {
        self.alerts.retain(|_, t| t.elapsed() < Duration::from_millis(1500));
        let gui = self.hub.gui.load(Ordering::Relaxed);
        let mode = self.overlay.map(|o| self.screen(o).0.to_string());
        let seamless = self.cfg.settings.seamless && mode.as_deref() == Some("picture");
        // "none" keeps showing the normal keys, e.g. locked without a lock picture.
        let covered = mode.as_deref().is_some_and(|m| m != "none");
        let deck = self.connected && !self.detached && !seamless && mode.as_deref() != Some("off");
        if !deck && !gui {
            return;
        }
        let st = self.hub.status.lock().unwrap().clone();
        for i in 0..TILES {
            let normal = self.compose(i, &st);
            let shown = if covered { self.compose_overlay(i, self.overlay.unwrap()) } else { normal.clone() };
            let hash = |x: &(Option<Tile>, String, Live)| {
                let mut h = DefaultHasher::new();
                format!("{x:?}").hash(&mut h);
                h.finish() | 1
            };
            let (hn, hs) = (hash(&normal), hash(&shown));
            let to_deck = deck && self.sent[i] != hs;
            // The editor always shows the page itself, never the lock or idle screen.
            let to_gui = gui && self.gui[i] != hn;
            let paint = |x: &(Option<Tile>, String, Live)| self.hub.renderer.tile(i, x.0.as_ref(), &x.1, &x.2);
            let mut done = None;
            if to_deck {
                let img = paint(&shown);
                let _ = self.hub.deck.send(Out::Tile(i, render::encode(&img, MAX_JPEG)));
                self.sent[i] = hs;
                if hs == hn {
                    done = Some(img);
                }
            }
            if to_gui {
                use base64::Engine as _;
                let img = done.unwrap_or_else(|| paint(&normal));
                let b = base64::engine::general_purpose::STANDARD.encode(render::png(&img));
                self.hub.event("tile", json!({"i": i, "src": format!("data:image/png;base64,{b}")}));
                self.gui[i] = hn;
            }
        }
    }
}


fn resets(kind: &str) -> bool {
    matches!(kind, "info.timer" | "info.stopwatch" | "info.counter")
}

fn timer_length(a: &Action) -> Duration {
    Duration::from_secs_f64((a.num("minutes", 5.0) * 60.0).clamp(1.0, 360_000.0))
}

fn counter_name(a: &Action, origin: &str) -> String {
    match a.str("name").trim() {
        "" => origin.into(),
        n => format!("name:{n}"),
    }
}

fn find_tile<'a>(cfg: &'a Config, origin: &str) -> Option<&'a Tile> {
    let mut it = origin.splitn(3, '/');
    let (prof, page, slot) = (it.next()?, it.next()?, it.next()?);
    let page = cfg.profiles.iter().find(|p| p.id == prof)?.pages.iter().find(|p| p.id == page)?;
    let list = if slot.starts_with('k') { &page.keys } else { &page.strip };
    list.get(slot.get(1..)?.parse::<usize>().ok()?)?.as_ref()
}

fn report(hub: &Shared, origin: &str, r: os::Res) {
    if let Err(e) = r {
        eprintln!("{origin}: {e}");
        hub.toast(&e);
        hub.send(Msg::Failed(origin.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{act, Store},
        device::tests::FakeDeck,
        hub::{DeviceInfo, Hub},
        render::Renderer,
    };
    use std::sync::{
        atomic::AtomicBool,
        mpsc::channel,
        Arc, Mutex, RwLock,
    };

    struct Rig {
        hub: Shared,
        deck: Arc<Mutex<FakeDeck>>,
        events: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
        obs: Receiver<crate::obs::Cmd>,
        discord: Receiver<crate::discord::Cmd>,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let (d, r) = channel();
            self.hub.send(Msg::Quit(d));
            let _ = r.recv_timeout(Duration::from_secs(3));
            let _ = std::fs::remove_dir_all(&self.hub.store.dir);
        }
    }

    /// The whole app except for USB and the window.
    fn rig(name: &str, edit: impl FnOnce(&mut Config, &Store)) -> Rig {
        let dir = std::env::temp_dir().join(format!("s10-engine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir).unwrap();
        let mut cfg = Config::default();
        cfg.normalize();
        cfg.settings.lock_input = false;
        let p = &mut cfg.profiles[0].pages[0];
        p.keys = vec![None; KEYS];
        p.strip = vec![None; STRIP];
        p.dials = vec![Default::default(); STRIP];
        edit(&mut cfg, &store);
        cfg.normalize();
        let (tx, rx) = channel();
        let (deck_tx, deck_rx) = channel();
        let (dtx, discord) = channel();
        let (otx, obs) = channel();
        let events = Arc::new(Mutex::new(vec![]));
        let ev = events.clone();
        let hub = Arc::new(Hub {
            cfg: RwLock::new(cfg), secrets: Default::default(), renderer: Renderer::new(store.clone()), store,
            status: Default::default(), device: Default::default(), device_error: Default::default(),
            gui: AtomicBool::new(true), tx, deck: deck_tx, discord: dtx, obs: otx, sound: channel().0,
            emit: Box::new(move |n, v| ev.lock().unwrap().push((n.into(), v))),
        });
        let e = Engine::new(hub.clone());
        std::thread::spawn(move || e.run(rx));
        let deck = Arc::new(Mutex::new(FakeDeck::default()));
        let mut port = deck.clone();
        std::thread::spawn(move || crate::device::write_loop(&mut port, &deck_rx, &AtomicBool::new(false)));
        hub.send(Msg::Device(Some(DeviceInfo { name: "t".into(), serial: "".into(), firmware: "".into(), id: "".into() })));
        let r = Rig { hub, deck, events, obs, discord };
        r.until("first drawing", |r| r.deck.lock().unwrap().tiles.len() == TILES);
        r
    }

    impl Rig {
        fn until(&self, what: &str, f: impl Fn(&Rig) -> bool) {
            for _ in 0..300 {
                if f(self) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("timed out: {what}");
        }
        fn send(&self, input: Input) {
            self.hub.send(Msg::Input { input, from_gui: false });
        }
        fn tap(&self, i: usize) {
            self.send(Input::Key { i, down: true });
            self.send(Input::Key { i, down: false });
        }
        fn tile(&self, i: usize) -> Vec<u8> {
            self.deck.lock().unwrap().tiles.get(&proto::slot(i)).cloned().unwrap_or_default()
        }
        fn page(&self) -> String {
            let e = self.events.lock().unwrap();
            let last = e.iter().rev().find(|e| e.0 == "position").map(|e| e.1["page"].as_str().unwrap().to_string());
            last.unwrap_or("home".into())
        }
    }

    fn key(kind: &str, p: serde_json::Value) -> Option<Tile> {
        Some(Tile { press: act(kind, p), ..Default::default() })
    }

    #[test]
    fn folders_and_pages() {
        let r = rig("pages", |c, _| {
            let pr = &mut c.profiles[0];
            pr.pages[0].keys[0] = key("folder.enter", json!({"page": "f"}));
            for (id, parent) in [("two", None), ("f", Some("home"))] {
                let mut p = Page { id: id.into(), parent: parent.map(String::from), ..Default::default() };
                p.keys = vec![key("folder.back", json!({}))];
                pr.pages.push(p);
            }
        });
        r.tap(0);
        r.until("folder", |r| r.page() == "f");
        r.tap(0);
        r.until("back", |r| r.page() == "home");
        r.send(Input::Swipe { right: false });
        r.until("swipe", |r| r.page() == "two");
        r.send(Input::Swipe { right: false });
        r.until("wraps and skips folders", |r| r.page() == "home");
    }

    #[test]
    fn hold_and_tap_do_different_things() {
        let r = rig("hold", |c, _| {
            let mut k = key("info.counter", json!({"step": 5}));
            k.as_mut().unwrap().hold = act("page.goto", json!({"page": "two"}));
            c.profiles[0].pages[0].keys[1] = k;
            c.profiles[0].pages.push(Page { id: "two".into(), ..Default::default() });
        });
        let before = r.tile(1);
        r.tap(1);
        r.until("counter changed", |r| r.tile(1) != before);
        assert_eq!(r.page(), "home");
        r.send(Input::Key { i: 1, down: true });
        r.until("hold fires without release", |r| r.page() == "two");
    }

    #[test]
    fn live_state_redraws_only_what_changed() {
        let r = rig("live", |c, _| c.profiles[0].pages[0].keys[2] = key("mic.mute", json!({})));
        let (a, b) = (r.tile(2), r.tile(3));
        r.deck.lock().unwrap().log.clear();
        r.hub.update(|s| s.mic.muted = true);
        r.until("muted key", |r| r.tile(2) != a);
        assert_eq!(r.tile(3), b);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(r.deck.lock().unwrap().log, ["BAT", "STP"]);
        r.hub.update(|s| s.mic.muted = false);
        r.until("normal again", |r| r.tile(2) == a);
    }

    #[test]
    fn sleep_and_wake() {
        let r = rig("sleep", |c, _| {
            c.profiles[0].pages[0].dials[0].press = act("deck.sleep", json!({}));
            c.profiles[0].pages[0].keys[0] = key("obs.record", json!({}));
        });
        r.hub.update(|s| s.obs.connected = true);
        r.send(Input::Push { i: 0, down: true });
        r.until("off", |r| r.deck.lock().unwrap().log.contains(&"HAN".to_string()));
        r.deck.lock().unwrap().tiles.clear();
        r.tap(0);
        r.until("awake and redrawn", |r| r.deck.lock().unwrap().tiles.len() == TILES);
        assert!(r.obs.try_recv().is_err(), "the waking press must not run the key");
        r.tap(0);
        assert!(matches!(r.obs.recv_timeout(Duration::from_secs(3)), Ok(crate::obs::Cmd::Request("ToggleRecord", _))));
    }

    #[test]
    fn multi_action_runs_in_order_and_errors_show_on_the_key() {
        let r = rig("multi", |c, _| {
            c.profiles[0].pages[0].keys[0] = key("flow.multi", json!({"steps": [
                {"kind": "obs.scene", "p": {"scene": "A"}}, {"kind": "flow.delay", "p": {"ms": 20}}, {"kind": "obs.stream"}]}));
            c.profiles[0].pages[0].keys[1] = key("discord.mute", json!({}));
        });
        let normal = r.tile(1);
        r.tap(1);
        r.until("warning", |r| r.tile(1) != normal);
        r.until("warning goes away", |r| r.tile(1) == normal);
        assert!(r.events.lock().unwrap().iter().any(|e| e.0 == "toast"));
        r.hub.update(|s| s.obs.connected = true);
        r.tap(0);
        let next = || r.obs.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(matches!(next(), crate::obs::Cmd::Request("SetCurrentProgramScene", _)));
        assert!(matches!(next(), crate::obs::Cmd::Request("ToggleStream", _)));
    }

    #[test]
    fn discord_push_to_talk_follows_the_finger() {
        let r = rig("ptt", |c, _| c.profiles[0].pages[0].keys[0] = key("discord.ptt", json!({})));
        r.hub.update(|s| s.discord.connected = true);
        let next = || match r.discord.recv_timeout(Duration::from_secs(3)) {
            Ok(crate::discord::Cmd::Mute(m)) => m,
            x => panic!("{x:?}"),
        };
        r.send(Input::Key { i: 0, down: true });
        assert_eq!(next(), Some(false));
        r.send(Input::Key { i: 0, down: false });
        assert_eq!(next(), Some(true));
        // Unplugged while held: the mic must close.
        r.send(Input::Key { i: 0, down: true });
        assert_eq!(next(), Some(false));
        r.hub.send(Msg::Device(None));
        assert_eq!(next(), Some(true));
    }

    #[test]
    fn boot_picture_reaches_the_deck_and_keys_come_back() {
        let r = rig("boot", |_, _| {});
        let send = |img: Vec<u8>| {
            let (tx, rx) = channel();
            r.hub.send(Msg::BootPicture(img, tx));
            rx.recv_timeout(Duration::from_secs(5)).unwrap()
        };
        assert!(send(b"not a picture".to_vec()).is_err());
        assert!(r.deck.lock().unwrap().boot.is_none());
        let jpeg = render::encode(&image::RgbaImage::new(800, 480), proto::MAX_BOOT_IMAGE);
        send(jpeg.clone()).unwrap();
        assert_eq!(r.deck.lock().unwrap().boot.as_ref(), Some(&jpeg));
        r.until("keys again", |r| r.deck.lock().unwrap().tiles.len() == TILES);
    }

    #[test]
    fn timer_counts_down_and_resets_on_hold() {
        let r = rig("timer", |c, _| c.profiles[0].pages[0].keys[0] = key("info.timer", json!({"minutes": 1})));
        let full = r.tile(0);
        r.tap(0);
        r.until("runs", |r| r.tile(0) != full);
        r.send(Input::Key { i: 0, down: true });
        r.until("reset", |r| r.tile(0) == full);
    }

    /// Every action in the menu must be known to the program.
    #[test]
    fn every_catalog_action_is_implemented() {
        let src = [include_str!("actions.rs"), include_str!("engine.rs")].concat();
        for k in render::KINDS.keys() {
            let sys = k.strip_prefix("sys.");
            if let Some(s) = sys {
                assert!(include_str!("platform/linux.rs").contains(&format!("\"{s}\"")), "{k}");
                assert!(include_str!("platform/win.rs").contains(&format!("\"{s}\"")), "{k}");
            } else {
                assert!(src.contains(&format!("\"{k}\"")), "{k}");
            }
        }
    }

}
