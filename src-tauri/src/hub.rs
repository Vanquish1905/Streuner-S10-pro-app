//! State shared by all threads.

use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
    Arc, Mutex, RwLock,
};

use crate::{
    config::{Action, Config, Secrets, Store},
    device, meters, obs,
    platform::Level,
    protocol::Input,
    render::{Live, Renderer},
    sound,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub out: Level,
    pub mic: Level,
    /// Programs that play sound, only while the deck shows one of them.
    pub apps: Vec<meters::AppSound>,
    /// The program in front, while something needs it.
    pub front: String,
    /// How loud it is right now, 0 to `meters::STEPS`.
    pub loud_out: u8,
    pub loud_mic: u8,
    pub cpu: f32,
    pub ram: f32,
    pub obs: obs::State,
    /// Sounds of the soundboard that play, and its volume.
    pub sounds: BTreeSet<String>,
    pub board: f32,
    /// The PC is kept from falling asleep.
    pub awake: bool,
    /// Answers for live tiles, by `feeds::key`.
    pub feeds: BTreeMap<String, Live>,
    /// Controls whose macro is running or whose key is held down.
    pub active: BTreeSet<Origin>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DeviceInfo {
    pub name: String,
    pub serial: String,
    pub firmware: String,
    pub id: String,
}

/// Which control an action belongs to, e.g. "main/home/k3".
pub type Origin = String;

#[derive(Debug)]
pub enum Msg {
    Input { input: Input, from_gui: bool },
    Device(Option<DeviceInfo>),
    /// Settings or keys changed.
    Config,
    /// Something shown on a key changed.
    Refresh,
    /// A stream shows its first picture.
    Jump,
    /// Page, brightness and similar actions that only the engine can do.
    Deck(Action, Origin),
    Failed(Origin),
    /// Live tiles of this kind should ask again soon.
    Stale(&'static str),
    Goto { profile: String, page: String },
    /// Switches the deck off or on; `None` changes to the other.
    Sleep(Option<bool>),
    GuiOpened,
    BootPicture(Vec<u8>, Sender<Result<(), String>>),
    TestSeamless,
    Quit(Sender<()>),
}

pub struct Hub {
    pub cfg: RwLock<Config>,
    pub secrets: Mutex<Secrets>,
    pub store: Store,
    pub renderer: Renderer,
    pub status: Mutex<Status>,
    pub device: Mutex<Option<DeviceInfo>>,
    pub device_error: Mutex<String>,
    pub gui: AtomicBool,
    pub tx: Sender<Msg>,
    pub deck: Sender<device::Out>,
    pub obs: Sender<obs::Cmd>,
    pub sound: Sender<sound::Cmd>,
    pub meters: meters::Signal,
    #[allow(clippy::type_complexity)]
    pub emit: Box<dyn Fn(&str, Value) + Send + Sync>,
}

impl Hub {
    pub fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
    }

    /// Changes the live status and redraws only if something is different.
    pub fn update(&self, f: impl FnOnce(&mut Status)) {
        let mut s = self.status.lock().unwrap();
        let old = s.clone();
        f(&mut s);
        if *s == old {
            return;
        }
        let services = s.obs != old.obs;
        let o = json!(s.obs);
        drop(s);
        if services {
            self.event("services", json!({"obs": o}));
        }
        self.send(Msg::Refresh);
    }

    /// Tells the GUI, if it is open.
    pub fn event(&self, name: &str, v: Value) {
        if self.gui.load(Ordering::Relaxed) {
            (self.emit)(name, v);
        }
    }

    pub fn toast(&self, text: &str) {
        self.event("toast", json!(text));
    }
}

pub type Shared = Arc<Hub>;
