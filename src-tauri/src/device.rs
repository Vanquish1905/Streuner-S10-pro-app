//! Finds the deck, reads its controls and writes pictures to it.

use hidapi::{HidApi, HidDevice};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender},
        Arc,
    },
    time::{Duration, Instant},
};

use crate::{
    hub::{DeviceInfo, Msg, Shared},
    protocol::{self as proto, Packet},
};

pub enum Out {
    /// JPEG for one tile. Shown together with everything else that is queued.
    Tile(usize, Vec<u8>),
    Raw(Vec<Packet>),
    /// Called when everything before it was written.
    Mark(Box<dyn FnOnce() + Send>),
    Boot(Vec<Packet>, Sender<Result<(), String>>),
    /// Says goodbye to the deck and confirms.
    Close(Sender<()>),
}

pub trait Port {
    fn write(&mut self, p: &[u8]) -> Result<(), String>;
}

impl Port for HidDevice {
    fn write(&mut self, p: &[u8]) -> Result<(), String> {
        match HidDevice::write(self, p) {
            Ok(n) if n >= p.len() - 1 => Ok(()),
            Ok(n) => Err(format!("short write ({n} bytes)")),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The deck resets itself if it hears nothing for 15 seconds.
const HEARTBEAT: Duration = Duration::from_secs(6);

fn write_all(port: &mut dyn Port, packets: &[Packet]) -> Result<(), String> {
    packets.iter().try_for_each(|p| port.write(p))
}

/// Sends queued work until the deck disappears (`Err`) or the app ends (`Ok`).
pub fn write_loop(port: &mut dyn Port, rx: &Receiver<Out>, gone: &AtomicBool) -> Result<(), String> {
    let mut tiles: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    let mut last = Instant::now();
    loop {
        let mut next = match rx.recv_timeout(HEARTBEAT.saturating_sub(last.elapsed()).min(Duration::from_secs(1))) {
            Ok(o) => Some(o),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        if gone.load(Ordering::Relaxed) {
            return Err("disconnected".into());
        }
        // Take everything that is waiting, so a tile that changed twice is only sent once.
        while let Some(o) = next.take() {
            if let Out::Tile(i, jpeg) = o {
                tiles.insert(i, jpeg);
            } else {
                show(port, &mut tiles)?;
                match o {
                    Out::Raw(p) => write_all(port, &p)?,
                    Out::Mark(f) => f(),
                    Out::Boot(p, done) => {
                        let r = write_all(port, &p);
                        // Give the firmware time to store it before anything else arrives.
                        std::thread::sleep(Duration::from_millis(1500));
                        let _ = done.send(r.clone());
                        r?;
                    }
                    Out::Close(done) => {
                        let r = port.write(&proto::disconnect());
                        let _ = done.send(());
                        return r;
                    }
                    Out::Tile(..) => unreachable!(),
                }
            }
            last = Instant::now();
            next = rx.try_recv().ok();
        }
        show(port, &mut tiles)?;
        if last.elapsed() >= HEARTBEAT {
            port.write(&proto::heartbeat())?;
            last = Instant::now();
        }
    }
}

fn show(port: &mut dyn Port, tiles: &mut BTreeMap<usize, Vec<u8>>) -> Result<(), String> {
    if tiles.is_empty() {
        return Ok(());
    }
    for (i, jpeg) in std::mem::take(tiles) {
        write_all(port, &proto::image(i, &jpeg))?;
    }
    port.write(&proto::flush())
}

fn find(api: &HidApi) -> Option<(std::ffi::CString, DeviceInfo)> {
    let mut hits: Vec<_> = api
        .device_list()
        .filter_map(|d| Some((proto::device_name(d.vendor_id(), d.product_id())?, d)))
        .filter(|(_, d)| d.usage_page() == proto::USAGE_PAGE || d.usage_page() == 0 && d.interface_number() == 0)
        .collect();
    hits.sort_by_key(|(_, d)| (d.usage_page() != proto::USAGE_PAGE, d.usage() != proto::USAGE));
    let (name, d) = hits.first()?;
    Some((
        d.path().to_owned(),
        DeviceInfo {
            name: name.to_string(),
            serial: d.serial_number().unwrap_or("").into(),
            firmware: String::new(),
            id: format!("{:04x}:{:04x}", d.vendor_id(), d.product_id()),
        },
    ))
}

fn firmware(d: &HidDevice) -> String {
    let mut b = [0u8; 64];
    b[0] = 1;
    let n = d.get_feature_report(&mut b).unwrap_or(0);
    b[..n].iter().filter(|c| c.is_ascii_graphic()).map(|c| *c as char).collect()
}

fn read_loop(d: HidDevice, hub: &Shared, gone: &AtomicBool) {
    let mut buf = [0u8; 1024];
    let mut swiped: Option<Instant> = None;
    while !gone.load(Ordering::Relaxed) {
        match d.read_timeout(&mut buf, 1000) {
            Ok(0) => {}
            Ok(n) => {
                let Some(input) = proto::decode(&buf[..n]) else {
                    if buf[..n].iter().any(|b| *b != 0) {
                        hub.event("raw", serde_json::json!(crate::config::hex(&buf[..n.min(20)])));
                    }
                    continue;
                };
                // Firmwares differ in whether a swipe is one report or a press/release pair.
                if matches!(input, proto::Input::Swipe { .. }) {
                    if swiped.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
                        continue;
                    }
                    swiped = Some(Instant::now());
                }
                hub.send(Msg::Input { input, from_gui: false });
            }
            Err(_) => break,
        }
    }
    gone.store(true, Ordering::Relaxed);
}

fn set_error(hub: &Shared, e: String) {
    let mut cur = hub.device_error.lock().unwrap();
    if *cur != e {
        *cur = e.clone();
        drop(cur);
        hub.event("device_error", serde_json::json!(e));
    }
}

/// Runs for the whole life of the app: waits for the deck and reconnects when it is plugged in again.
pub fn run(hub: Shared, rx: Receiver<Out>) {
    if std::env::var_os("S10_SIMULATE").is_some() {
        return simulate(hub, rx);
    }
    let mut api = match HidApi::new() {
        Ok(a) => a,
        Err(e) => return set_error(&hub, e.to_string()),
    };
    loop {
        let _ = api.refresh_devices();
        if let Some((path, mut info)) = find(&api) {
            match (api.open_path(&path), api.open_path(&path)) {
                (Ok(mut w), Ok(r)) => {
                    set_error(&hub, String::new());
                    info.firmware = firmware(&w);
                    while rx.try_recv().is_ok() {}
                    let gone = Arc::new(AtomicBool::new(false));
                    let reader = {
                        let (hub, gone) = (hub.clone(), gone.clone());
                        std::thread::spawn(move || read_loop(r, &hub, &gone))
                    };
                    hub.send(Msg::Device(Some(info)));
                    let end = write_loop(&mut w, &rx, &gone);
                    gone.store(true, Ordering::Relaxed);
                    let _ = reader.join();
                    if end.is_ok() {
                        return;
                    }
                    hub.send(Msg::Device(None));
                }
                (Err(e), _) | (_, Err(e)) => set_error(&hub, format!("Found the {}, but can't open it: {e}", info.name)),
            }
        } else {
            set_error(&hub, String::new());
        }
        // Drop work for a deck that isn't there, but still react to the app closing.
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(Out::Close(done)) => {
                    let _ = done.send(());
                    return;
                }
                Ok(Out::Boot(_, done)) => drop(done.send(Err("The deck is not connected".into()))),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// A deck without hardware, for trying the app and for tests: S10_SIMULATE=1.
fn simulate(hub: Shared, rx: Receiver<Out>) {
    struct Nothing;
    impl Port for Nothing {
        fn write(&mut self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
    }
    hub.send(Msg::Device(Some(DeviceInfo {
        name: "Virtual S10 Pro".into(), serial: "SIM".into(), firmware: "simulated".into(), id: "0000:0000".into(),
    })));
    let _ = write_loop(&mut Nothing, &rx, &AtomicBool::new(false));
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::{collections::HashMap, sync::mpsc::channel, sync::Mutex};

    /// Parses the packets like the real firmware does.
    #[derive(Default)]
    pub struct FakeDeck {
        pub tiles: HashMap<u8, Vec<u8>>,
        pub boot: Option<Vec<u8>>,
        pub log: Vec<String>,
        upload: Option<(String, u8, usize, Vec<u8>)>,
        pub fail: bool,
    }

    impl Port for Arc<Mutex<FakeDeck>> {
        fn write(&mut self, p: &[u8]) -> Result<(), String> {
            let mut me = self.lock().unwrap();
            if me.fail {
                return Err("unplugged".into());
            }
            assert_eq!((p.len(), p[0]), (proto::REPORT, 0));
            let p = &p[1..];
            if let Some((cmd, slot, len, mut data)) = me.upload.take() {
                data.extend_from_slice(p);
                if data.len() < len {
                    me.upload = Some((cmd, slot, len, data));
                    return Ok(());
                }
                assert!(data[len..].iter().all(|b| *b == 0));
                data.truncate(len);
                assert!(data.ends_with(&[0xff, 0xd9]), "firmware drops anything but complete pictures");
                if cmd == "BAT" { me.tiles.insert(slot, data); } else if cmd == "LOG" { me.boot = Some(data); }
                return Ok(());
            }
            assert_eq!(&p[..5], b"CRT\0\0", "command expected");
            let name: String = p[5..].iter().take_while(|b| b.is_ascii_uppercase()).map(|b| *b as char).collect();
            match name.as_str() {
                "BAT" => me.upload = Some((name.clone(), p[12], u16::from_be_bytes([p[10], p[11]]) as usize, vec![])),
                "LOG" => me.upload = Some((name.clone(), 0, u32::from_be_bytes(p[8..12].try_into().unwrap()) as usize, vec![])),
                "BGPIC" => me.upload = Some((name.clone(), 0, u32::from_be_bytes(p[10..14].try_into().unwrap()) as usize, vec![])),
                "CLE" if p[11] == 0xff => me.tiles.clear(),
                "CLE" if p[10] == b'D' => { me.log.push("DC".into()); return Ok(()); }
                _ => {}
            }
            me.log.push(name);
            Ok(())
        }
    }

    #[test]
    fn newest_picture_wins_and_is_shown_once() {
        let deck = Arc::new(Mutex::new(FakeDeck::default()));
        let (tx, rx) = channel();
        let jpeg = |n: usize| { let mut v = vec![1; n]; v.extend([0xff, 0xd9]); v };
        tx.send(Out::Tile(0, jpeg(10))).unwrap();
        tx.send(Out::Tile(0, jpeg(3000))).unwrap();
        tx.send(Out::Tile(12, jpeg(1022))).unwrap();
        let (done, closed) = channel();
        tx.send(Out::Close(done)).unwrap();
        write_loop(&mut deck.clone(), &rx, &AtomicBool::new(false)).unwrap();
        closed.recv().unwrap();
        let d = deck.lock().unwrap();
        assert_eq!(d.log, ["BAT", "BAT", "STP", "DC"]);
        assert_eq!((d.tiles[&11].len(), d.tiles[&3].len()), (3002, 1024));
    }

    #[test]
    fn reports_a_lost_deck() {
        let deck = Arc::new(Mutex::new(FakeDeck { fail: true, ..Default::default() }));
        let (tx, rx) = channel();
        tx.send(Out::Raw(vec![proto::wake()])).unwrap();
        assert!(write_loop(&mut deck.clone(), &rx, &AtomicBool::new(false)).is_err());
    }
}
