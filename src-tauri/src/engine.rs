//! Decides what every tile shows and what every press does. Runs in one thread.

use chrono::{Datelike, Timelike};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use crate::{
    actions,
    config::{cut_view, Action, Config, Dial, Page, Tile},
    device::Out,
    feeds, film::is_film, stream::{self, is_stream}, meters,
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
    /// The last press or release of each control that works while it is held.
    order: HashMap<usize, std::thread::JoinHandle<()>>,
    counters: HashMap<String, f64>,
    alerts: HashMap<usize, Instant>,
    last_input: Instant,
    cpu: (u64, u64),
    ticks: u64,
    /// Profile to return to when the program that triggered a switch is no longer in front.
    auto_from: Option<String>,
    brightness: u8,
    /// Knobs whose function is shown on the strip for a moment.
    flash: HashMap<usize, (Instant, String, Action)>,
    /// Which function of a knob is chosen, by origin.
    modes: HashMap<String, usize>,
    /// When each knob was last turned, to notice quick turns.
    turned: [Option<Instant>; STRIP],
    /// One worker per knob, so its steps stay in order.
    turners: [Option<Sender<(Action, String, u32)>>; STRIP],
    /// When live tiles ask again, by `feeds::key`.
    due: HashMap<String, Instant>,
    asking: Arc<Mutex<HashSet<String>>>,
    /// Since when moving pictures run, and whether one is visible.
    film: (Instant, bool),
    video: Video,
    stream: stream::Player,
    /// Which background of a page is shown, by page.
    chosen: HashMap<String, usize>,
    /// The part of a focus timer that was last announced.
    parts: HashMap<String, usize>,
}

fn moves(picture: &str) -> bool {
    let picture = cut_view(picture).1;
    is_film(picture) || is_stream(picture)
}

/// The video behind the keys.
struct Video {
    clock: Watch,
    next: Instant,
    /// Whether one is visible right now.
    on: bool,
    /// The moment the deck shows, and the one the window shows, in ms.
    at: u64,
    gui_at: u64,
    /// The same for streams, which count their pictures.
    seq: u64,
    gui_seq: u64,
    gui_next: Instant,
    /// The deck is still busy with the last picture.
    busy: Arc<AtomicBool>,
    sent: Instant,
    count: u32,
    /// Another moment was chosen, so show it even while paused.
    jump: bool,
}

impl Video {
    fn new() -> Self {
        let now = Instant::now();
        Video {
            clock: Watch { since: Some(now), ..Default::default() },
            next: now, on: false, at: 0, gui_at: 0, seq: 0, gui_seq: 0, gui_next: now, busy: Default::default(), sent: now, count: 0, jump: false,
        }
    }

    fn runs(&self) -> bool {
        self.on && (self.clock.since.is_some() || self.jump)
    }

    /// A deck that is unplugged in between never says that it is done.
    fn waits(&self) -> bool {
        self.busy.load(Ordering::Relaxed) && self.sent.elapsed() < Duration::from_secs(2)
    }
}

/// Position of knob presses in the list of held controls, after the keys.
const PUSH: usize = KEYS;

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
            held: HashMap::new(), toggles: HashMap::new(), watches: HashMap::new(), order: HashMap::new(), counters: HashMap::new(),
            alerts: HashMap::new(), last_input: Instant::now(), cpu: os::cpu_times(), ticks: 0, auto_from: None,
            flash: HashMap::new(), modes: HashMap::new(), turned: [None; STRIP], turners: Default::default(),
            due: HashMap::new(), asking: Default::default(), film: (Instant::now(), false), video: Video::new(), stream: Default::default(), chosen: HashMap::new(), parts: HashMap::new(),
        };
        e.page = e.first_page();
        e
    }

    pub fn run(mut self, rx: Receiver<Msg>) {
        let mut tick = Instant::now();
        loop {
            let now = Instant::now();
            let mut until = tick;
            if self.film.1 {
                until = until.min(now + Duration::from_millis(render::FRAME));
            }
            if self.video.runs() && !self.video.waits() {
                until = until.min(if self.video.jump { now } else { self.video.next });
            }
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
            self.ask();
            self.play();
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
        for (i, h) in std::mem::take(&mut self.held) {
            if h.momentary {
                self.momentary(i, h.tile.press, h.origin, false, Duration::ZERO);
            }
        }
    }

    // ------------------------------------------------------------ messages

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Input { input, from_gui } => self.input(input, from_gui),
            Msg::Device(d) => {
                self.connected = d.is_some();
                self.video.busy = Default::default();
                *self.hub.device.lock().unwrap() = d.clone();
                self.hub.event("device", json!(d));
                self.release_all();
                if self.connected {
                    self.last_input = Instant::now();
                    self.start_deck();
                }
            }
            Msg::Config => {
                let shown = cut_view(&self.background()).1.to_string();
                let old = std::mem::replace(&mut self.cfg, self.hub.cfg.read().unwrap().clone());
                self.hub.renderer.forget_pictures();
                if !self.profile().pages.iter().any(|p| p.id == self.page) {
                    self.page = self.first_page();
                }
                if cut_view(&self.background()).1 != shown {
                    self.play_from(Duration::ZERO, true); // a new video starts at its beginning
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
            Msg::Jump => self.video.jump = true,
            Msg::Stale(prefix) => self.due.retain(|k, _| !k.starts_with(prefix)),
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
            Msg::Sleep(off) => {
                let asleep = self.overlay == Some(Overlay::Sleep);
                match off.unwrap_or(!asleep) {
                    true => self.sleep(),
                    false if asleep => self.wake(),
                    false => {}
                }
            }
            Msg::GuiOpened => {
                self.gui = [0; TILES];
                self.hub.event("asleep", json!(self.overlay == Some(Overlay::Sleep)));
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

    /// The display and the light are off.
    fn dark(&self) -> bool {
        self.overlay.is_some_and(|o| self.screen(o).0 == "off")
    }

    fn send_light(&self) {
        if self.dark() {
            return;
        }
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
            "off" => self.raw(vec![proto::led_brightness(0), proto::sleep()]),
            "boot" => {
                self.raw(vec![proto::disconnect()]);
                self.detached = true;
            }
            "picture" if self.cfg.settings.seamless && !moves(picture) => {
                if let Some(p) = self.hub.renderer.panel(picture) {
                    self.raw(vec![proto::clear_all(), proto::flush()]);
                    self.raw(proto::background(&render::encode(&p, 200_000)));
                }
            }
            _ => {}
        }
    }

    /// Switched off by the user.
    fn sleep(&mut self) {
        if self.overlay != Some(Overlay::Sleep) {
            self.release_all(); // letting go of a key isn't noticed any more
            self.leave();
            self.enter(Overlay::Sleep);
            self.hub.event("asleep", json!(true));
        }
    }

    fn wake(&mut self) {
        self.leave();
        self.hub.event("asleep", json!(false));
        let s = &self.cfg.settings;
        if (s.lock.mode != "none" || s.lock_input) && os::is_locked() {
            self.enter(Overlay::Lock);
        }
    }

    fn leave(&mut self) {
        if let Some(o) = self.overlay.take() {
            if self.cfg.settings.seamless && self.screen(o).0 == "picture" && !moves(self.screen(o).1) {
                self.raw(vec![proto::clear_background()]);
            }
            self.last_input = Instant::now();
            self.start_deck();
        }
    }

    // ------------------------------------------------------------ once per second

    fn tick(&mut self) {
        self.ticks += 1;
        self.stream.check_fps(&self.hub, self.cfg.settings.video_fps);
        if self.video.on {
            self.hub.event("video_fps", json!(std::mem::take(&mut self.video.count)));
        }
        let s = self.cfg.settings.clone();
        let lock_matters = s.lock.mode != "none" || s.lock_input;
        let locked = lock_matters && os::is_locked();
        match (locked, self.overlay) {
            (true, Some(Overlay::Lock)) => {}
            // Stays off, but nothing may go on behind the lock screen.
            (true, Some(Overlay::Sleep)) => crate::macros::stop_all(&self.hub),
            (true, _) => {
                self.release_all();
                crate::macros::stop_all(&self.hub);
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
        self.ring_focus();
    }

    fn auto_profile(&mut self) {
        let Some(app) = os::active_app() else { return };
        if app.contains("s10-studio") || app.contains("s10 studio") {
            return; // don't switch away while the user edits a profile
        }
        let hit = self.cfg.profiles.iter()
            .find(|p| p.apps.iter().any(|a| same_app(a, &app)))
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
            let Some(t) = find_tile(&self.cfg, origin).filter(|t| matches!(t.press.kind.as_str(), "info.timer" | "game.cooldown")) else { continue };
            if w.elapsed() >= timer_length(&t.press) {
                w.rang = true;
                let path = t.press.str("sound").to_string();
                if !path.is_empty() {
                    let _ = self.hub.sound.send(crate::sound::Cmd::Play { path, volume: 1.0, again: "restart".into(), test: false });
                }
                if t.press.kind == "game.cooldown" {
                    *w = Watch::default(); // ready again
                    continue;
                }
                self.hub.toast(&format!("{} is done", if t.title.is_empty() { "Countdown" } else { &t.title }));
            }
        }
    }

    /// Says when a focus timer goes from work to break and back.
    fn ring_focus(&mut self) {
        let prefix = format!("{}/", self.cfg.active_profile);
        let mut rang = vec![];
        for (origin, w) in self.watches.iter().filter(|(o, w)| w.since.is_some() && o.starts_with(&prefix)) {
            let Some(t) = find_tile(&self.cfg, origin).filter(|t| t.press.kind == "info.focus") else { continue };
            let f = focus(&t.press, w.elapsed());
            if self.parts.insert(origin.clone(), f.part).is_some_and(|old| old != f.part) {
                rang.push((f.work, t.press.str("sound").to_string()));
            }
        }
        for (work, path) in rang {
            if !path.is_empty() {
                let _ = self.hub.sound.send(crate::sound::Cmd::Play { path, volume: 1.0, again: "restart".into(), test: false });
            }
            self.hub.toast(if work { "The break is over" } else { "Time for a break" });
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
                self.wake();
            }
            return;
        }
        match input {
            Input::Key { i, down: true } => {
                let Some(tile) = self.page().keys.get(i).cloned().flatten() else { return };
                self.press(i, tile, self.origin("k", i), false);
            }
            Input::Key { i, down: false } => self.release(i),
            Input::Touch { i } => {
                if let Some(t) = self.page().strip.get(i).cloned().flatten() {
                    self.start(t.press, self.origin("s", i));
                }
            }
            Input::Turn { i, dir } => {
                if i < STRIP {
                    self.turn(i, dir > 0);
                }
            }
            Input::Push { i, down: true } => {
                let Some(d) = self.page().dials.get(i).cloned() else { return };
                let turns = !d.push_left.is_none() || !d.push_right.is_none();
                let tile = Tile { press: d.press, hold: d.hold, ..Default::default() };
                self.press(PUSH + i, tile, self.origin("d", i), turns);
            }
            Input::Push { i, down: false } => self.release(PUSH + i),
            Input::Swipe { right } => {
                if self.cfg.settings.swipe_pages {
                    // Like on a phone: swiping left shows the next page.
                    self.turn_page(if right != self.cfg.settings.swipe_invert { -1 } else { 1 });
                }
            }
        }
    }

    fn turn(&mut self, i: usize, right: bool) {
        let Some(d) = self.page().dials.get(i).cloned() else { return };
        let origin = self.origin("d", i);
        let pushed = self.held.get(&(PUSH + i)).is_some_and(|h| !h.momentary)
            && !(d.push_left.is_none() && d.push_right.is_none());
        let mode = self.mode(&origin, &d);
        let (name, l, r) = match d.more.get(mode.wrapping_sub(1)) {
            _ if pushed => ("", &d.push_left, &d.push_right),
            Some(t) => (t.name.as_str(), &t.left, &t.right),
            None => (d.name.as_str(), &d.left, &d.right),
        };
        if pushed {
            self.held.get_mut(&(PUSH + i)).unwrap().fired = true; // turning is not a press any more
        }
        let a = if right { r } else { l }.clone();
        if a.is_none() {
            return;
        }
        let quick = self.turned[i].replace(Instant::now()).map_or(Duration::MAX, |t| t.elapsed());
        let boost = match quick.as_millis() {
            _ if !d.accel => 1,
            0..=35 => 5,
            36..=70 => 3,
            71..=120 => 2,
            _ => 1,
        };
        self.flash.insert(i, (Instant::now(), name.into(), a.clone()));
        let hub = self.hub.clone();
        let tx = self.turners[i].get_or_insert_with(|| {
            let (tx, rx) = channel::<(Action, String, u32)>();
            std::thread::spawn(move || {
                let mut next = None;
                while let Some((a, origin, mut n)) = next.take().or_else(|| rx.recv().ok()) {
                    // Steps that piled up meanwhile become one big step, so a knob never lags behind.
                    while let Ok(m) = rx.try_recv() {
                        if m.0 != a || m.1 != origin {
                            next = Some(m);
                            break;
                        }
                        n += m.2;
                    }
                    report(&hub, &origin, actions::turn(&hub, &a, &origin, n));
                }
            });
            tx
        });
        let _ = tx.send((a, origin, d.speed.clamp(1, 50) * boost));
    }

    /// The chosen function of a knob; 0 is the normal one.
    fn mode(&self, origin: &str, d: &Dial) -> usize {
        self.modes.get(origin).map_or(0, |m| m % (d.more.len() + 1))
    }

    /// `wait` delays the action until release, because holding or turning may come next.
    fn press(&mut self, i: usize, tile: Tile, origin: String, wait: bool) {
        let momentary = actions::is_momentary(&tile.press);
        let waits = !momentary && (wait || !tile.hold.kind.is_empty() || resets(&tile.press.kind));
        if momentary {
            self.momentary(i, tile.press.clone(), origin.clone(), true, Duration::ZERO);
        } else if !waits {
            self.start(tile.press.clone(), origin.clone());
        }
        self.held.insert(i, Held { tile, since: Instant::now(), origin, fired: !waits, momentary });
    }

    /// Press or release, always after the one before. Otherwise a quick tap could leave a key stuck.
    fn momentary(&mut self, i: usize, a: Action, origin: String, down: bool, wait: Duration) {
        let (hub, before) = (self.hub.clone(), self.order.remove(&i));
        self.order.insert(i, std::thread::spawn(move || {
            if let Some(b) = before {
                let _ = b.join();
            }
            std::thread::sleep(wait);
            report(&hub, &origin, actions::momentary(&hub, &a, &origin, down));
        }));
    }

    fn release(&mut self, i: usize) {
        let Some(h) = self.held.remove(&i) else { return };
        if h.momentary {
            // Games look at the keyboard once per picture, so a very quick tap is made a little longer.
            let rest = Duration::from_millis(actions::GAME_TAP).saturating_sub(h.since.elapsed());
            self.momentary(i, h.tile.press, h.origin, false, rest);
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
            } else if i < KEYS {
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
            "deck.sleep" => self.sleep(),
            "deck.brightness" => {
                let v = a.num("value", 10.0) as i32;
                let b = match a.str("mode") {
                    "down" => self.brightness as i32 - v,
                    "set" => v,
                    _ => self.brightness as i32 + v,
                };
                self.brightness = b.clamp(1, 100) as u8;
                if !self.dark() {
                    self.raw(vec![proto::brightness(self.brightness)]);
                }
                self.hub.event("brightness", json!(self.brightness));
            }
            "deck.knob" => {
                let i = match a.num("knob", 0.0) as usize {
                    0 => origin.rsplit("/d").next().and_then(|n| n.parse().ok()).unwrap_or(0),
                    n => n - 1,
                };
                let (at, Some(d)) = (self.origin("d", i), self.page().dials.get(i).cloned()) else { return };
                let m = (self.mode(&at, &d) + 1) % (d.more.len() + 1);
                let (name, show) = match d.more.get(m.wrapping_sub(1)) {
                    Some(t) => (t.name.clone(), t.right.clone()),
                    None => (d.name.clone(), d.right.clone()),
                };
                self.modes.insert(at, m);
                self.flash.insert(i, (Instant::now(), name, show));
            }
            "flow.cycle" => {
                let steps = a.steps();
                let n = self.counters.entry(format!("{origin}#")).or_default();
                let i = *n as usize;
                *n += 1.0;
                if !steps.is_empty() {
                    self.start(steps[i % steps.len()].clone(), format!("{origin}+"));
                }
            }
            "info.timer" => {
                let w = self.watches.entry(origin.into()).or_default();
                if w.rang { *w = Watch::default() } else { w.toggle() }
            }
            "game.cooldown" => {
                self.start(crate::config::act("game.key", json!({"keys": a.str("keys"), "mode": "tap"})), origin.into());
                // Pressing again while it counts must not start over.
                let w = self.watches.entry(origin.into()).or_default();
                if w.since.is_none() {
                    w.toggle();
                }
            }
            "deck.video" => match a.str("mode") {
                "restart" => self.play_from(Duration::ZERO, true),
                m @ ("forward" | "back") => {
                    if let Some((at, Some(all))) = self.position() {
                        let step = Duration::from_secs_f64(a.num("step", 10.0).clamp(0.0, 86400.0));
                        let to = if m == "back" { at.saturating_sub(step) } else { at + step };
                        self.play_from(if to < all { to } else { Duration::ZERO }, self.video.clock.since.is_some());
                    }
                }
                m => {
                    let runs = self.video.clock.since.is_some();
                    if match m { "play" => !runs, "pause" => runs, _ => true } {
                        self.video.clock.toggle();
                    }
                }
            },
            "deck.background" => {
                let n = self.page().backgrounds().len();
                if n < 2 {
                    if !origin.contains("/d") {
                        self.hub.toast("Add more backgrounds in the page settings first");
                    }
                    return;
                }
                let i = self.chosen.entry(self.page.clone()).or_default();
                *i = (*i % n + if a.str("mode") == "prev" { n - 1 } else { 1 }) % n;
                self.play_from(Duration::ZERO, true);
            }
            "info.focus" => {
                let w = self.watches.entry(origin.into()).or_default();
                w.toggle();
                let part = focus(a, w.elapsed()).part;
                self.parts.insert(origin.into(), part);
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
        let l = self.value(a, origin, st);
        Live { ring: l.bar.is_some() && a.str("look") == "ring", ..l }
    }

    fn value(&self, a: &Action, origin: &str, st: &Status) -> Live {
        let lit = |on: bool| Live { on, ..Default::default() };
        let level = |v: f32| Live { big: Some(format!("{}%", (v * 100.0).round())), bar: Some(v), ..Default::default() };
        let text = |s: String| Live { big: Some(s), ..Default::default() };
        let ask = || st.feeds.get(&feeds::key(a)).cloned();
        let now = chrono::Local::now();
        let o = &st.obs;
        match a.kind.as_str() {
            "vol.mute" => lit(st.out.muted),
            "mic.mute" | "mic.ptt" | "mic.ptm" => lit(st.mic.muted),
            "info.volume" => Live { on: st.out.muted, ..level(st.out.volume) },
            "info.mic" => Live { on: st.mic.muted, ..level(st.mic.volume) },
            "info.cpu" => level(st.cpu),
            "info.ram" => level(st.ram),
            "info.app_volume" | "info.front_volume" | "info.mixer" | "vol.app" | "vol.front" | "vol.mixer" | "discord.output" => match meters::find(st, a) {
                // The name helps where the icon is missing or several look the same.
                Some(x) => Live {
                    on: x.level.muted,
                    logo: x.logo.clone(),
                    loud: (a.kind.starts_with("info.") && a.p.get("meter") != Some(&json!(false))).then_some(x.loud),
                    big: Some(match a.kind == "info.mixer" || x.logo.is_none() && a.kind != "info.app_volume" {
                        true => format!("{}\n{}%", x.title(), (x.level.volume * 100.0).round()),
                        false => format!("{}%", (x.level.volume * 100.0).round()),
                    }),
                    ..level(x.level.volume)
                },
                None if a.kind.starts_with("info.") && (a.kind != "info.app_volume" || !a.str("app").trim().is_empty()) => text("–".into()),
                None => Live::default(),
            },
            "info.loud" => {
                let (n, muted) = if a.str("what") == "mic" { (st.loud_mic, st.mic.muted) } else { (st.loud_out, st.out.muted) };
                // Muted shows the crossed out symbol instead of an empty meter.
                Live { on: muted, art: (!muted).then_some(render::Art::Level(n)), ..Default::default() }
            }
            "info.moon" => {
                // Days since a known new moon, in rounds of 29.53 days.
                let days = (now.timestamp() - 947_182_440) as f64 / 86_400.0;
                let phase = (days / 29.530_588_853).rem_euclid(1.0);
                Live { art: Some(render::Art::Moon((phase * 60.0).round() as f32 / 60.0)), ..Default::default() }
            }
            "info.clock" if a.str("look") == "hands" => {
                let t = now.naive_local() + chrono::TimeDelta::minutes((a.num("offset", 0.0).clamp(-26.0, 26.0) * 60.0) as i64);
                let art = render::Art::Hands(t.hour() % 12, t.minute(), a.bool("seconds").then(|| t.second()));
                Live { art: Some(art), ..Default::default() }
            }
            "info.clock" => {
                let f = match (a.bool("h12"), a.bool("seconds")) {
                    (false, false) => "%H:%M",
                    (false, true) => "%H:%M:%S",
                    (true, false) => "%-I:%M\n%p",
                    (true, true) => "%-I:%M:%S\n%p",
                };
                // Another time zone is given in hours from here.
                let there = now.naive_local() + chrono::TimeDelta::minutes((a.num("offset", 0.0).clamp(-26.0, 26.0) * 60.0) as i64);
                text(there.format(f).to_string())
            }
            "info.date" => match a.str("show") {
                "weekday" => text(now.format("%A").to_string()),
                "day" => text(now.format("%-d").to_string()),
                "week" => text(now.format("Week\n%-V").to_string()),
                "month" => text(now.format("%b\n%Y").to_string()),
                "year" => {
                    let days = if chrono::NaiveDate::from_ymd_opt(now.year(), 2, 29).is_some() { 366.0 } else { 365.0 };
                    let gone = (now.ordinal0() as f32 + now.hour() as f32 / 24.0) / days;
                    // Rounded down: 100% only when the year is over.
                    Live { bar: Some(gone), ..text(format!("{}%", (gone * 100.0).floor())) }
                }
                _ => text(now.format("%a\n%d.%m.").to_string()),
            },
            "info.timer" => {
                let (w, all) = (self.watches.get(origin), timer_length(a));
                let e = w.map_or(Duration::ZERO, Watch::elapsed);
                // Rounded up, so it shows 0:00 exactly when it rings.
                let left = Duration::from_secs(all.saturating_sub(e).as_secs_f64().ceil() as u64);
                Live {
                    on: w.is_some_and(|w| w.rang || w.since.is_some()),
                    big: Some(clock(left)),
                    bar: Some(left.as_secs_f32() / all.as_secs_f32().max(1.0)),
                    ..Default::default()
                }
            }
            "game.cooldown" => match self.watches.get(origin).filter(|w| w.since.is_some()) {
                None => Live::default(),
                Some(w) => {
                    let all = timer_length(a);
                    let left = all.saturating_sub(w.elapsed()).as_secs_f64().ceil();
                    let big = if left < 60.0 { format!("{left}") } else { clock(Duration::from_secs(left as u64)) };
                    Live { big: Some(big), bar: Some((left / all.as_secs_f64()) as f32), ..Default::default() }
                }
            },
            "info.focus" => {
                let w = self.watches.get(origin);
                let f = focus(a, w.map_or(Duration::ZERO, Watch::elapsed));
                Live {
                    on: w.is_some_and(|w| w.since.is_some()) && !f.work, // green means break
                    big: Some(format!("{}\n{}", if f.work { "Focus" } else { "Break" }, clock(f.left))),
                    bar: Some(f.left.as_secs_f32() / f.all.as_secs_f32()),
                    ..Default::default()
                }
            }
            "deck.video" => lit(self.video.clock.since.is_none()),
            "sys.awake" => lit(st.awake),
            "sound.play" => lit(st.sounds.contains(a.str("path"))),
            "sound.random" | "sound.stop" => lit(!st.sounds.is_empty()),
            "sound.volume" => level(st.board),
            "info.stopwatch" => {
                let w = self.watches.get(origin);
                Live {
                    on: w.is_some_and(|w| w.since.is_some()),
                    big: Some(clock(w.map_or(Duration::ZERO, Watch::elapsed))),
                    ..Default::default()
                }
            }
            "info.counter" => {
                let v = self.counters.get(&counter_name(a, origin)).copied().unwrap_or(0.0);
                Live { big: Some(v.to_string()), ..Default::default() }
            }
            "obs.scene" => lit(o.connected && o.scene == a.str("scene")),
            "obs.record" => lit(o.recording),
            "obs.pause" => lit(o.paused),
            "obs.stream" => lit(o.streaming),
            "obs.replay" => lit(o.replay),
            "obs.vcam" => lit(o.vcam),
            "obs.studio" => lit(o.studio),
            "obs.mute" => lit(o.inputs.get(a.str("source")).copied().unwrap_or(false)),
            "flow.toggle" | "key.switch" => lit(self.toggles.get(origin).copied().unwrap_or(false)),
            "info.text" => text(match a.str("text") {
                "" => "Text".into(),
                t => t.into(),
            }),
            "info.until" => until(a.str("date"), now.naive_local()),
            "vpn.toggle" | "vpn.connect" | "vpn.disconnect" | "info.vpn" | "sys.theme" | "info.dice" | "info.locks" | "info.cover" | "info.slideshow" => ask().unwrap_or_default(),
            "macro.run" | "key.repeat" | "key.latch" | "mouse.latch" | "game.key" | "game.own" => lit(st.active.contains(origin)),
            k if k.starts_with("ha.") => ask().unwrap_or_default(),
            _ if feeds::every(a).is_some() => ask().unwrap_or_else(|| text("…".into())),
            _ => Live::default(),
        }
    }

    /// Refreshes the live tiles of the current page that are due.
    fn ask(&mut self) {
        let hidden = !self.connected || matches!(self.overlay, Some(Overlay::Sleep));
        if hidden && !self.hub.gui.load(Ordering::Relaxed) {
            self.hub.meters.want(Default::default());
            return;
        }
        let now = Instant::now();
        let page = self.page();
        let mut want = meters::Want::default();
        page.keys.iter().chain(&page.strip).flatten().for_each(|t| want.add(&t.press, true));
        for d in &page.dials {
            // Turning shows the new level at once, so it has to be known before.
            want.add(&d.right, false);
            d.more.iter().for_each(|t| want.add(&t.right, false));
        }
        let covered = self.overlay.is_some_and(|o| self.screen(o).0 != "none");
        let gui = self.hub.gui.load(Ordering::Relaxed);
        self.hub.meters.want(if covered && !gui { Default::default() } else { want });
        for t in page.keys.iter().chain(&page.strip).flatten() {
            for name in [&t.icon, &t.icon_on] {
                if name.ends_with(".gif") && self.hub.renderer.new_film(name) {
                    let (hub, name) = (self.hub.clone(), name.clone());
                    std::thread::spawn(move || {
                        hub.renderer.load_film(&name);
                        hub.send(Msg::Refresh);
                    });
                }
            }
        }
        let wanted: Vec<(String, Action, u64)> = page.keys.iter().chain(&page.strip).flatten()
            .filter_map(|t| Some((feeds::key(&t.press), t.press.clone(), feeds::every(&t.press)?)))
            .filter(|(k, ..)| self.due.get(k).is_none_or(|d| *d <= now)).collect();
        if self.due.len() > 200 {
            self.due.clear(); // left over from editing
        }
        for (key, a, secs) in wanted {
            if !self.asking.lock().unwrap().insert(key.clone()) {
                continue; // the last answer is still on its way
            }
            self.due.insert(key.clone(), now + Duration::from_secs(secs) - Duration::from_millis(200));
            let (hub, asking) = (self.hub.clone(), self.asking.clone());
            std::thread::spawn(move || {
                let r = feeds::fetch(&hub, &a);
                // Say what is wrong once, not every few seconds.
                static TOLD: Mutex<Option<String>> = Mutex::new(None);
                if let Err(e) = r.as_ref().map_err(|e| e.clone()).map(|_| ()) {
                    let mut told = TOLD.lock().unwrap();
                    if !e.is_empty() && told.as_ref() != Some(&e) {
                        eprintln!("{}: {e}", a.kind);
                        hub.toast(&e);
                        *told = Some(e);
                    }
                }
                let live = r.unwrap_or_else(|e| match e.is_empty() {
                    true => Live::default(), // nothing chosen yet, so the normal symbol is best
                    false => Live { big: Some("–".into()), ..Default::default() },
                });
                hub.update(|s| {
                    if s.feeds.len() > 200 {
                        s.feeds.clear();
                    }
                    s.feeds.insert(key.clone(), live);
                });
                asking.lock().unwrap().remove(&key);
            });
        }
    }

    /// The picture or video behind the keys.
    fn background(&self) -> String {
        let (page, i) = (self.page(), self.chosen.get(&self.page).copied().unwrap_or(0));
        let all = page.backgrounds();
        all.get(i % all.len().max(1)).map(|s| s.to_string()).unwrap_or_default()
    }

    /// The video that can be seen, on the lock screen or behind the keys.
    fn moving(&self) -> String {
        let covered = self.overlay.map(|o| self.screen(o)).filter(|s| s.0 == "picture" && moves(s.1));
        cut_view(&covered.map_or_else(|| self.background(), |s| s.1.to_string())).1.to_string()
    }

    /// Where the video is, and how long it is. Live streams have no length.
    fn position(&self) -> Option<(Duration, Option<Duration>)> {
        let name = self.moving();
        if is_stream(&name) {
            return self.stream.position(&name);
        }
        let all = self.hub.renderer.length(&name).filter(|_| is_film(&name))?;
        Some((Duration::from_millis(self.video.clock.elapsed().as_millis() as u64 % all), Some(Duration::from_millis(all))))
    }

    fn play_from(&mut self, at: Duration, runs: bool) {
        self.stream.seek(&self.moving(), at);
        self.video.clock = Watch { done: at, since: runs.then(Instant::now), ..Default::default() };
        self.video.jump = true;
    }

    /// What the strip shows while the knob below it is turned.
    fn knob(&self, i: usize, name: &str, a: &Action, st: &Status) -> (Tile, Live) {
        let shown = match a.kind.as_str() {
            k if k.starts_with("vol.") && !["vol.app", "vol.front", "vol.mixer"].contains(&k) => "info.volume",
            k if k.starts_with("mic.") => "info.mic",
            k => k,
        };
        let live = if a.kind == "deck.brightness" {
            let v = self.brightness as f32 / 100.0;
            Live { big: Some(format!("{}%", self.brightness)), bar: Some(v), ..Default::default() }
        } else if let ("deck.video", Some((at, all))) = (shown, self.position()) {
            Live { big: Some(all.map_or("Live".into(), |_| clock(at))), bar: all.map(|all| at.as_secs_f32() / all.as_secs_f32()), ..Default::default() }
        } else if shown == "deck.background" {
            let n = self.page().backgrounds().len();
            let i = self.chosen.get(&self.page).map_or(0, |i| i % n.max(1));
            Live { big: Some(format!("{} / {n}", (i + 1).min(n))), ..Default::default() }
        } else if shown.starts_with("info.") || ["vol.app", "vol.front", "vol.mixer", "discord.output", "sound.volume"].contains(&shown) {
            self.live(&Action { kind: shown.into(), p: a.p.clone() }, &self.origin("d", i), st)
        } else {
            Live::default()
        };
        let auto = || match a.str("cmd").split_once('|') {
            Some((_, label)) => label.to_string(),
            None => render::KINDS.get(&a.kind).map(|k| k.name.clone()).unwrap_or_default(),
        };
        let title = match a.kind.as_str() {
            "vol.mixer" if live.big.is_some() => String::new(), // the program's name is already there
            _ if name.is_empty() => auto(),
            _ => name.into(),
        };
        (Tile { title, press: a.clone(), title_size: 15, ..Default::default() }, live)
    }

    /// Everything that decides how a tile looks.
    fn compose(&self, i: usize, st: &Status) -> (Option<Tile>, String, Live) {
        let page = self.page();
        if self.alerts.contains_key(&i) {
            let t = Tile { icon: "lucide:triangle-exclamation-point".into(), icon_color: "#ff5464".into(), ..Default::default() };
            return (Some(t), String::new(), Live::default());
        }
        if let Some((_, name, a)) = i.checked_sub(KEYS).and_then(|n| self.flash.get(&n)).filter(|_| self.cfg.settings.knob_display) {
            let (tile, live) = self.knob(i - KEYS, name, a, st);
            return (Some(tile), self.background(), live);
        }
        let (tile, slot, n) = if i < KEYS { (&page.keys[i], "k", i) } else { (&page.strip[i - KEYS], "s", i - KEYS) };
        let mut live = tile.as_ref().map(|t| self.live(&t.press, &self.origin(slot, n), st)).unwrap_or_default();
        if let Some(t) = tile {
            let icon = if live.on && !t.icon_on.is_empty() { &t.icon_on } else { &t.icon };
            if icon.ends_with(".gif") {
                live.frame = self.hub.renderer.frame(icon, self.film.0.elapsed().as_millis() as u64);
            }
        }
        (tile.clone(), self.background(), live)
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

    /// Goes on to the next picture of a video when it is time and the deck has shown the last one.
    fn play(&mut self) {
        let now = Instant::now();
        if !self.video.runs() || now < self.video.next && !self.video.jump || self.video.waits() {
            return;
        }
        if std::mem::take(&mut self.video.jump) {
            self.video.gui_next = now;
        }
        let step = Duration::from_secs(1) / self.cfg.settings.video_fps.clamp(1, crate::film::RATE);
        // Keeps the rhythm, but never tries to catch up.
        self.video.next = if now - self.video.next < step { self.video.next + step } else { now + step };
        self.video.at = self.video.clock.elapsed().as_millis() as u64;
        let seq = self.stream.seq();
        if seq == 0 || seq != self.video.seq {
            self.video.count += 1;
        }
        self.video.seq = seq;
        // The window doesn't need more than ten.
        if now >= self.video.gui_next {
            self.video.gui_next = now + Duration::from_millis(95);
            self.video.gui_at = self.video.at;
            self.video.gui_seq = seq;
        }
    }

    fn draw(&mut self) {
        self.alerts.retain(|_, t| t.elapsed() < Duration::from_millis(1500));
        self.flash.retain(|_, f| f.0.elapsed() < Duration::from_millis(1300));
        let gui = self.hub.gui.load(Ordering::Relaxed);
        let mode = self.overlay.map(|o| self.screen(o).0.to_string());
        let seamless = self.cfg.settings.seamless && mode.as_deref() == Some("picture") && !self.overlay.is_some_and(|o| moves(self.screen(o).1));
        // "none" keeps showing the normal keys, e.g. locked without a lock picture.
        let covered = mode.as_deref().is_some_and(|m| m != "none");
        let deck = self.connected && !self.detached && !seamless && mode.as_deref() != Some("off");
        self.film.1 = false;
        let was_on = std::mem::take(&mut self.video.on);
        let mut drew = false;
        let mut wanted: Option<String> = None;
        if !deck && !gui {
            self.stream.want(&self.hub, None, false);
            return;
        }
        let st = self.hub.status.lock().unwrap().clone();
        for i in 0..TILES {
            let mut normal = self.compose(i, &st);
            self.film.1 |= normal.2.frame.is_some() && (gui || !covered);
            let mut shown = if covered { self.compose_overlay(i, self.overlay.unwrap()) } else { normal.clone() };
            for (x, at, seq, seen) in [(&mut shown, self.video.at, self.video.seq, deck), (&mut normal, self.video.gui_at, self.video.gui_seq, gui)] {
                let (view, name) = cut_view(&x.1);
                if is_stream(name) {
                    if seen && wanted.is_none() {
                        wanted = Some(name.into());
                    }
                    let ready = self.stream.picture(name).is_some();
                    self.video.on |= seen && ready;
                    x.1 = if ready { format!("{view}live#{seq}~{}", self.cfg.settings.video_dim) } else { String::new() };
                } else if is_film(name) {
                    let now = self.hub.renderer.moment(name, at);
                    self.video.on |= seen && now.is_some();
                    x.1 = now.map(|m| format!("{view}{m}~{}", self.cfg.settings.video_dim)).unwrap_or_default();
                }
            }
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
                let _ = self.hub.deck.send(Out::Tile(i, if shown.1.contains('#') { render::encode_quick } else { render::encode }(&img, MAX_JPEG)));
                self.sent[i] = hs;
                drew = true;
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
        self.stream.want(&self.hub, wanted.as_deref(), self.video.clock.since.is_none());
        if self.video.on && !was_on {
            self.video.next = Instant::now();
        }
        if drew && self.video.on {
            let (busy, hub) = (self.video.busy.clone(), self.hub.clone());
            busy.store(true, Ordering::Relaxed);
            self.video.sent = Instant::now();
            let _ = self.hub.deck.send(Out::Mark(Box::new(move || {
                busy.store(false, Ordering::Relaxed);
                hub.send(Msg::Refresh);
            })));
        }
    }
}


/// Compares a program name from the settings; `*` at the end stands for anything.
fn same_app(want: &str, app: &str) -> bool {
    let (want, app) = (want.trim().to_lowercase(), app.to_lowercase());
    match want.strip_suffix('*') {
        Some(start) => !start.is_empty() && app.starts_with(start),
        None => want.trim_end_matches(".exe") == app,
    }
}

fn until(date: &str, now: chrono::NaiveDateTime) -> Live {
    let Ok(d) = chrono::NaiveDateTime::parse_from_str(date.get(..16).unwrap_or(""), "%Y-%m-%dT%H:%M") else {
        return Live { big: Some("Pick\na date".into()), ..Default::default() };
    };
    let s = (d - now).num_seconds();
    let big = match s.abs() {
        n if n >= 86400 => format!("{} {}\n{} h", n / 86400, if n < 2 * 86400 { "day" } else { "days" }, n / 3600 % 24),
        n => clock(Duration::from_secs(n as u64)),
    };
    Live { on: s <= 0, big: Some(big), ..Default::default() }
}

fn resets(kind: &str) -> bool {
    matches!(kind, "info.focus" | "info.timer" | "info.stopwatch" | "info.counter")
}

struct Focus {
    /// Counts all parts since the start.
    part: usize,
    work: bool,
    left: Duration,
    all: Duration,
}

/// Four times work and a short break, but the fourth break is long.
fn focus(a: &Action, at: Duration) -> Focus {
    let min = |k: &str, d: f64| Duration::from_secs_f64((a.num(k, d) * 60.0).clamp(1.0, 36_000.0));
    let (work, short, long) = (min("work", 25.0), min("short", 5.0), min("long", 15.0));
    let round = work * 4 + short * 3 + long;
    let rounds = (at.as_secs_f64() / round.as_secs_f64()) as u32;
    let mut rest = at.saturating_sub(round * rounds);
    for i in 0..8 {
        let all = match i { 7 => long, i if i % 2 == 0 => work, _ => short };
        if rest < all || i == 7 {
            let left = Duration::from_secs(all.saturating_sub(rest).as_secs_f64().ceil() as u64);
            return Focus { part: rounds as usize * 8 + i, work: i % 2 == 0, left, all };
        }
        rest -= all;
    }
    unreachable!()
}

fn timer_length(a: &Action) -> Duration {
    if a.kind == "game.cooldown" {
        return Duration::from_secs_f64(a.num("seconds", 60.0).clamp(1.0, 36_000.0));
    }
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
    use std::sync::{atomic::AtomicBool, RwLock};

    struct Rig {
        hub: Shared,
        deck: Arc<Mutex<FakeDeck>>,
        events: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
        obs: Receiver<crate::obs::Cmd>,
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
        let (otx, obs) = channel();
        let events = Arc::new(Mutex::new(vec![]));
        let ev = events.clone();
        let hub = Arc::new(Hub {
            cfg: RwLock::new(cfg), secrets: Default::default(), renderer: Renderer::new(store.clone()), store,
            status: Default::default(), device: Default::default(), device_error: Default::default(),
            gui: AtomicBool::new(true), tx, deck: deck_tx, obs: otx, sound: channel().0, meters: Default::default(),
            emit: Box::new(move |n, v| ev.lock().unwrap().push((n.into(), v))),
        });
        let e = Engine::new(hub.clone());
        std::thread::spawn(move || e.run(rx));
        let deck = Arc::new(Mutex::new(FakeDeck::default()));
        let mut port = deck.clone();
        std::thread::spawn(move || crate::device::write_loop(&mut port, &deck_rx, &AtomicBool::new(false)));
        hub.send(Msg::Device(Some(DeviceInfo { name: "t".into(), serial: "".into(), firmware: "".into(), id: "".into() })));
        let r = Rig { hub, deck, events, obs };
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
            c.settings.led_on = true;
        });
        r.hub.update(|s| s.obs.connected = true);
        r.send(Input::Push { i: 0, down: true });
        r.until("off", |r| r.deck.lock().unwrap().log.contains(&"HAN".to_string()));
        r.send(Input::Push { i: 0, down: false });
        r.deck.lock().unwrap().tiles.clear();
        r.deck.lock().unwrap().log.clear();
        r.hub.cfg.write().unwrap().settings.brightness = 33;
        r.hub.send(Msg::Config);
        std::thread::sleep(Duration::from_millis(300));
        assert!(r.deck.lock().unwrap().log.is_empty() && r.deck.lock().unwrap().tiles.is_empty(), "it has to stay off");
        r.tap(0);
        r.until("awake and redrawn", |r| r.deck.lock().unwrap().tiles.len() == TILES);
        assert!(r.obs.try_recv().is_err(), "the waking press must not run the key");
        r.tap(0);
        assert!(matches!(r.obs.recv_timeout(Duration::from_secs(3)), Ok(crate::obs::Cmd::Request("ToggleRecord", _))));

        // The button in the window: off, and on again.
        let asleep = |r: &Rig| r.events.lock().unwrap().iter().rev().find(|e| e.0 == "asleep").map(|e| e.1 == true);
        for want in [true, false] {
            r.deck.lock().unwrap().log.clear();
            r.hub.send(Msg::Sleep(None));
            r.until("switched", |r| asleep(r) == Some(want) && r.deck.lock().unwrap().log.contains(&if want { "HAN" } else { "DIS" }.to_string()));
        }
        // A knob or the touch strip wakes it as well.
        for input in [Input::Turn { i: 2, dir: 1 }, Input::Touch { i: 1 }] {
            r.hub.send(Msg::Sleep(Some(true)));
            r.until("off", |r| asleep(r) == Some(true));
            r.send(input);
            r.until("on", |r| asleep(r) == Some(false));
        }
    }

    #[test]
    fn multi_action_runs_in_order_and_errors_show_on_the_key() {
        let r = rig("multi", |c, _| {
            c.profiles[0].pages[0].keys[0] = key("flow.multi", json!({"steps": [
                {"kind": "obs.scene", "p": {"scene": "A"}}, {"kind": "flow.delay", "p": {"ms": 20}}, {"kind": "obs.stream"}]}));
            c.profiles[0].pages[0].keys[1] = key("web.open", json!({}));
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

    /// Everything pressed so far on a page with this name.
    fn pressed(page: &str) -> Vec<bool> {
        let all = actions::tests::PRESSED.lock().unwrap();
        all.iter().filter(|p| p.0.contains(page)).map(|p| p.2).collect()
    }

    #[test]
    fn push_to_talk_follows_the_finger() {
        let r = rig("ptt", |c, _| {
            c.profiles[0].pages[0].id = "ptt-page".into();
            c.profiles[0].pages[0].keys[0] = key("discord.ptt", json!({}));
        });
        r.send(Input::Key { i: 0, down: true });
        r.until("talks", |_| pressed("ptt-page") == [true]);
        r.send(Input::Key { i: 0, down: false });
        r.until("stops", |_| pressed("ptt-page") == [true, false]);
        // Unplugged while held: the key must come up.
        r.send(Input::Key { i: 0, down: true });
        r.until("talks again", |_| pressed("ptt-page").len() == 3);
        r.hub.send(Msg::Device(None));
        r.until("stops when unplugged", |_| pressed("ptt-page") == [true, false, true, false]);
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

    #[test]
    fn quick_taps_never_leave_it_pressed() {
        let r = rig("quick", |c, _| {
            c.profiles[0].pages[0].id = "quick-page".into();
            c.profiles[0].pages[0].keys[0] = key("discord.ptt", json!({}));
        });
        for _ in 0..12 {
            r.tap(0);
        }
        r.until("all taps", |_| pressed("quick-page").len() == 24);
        assert!(pressed("quick-page").chunks(2).all(|c| c == [true, false]));
    }

    #[test]
    fn cooldown_counts_and_gets_ready_again() {
        let r = rig("cooldown", |c, _| c.profiles[0].pages[0].keys[0] = key("game.cooldown", json!({"seconds": 1, "keys": "F13|F13"})));
        let ready = r.tile(0);
        r.tap(0);
        r.until("counting", |r| r.tile(0) != ready);
        r.until("ready again", |r| r.tile(0) == ready);
    }

    #[test]
    fn videos_run_at_the_chosen_speed_and_pause() {
        let r = rig("video", |c, s| {
            // Not 5: the video repeats after 400 ms, so every 200 ms would always hit the same two pictures.
            c.settings.video_fps = 4;
            c.profiles[0].pages[0].wallpaper = crate::film::tests::sample(s);
            c.profiles[0].pages[0].keys[0] = key("deck.video", json!({"mode": "toggle"}));
        });
        // Tiles without a key show nothing but the video, which gets brighter and starts over.
        let seen = std::cell::RefCell::new(HashSet::new());
        r.until("all pictures", |r| {
            seen.borrow_mut().insert(r.tile(7));
            seen.borrow().iter().filter(|p| !p.is_empty()).count() >= 3
        });
        let shown = || r.events.lock().unwrap().iter().filter(|e| e.0 == "video_fps").filter_map(|e| e.1.as_u64()).collect::<Vec<_>>();
        std::thread::sleep(Duration::from_secs(3));
        assert!(shown()[1..].iter().all(|n| (2..=5).contains(n)), "{:?}", shown());
        r.tap(0);
        std::thread::sleep(Duration::from_millis(300));
        let (a, n) = (r.tile(7), shown().len());
        std::thread::sleep(Duration::from_millis(700));
        assert!(a == r.tile(7), "paused");
        r.tap(0);
        r.until("runs again", |r| r.tile(7) != a && shown().len() > n);
    }

    #[test]
    fn knobs_jump_in_videos_and_switch_backgrounds() {
        let r = rig("jump", |c, s| {
            let film = |shades: &[u8]| {
                let mut m = crate::film::Maker::new(s).unwrap();
                for (i, v) in shades.iter().enumerate() {
                    m.add((i as u32 + 1) * 100_000, crate::film::tests::shade(*v)).unwrap();
                }
                m.finish(s).unwrap()
            };
            let p = &mut c.profiles[0].pages[0];
            p.wallpaper = film(&[0, 90, 180]);
            p.wallpapers = vec![film(&[250, 40])];
            p.keys[0] = key("deck.video", json!({"mode": "pause"}));
            let jump = |mode| act("deck.video", json!({"mode": mode, "step": 100}));
            let next = |mode| act("deck.background", json!({"mode": mode}));
            p.dials[0] = Dial { left: jump("back"), right: jump("forward"), push_left: next("prev"), push_right: next("next"), ..Default::default() };
        });
        let shade = |r: &Rig| image::load_from_memory(&r.tile(7)).map_or(-1, |i| i.into_rgb8().get_pixel(50, 50).0[0] as i32);
        // Films are shown 25 % darker behind keys, but this tile has none.
        let is = |v: i32| r.until(&format!("shade {v}"), |r| (shade(r) - v).abs() < 6);
        let turn = |dir| r.send(Input::Turn { i: 0, dir });
        let (a, b, c) = (0, 90, 180);
        is(a);
        turn(1);
        is(b);
        r.tap(0); // also works while paused
        std::thread::sleep(Duration::from_millis(100));
        turn(1);
        is(c);
        turn(1);
        is(a); // past the end it starts over
        turn(1);
        is(b);
        turn(-1);
        turn(-1);
        is(a); // but it never goes back before the start
        r.send(Input::Push { i: 0, down: true });
        turn(1);
        is(250);
        turn(1);
        is(a);
        turn(-1);
        is(250);
        r.send(Input::Push { i: 0, down: false });
        turn(1);
        is(40);
    }

    #[test]
    fn focus_goes_through_work_and_breaks() {
        let a = crate::config::act("info.focus", json!({"work": 25, "short": 5, "long": 15}));
        let at = |min: u64| {
            let f = focus(&a, Duration::from_secs(min * 60));
            (f.part, f.work, f.left.as_secs() / 60)
        };
        assert_eq!([at(0), at(25), at(29), at(30)], [(0, true, 25), (1, false, 5), (1, false, 1), (2, true, 25)]);
        assert_eq!([at(114), at(115), at(129), at(130)], [(6, true, 1), (7, false, 15), (7, false, 1), (8, true, 25)]);
    }

    /// A symbol that was renamed would leave an empty key.
    #[test]
    fn symbols_named_in_the_code_exist() {
        for src in [include_str!("engine.rs"), include_str!("vpn.rs"), include_str!("feeds.rs"), include_str!("ha.rs")] {
            for part in src.split("\"lucide:").skip(1) {
                let name = part.split('"').next().unwrap();
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    assert!(render::ICONS.contains_key(&format!("lucide:{name}")), "{name}");
                }
            }
        }
    }

    /// Every action in the menu must be known to the program.
    #[test]
    fn every_catalog_action_is_implemented() {
        let src = [include_str!("actions.rs"), include_str!("engine.rs"), include_str!("ha.rs"), include_str!("feeds.rs"), include_str!("vpn.rs")].concat();
        for k in render::KINDS.keys() {
            if k.starts_with("pack.") {
                continue; // checked in presets_and_shortcuts_are_valid
            }
            let sys = k.strip_prefix("sys.");
            if let Some(s) = sys.filter(|_| !src.contains(&format!("\"{k}\""))) {
                assert!(include_str!("platform/linux.rs").contains(&format!("\"{s}\"")), "{k}");
                assert!(include_str!("platform/win.rs").contains(&format!("\"{s}\"")), "{k}");
            } else {
                assert!(src.contains(&format!("\"{k}\"")), "{k}");
            }
        }
    }

    /// Every shortcut the app offers must exist on both systems, and every preset must use known actions.
    #[test]
    fn presets_and_shortcuts_are_valid() {
        let cats: serde_json::Value = serde_json::from_str(render::CATALOG).unwrap();
        let ok = |s: &str| {
            let c = os::codes(s);
            !c.is_empty() && c.iter().all(|c| c.starts_with("Char") || os::has_key(c))
        };
        let mut packs = 0;
        for a in cats.as_array().unwrap().iter().flat_map(|c| c["actions"].as_array().unwrap()) {
            if a["kind"].as_str().unwrap().starts_with("pack.") {
                for o in a["fields"][0]["options"].as_array().unwrap() {
                    assert!(ok(o[0].as_str().unwrap()), "{o}");
                    if let Some(i) = o[2].as_str() {
                        let i = if i.contains(':') { i.into() } else { format!("lucide:{i}") };
                        assert!(render::icons_json().contains(&format!("\"{i}\"")), "{i}");
                    }
                    packs += 1;
                }
            }
        }
        assert!(packs > 200);
        let p: serde_json::Value = serde_json::from_str(render::PRESETS).unwrap();
        let check = |a: &serde_json::Value| {
            let a: Action = serde_json::from_value(a.clone()).unwrap();
            assert!(a.is_none() || render::KINDS.contains_key(&a.kind), "{a:?}");
            assert!(!a.kind.starts_with("pack.") || ok(a.str("cmd")), "{a:?}");
        };
        let names: Vec<_> = p["knobs"].as_array().unwrap().iter().map(|k| k["name"].clone()).collect();
        for k in p["knobs"].as_array().unwrap() {
            ["left", "right", "press"].iter().for_each(|x| check(&k[x]));
        }
        for v in p["profiles"].as_array().unwrap() {
            v["keys"].as_array().unwrap().iter().chain(v["strip"].as_array().unwrap()).for_each(|t| check(&t["press"]));
            assert!(v["dials"].as_array().unwrap().iter().all(|d| names.contains(d)));
        }
    }

    fn scene(name: &str) -> Action {
        act("obs.scene", json!({"scene": name}))
    }

    fn next_scene(r: &Rig) -> String {
        match r.obs.recv_timeout(Duration::from_secs(3)) {
            Ok(crate::obs::Cmd::Request(_, v)) => v["sceneName"].as_str().unwrap().into(),
            x => panic!("{x:?}"),
        }
    }

    #[test]
    fn knobs_do_more_than_turn() {
        let r = rig("knobs", |c, _| {
            c.profiles[0].pages[0].dials[1] = Dial {
                left: scene("left"), right: scene("right"), press: act("deck.knob", json!({"knob": "0"})), hold: scene("hold"),
                push_right: scene("push"), speed: 2,
                more: vec![crate::config::Turn { name: "B".into(), left: scene("left2"), right: scene("right2") }],
                ..Default::default()
            };
        });
        r.hub.update(|s| s.obs.connected = true);
        let normal = r.tile(KEYS + 1);
        r.send(Input::Turn { i: 1, dir: 1 });
        assert_eq!((next_scene(&r), next_scene(&r)), ("right".into(), "right".into()));
        r.until("strip shows the knob", |r| r.tile(KEYS + 1) != normal);
        // Turning while held is its own function, and is not a press.
        r.send(Input::Push { i: 1, down: true });
        r.send(Input::Turn { i: 1, dir: 1 });
        assert_eq!((next_scene(&r), next_scene(&r)), ("push".into(), "push".into()));
        r.send(Input::Push { i: 1, down: false });
        r.send(Input::Turn { i: 1, dir: -1 });
        assert_eq!((next_scene(&r), next_scene(&r)), ("left".into(), "left".into()));
        r.send(Input::Push { i: 1, down: true });
        assert_eq!(next_scene(&r), "hold");
        r.send(Input::Push { i: 1, down: false });
        // A short press goes to the second function.
        r.send(Input::Push { i: 1, down: true });
        r.send(Input::Push { i: 1, down: false });
        std::thread::sleep(Duration::from_millis(100));
        r.send(Input::Turn { i: 1, dir: 1 });
        assert_eq!((next_scene(&r), next_scene(&r)), ("right2".into(), "right2".into()));
        r.until("strip is normal again", |r| r.tile(KEYS + 1) == normal);
    }

    #[test]
    fn cycle_runs_one_action_per_press() {
        let r = rig("cycle", |c, _| {
            c.profiles[0].pages[0].keys[0] = key("flow.cycle", json!({"steps": [scene("a"), scene("b")]}));
        });
        r.hub.update(|s| s.obs.connected = true);
        for want in ["a", "b", "a"] {
            r.tap(0);
            assert_eq!(next_scene(&r), want);
        }
    }

    #[test]
    fn endless_macros_stop_on_the_second_press() {
        let r = rig("macro", |c, _| {
            let p = json!({"repeat": "toggle", "events": [{"t": "wait", "ms": 10}]});
            c.profiles[0].pages[0].keys[0] = key("macro.run", p);
            let p = json!({"repeat": "held", "events": [{"t": "wait", "ms": 10}]});
            c.profiles[0].pages[0].keys[1] = key("macro.run", p);
        });
        let running = |r: &Rig| r.hub.status.lock().unwrap().active.len();
        let off = r.tile(0);
        r.tap(0);
        r.until("runs and shows it", |r| running(r) == 1 && r.tile(0) != off);
        r.tap(0);
        r.until("stopped", |r| running(r) == 0);
        r.send(Input::Key { i: 1, down: true });
        r.until("runs while held", |r| running(r) == 1);
        r.send(Input::Key { i: 1, down: false });
        r.until("stops on release", |r| running(r) == 0);
    }

    #[test]
    fn home_assistant_controls_and_shows_a_light() {
        use std::io::{BufRead, BufReader, Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap().to_string();
        let calls = Arc::new(Mutex::new(vec![]));
        let log = calls.clone();
        std::thread::spawn(move || {
            let mut level = 0;
            for mut c in server.incoming().flatten() {
                let mut b = BufReader::new(c.try_clone().unwrap());
                let (mut first, mut len, mut auth) = (String::new(), 0, false);
                b.read_line(&mut first).unwrap();
                loop {
                    let mut l = String::new();
                    b.read_line(&mut l).unwrap();
                    let l = l.trim().to_lowercase();
                    if l.is_empty() { break }
                    auth |= l == "authorization: bearer secret";
                    if let Some(n) = l.strip_prefix("content-length: ") { len = n.parse().unwrap() }
                }
                let mut body = vec![0; len];
                b.read_exact(&mut body).unwrap();
                if first.starts_with("POST") {
                    level = 128;
                    log.lock().unwrap().push(format!("{} {}", first.split(' ').nth(1).unwrap(), String::from_utf8(body).unwrap()));
                }
                let state = if level > 0 { "on" } else { "off" };
                let out = json!({"state": state, "attributes": {"brightness": level}}).to_string();
                let code = if auth { "200 OK" } else { "401 Unauthorized" };
                write!(c, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).unwrap();
            }
        });
        let r = rig("ha", |c, _| {
            c.settings.ha_url = at;
            c.profiles[0].pages[0].keys[0] = key("ha.brightness", json!({"entity": "light.desk", "mode": "up", "value": 10}));
        });
        r.hub.secrets.lock().unwrap().ha_token = "secret".into();
        r.hub.send(Msg::Stale("ha."));
        let shown = |r: &Rig, t: &str| r.hub.status.lock().unwrap().feeds.values().any(|l| l.big.as_deref() == Some(t));
        std::thread::sleep(Duration::from_millis(1100));
        r.hub.send(Msg::Stale("ha."));
        r.until("off", |r| shown(r, "Off"));
        r.tap(0);
        r.until("on", |r| shown(r, "50%"));
        let c = calls.lock().unwrap();
        assert!(c[0].starts_with("/api/services/light/turn_on"), "{c:?}");
        assert!(c[0].contains("light.desk") && c[0].contains("brightness_step_pct"), "{c:?}");
    }

    #[test]
    fn program_names_and_dates() {
        assert!(same_app("GIMP*", "gimp-3.0") && same_app("mspaint.exe", "MSPaint") && !same_app("*", "x") && !same_app("gimp", "gimp-3"));
        let now = chrono::NaiveDateTime::parse_from_str("2026-01-01T10:00", "%Y-%m-%dT%H:%M").unwrap();
        assert_eq!(until("2026-01-03T12:30", now).big.as_deref(), Some("2 days\n2 h"));
        assert_eq!(until("2026-01-01T11:00", now).big.as_deref(), Some("1:00:00"));
        assert!(until("2025-12-31T10:00", now).on);
    }
}
