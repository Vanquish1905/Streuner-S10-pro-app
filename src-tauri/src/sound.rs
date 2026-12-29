//! Soundboard. The audio device is only open while something plays.

use rodio::{
    cpal::traits::{DeviceTrait, HostTrait},
    source::UniformSourceIterator,
    Decoder, OutputStream, OutputStreamHandle, Sink, Source,
};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{BufReader, Cursor, Read, Seek},
    process::Stdio,
    sync::{atomic::Ordering::Relaxed, mpsc::{Receiver, RecvTimeoutError}, Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{
    config::{Sound, Store},
    film,
    hub::Shared,
    platform::{self as os, Res},
    stream, tools,
};

/// Ready-made sounds are kept on keys as this and their id.
pub const OURS: &str = "s10:";
/// Sounds are cut after this many seconds.
const MOST: u32 = 600;
/// Files up to this size that the app can play itself are kept as they are.
const BIG: u64 = 25 << 20;
pub const FILES: [&str; 5] = ["mp3", "wav", "ogg", "flac", "aac"];

pub static LIST: &str = include_str!("../../shared/sounds.json");

macro_rules! ours {
    ($($id:literal)*) => { &[$(($id, include_bytes!(concat!("../assets/sounds/", $id, ".ogg")) as &[u8])),*] };
}
static DATA: &[(&str, &[u8])] = ours!(
    "airhorn" "sadtrombone" "rimshot" "boom" "dundundun" "recordscratch" "crickets" "fart" "longfart" "boing"
    "bonk" "fall" "slideup" "suspense" "sadviolin" "shave" "nana" "applause" "drumroll" "tada" "fanfare" "circus"
    "dramaorgan" "coin" "levelup" "powerup" "jump" "laser" "explosion" "gameover" "rocket" "sword" "correct"
    "wrong" "ding" "boxingbell" "cash" "doorbell" "knock" "alarm" "siren" "countdown" "phone" "clock" "beethoven"
    "valkyries" "mountainking" "cancan" "williamtell" "bridal" "hallelujah" "sunrise" "funeral" "doomchoir"
    "odetojoy" "thunder" "heartbeat" "horrorwind" "jumpscare" "magic" "whoosh" "typing" "v-bruh" "v-nope"
    "v-letsgo" "v-skill" "v-gg" "v-why" "v-lag" "v-self" "v-mute" "v-snack"
);

#[derive(Debug)]
pub enum Cmd {
    /// `path` is a sound of the library ("s10:…" or "file:…") or the path of a file.
    /// `test`: only on this PC's speakers, for trying it out in the window.
    Play { path: String, volume: f32, again: String, test: bool },
    /// Stops this sound, or all of them.
    Stop(Option<String>),
    /// Changes the volume of the whole soundboard; 1.0 is 100%.
    Volume(os::Change),
    /// The settings changed.
    Config,
    Quit(std::sync::mpsc::Sender<()>),
}

trait Bytes: Read + Seek + Send + Sync {}
impl<T: Read + Seek + Send + Sync> Bytes for T {}

type Pcm = Box<dyn Source<Item = f32> + Send>;

/// `None` for everything it can't read. MP4 is one of those: the library panics instead of refusing it.
fn decoder<R: Read + Seek + Send + Sync + 'static>(mut data: R) -> Option<Decoder<R>> {
    let mut head = [0; 12];
    let n = data.read(&mut head).ok()?;
    data.rewind().ok()?;
    if n < 12 || &head[4..8] == b"ftyp" {
        return None;
    }
    Decoder::new(data).ok()
}

/// The decoded sound, from `start` to `end` in seconds (0 = its end).
fn open(store: &Store, name: &str, start: f32, end: f32) -> Res<Pcm> {
    let data: Box<dyn Bytes> = if let Some(id) = name.strip_prefix(OURS) {
        Box::new(Cursor::new(DATA.iter().find(|d| d.0 == id).ok_or("This sound doesn't exist any more")?.1))
    } else {
        let path = match name.strip_prefix("file:") {
            Some(n) => store.asset(n).ok_or("This sound doesn't exist any more")?,
            None => name.into(),
        };
        Box::new(File::open(&path).map_err(|_| match name.starts_with("file:") {
            true => "This sound was deleted".into(),
            false => format!("Sound file not found: {name}"),
        })?)
    };
    let mut s = decoder(BufReader::new(data)).ok_or("This sound can't be played. Add it in the soundboard, which can convert it.")?.convert_samples::<f32>();
    let from = Duration::from_secs_f32(start.max(0.0));
    // Jumping is much faster, but not every file can do it, and the OGG reader panics.
    let jumps = [".mp3", ".wav", ".flac"].iter().any(|e| name.to_lowercase().ends_with(e));
    if start > 0.0 && !(jumps && start > 20.0 && s.try_seek(from).is_ok()) {
        // Done here and not while playing, where it would make a gap.
        let n = (from.as_secs_f64() * s.sample_rate() as f64) as usize * s.channels() as usize;
        s.by_ref().take(n).for_each(drop);
    }
    Ok(if end > start { Box::new(s.take_duration(Duration::from_secs_f32(end - start))) } else { Box::new(s) })
}

struct Voice {
    name: String,
    /// Without the volume of the whole soundboard.
    volume: f32,
    again: bool,
    test: bool,
    cut: (f32, f32),
    sink: Sink,
    /// The same for the others.
    second: Option<Second>,
}

enum Second {
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Sink(Sink),
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Pipe(Arc<Mutex<Pipe>>),
}

/// A sound on its way to one device of PulseAudio or PipeWire.
struct Pipe {
    volume: f32,
    stop: bool,
}

impl Second {
    fn volume(&self, v: f32) {
        match self {
            Second::Sink(s) => s.set_volume(v),
            Second::Pipe(p) => p.lock().unwrap().volume = v,
        }
    }
}

impl Drop for Second {
    fn drop(&mut self) {
        if let Second::Pipe(p) = self {
            p.lock().unwrap().stop = true;
        }
    }
}

/// Plays through `pacat`, because the usual way only knows the standard device there.
fn pipe(store: &Store, name: &str, cut: (f32, f32), again: bool, volume: f32, device: &str) -> Res<Second> {
    let mut pcm = UniformSourceIterator::<_, f32>::new(open(store, name, cut.0, cut.1)?, 2, 48_000);
    let mut child = os::tool("pacat")
        .args(["--playback", "--raw", "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=60", "--client-name=S10 Studio", "--stream-name=Soundboard"])
        .arg(format!("--device={device}")).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|_| "pacat is missing. Install pulseaudio-utils to let others hear your sounds.")?;
    let p = Arc::new(Mutex::new(Pipe { volume, stop: false }));
    let (common, store, name) = (p.clone(), store.clone(), name.to_string());
    std::thread::spawn(move || {
        let mut to = child.stdin.take().unwrap();
        let mut buf = Vec::with_capacity(3840);
        loop {
            let v = { let p = common.lock().unwrap(); if p.stop { break } p.volume };
            buf.clear();
            // 20 ms at a time, so stopping and volume follow at once.
            for x in pcm.by_ref().take(1920) {
                buf.extend_from_slice(&((x * v).clamp(-1.0, 1.0) * 32767.0).to_le_i16());
            }
            if buf.is_empty() {
                match again.then(|| open(&store, &name, cut.0, cut.1)) {
                    Some(Ok(s)) => { pcm = UniformSourceIterator::new(s, 2, 48_000); continue }
                    _ => break,
                }
            }
            if std::io::Write::write_all(&mut to, &buf).is_err() {
                break;
            }
        }
        if common.lock().unwrap().stop {
            let _ = child.kill();
        }
        drop(to); // lets it play the rest
        let _ = child.wait();
    });
    Ok(Second::Pipe(p))
}

trait Le {
    fn to_le_i16(self) -> [u8; 2];
}
impl Le for f32 {
    fn to_le_i16(self) -> [u8; 2] {
        (self as i16).to_le_bytes()
    }
}

type Out = (OutputStream, OutputStreamHandle);

fn device(name: &str) -> Res<Out> {
    let gone = || format!("{name} was not found, so others can't hear your sounds. Choose another device in the soundboard.");
    let d = rodio::cpal::default_host().output_devices().map_err(|_| gone())?.find(|d| d.name().is_ok_and(|n| n == name)).ok_or_else(gone)?;
    OutputStream::try_from_device(&d).map_err(|_| gone())
}

/// Devices the soundboard can play on as well: what to store and what to show.
pub fn devices() -> Vec<(String, String)> {
    if cfg!(target_os = "linux") {
        let all = os::audio_devices(false).unwrap_or_default();
        return all.into_iter().filter(|d| d.id != os::BOARD).map(|d| (d.id, d.name)).collect();
    }
    let all = rodio::cpal::default_host().output_devices();
    all.into_iter().flatten().filter_map(|d| d.name().ok()).map(|n| (n.clone(), n)).collect()
}

/// The device that others hear, if it is there.
fn target(chosen: &str) -> Option<&str> {
    match chosen {
        "" => None,
        "virtual" => Some(os::BOARD),
        d => Some(d),
    }
}

pub fn run(rx: Receiver<Cmd>, hub: Shared) {
    let fail = |e: String| hub.toast(&e);
    let mut out: Option<Out> = None;
    let mut other: Option<Out> = None;
    let mut playing: Vec<Voice> = Vec::new();
    // The virtual microphone is on.
    let mut mic = false;
    let mut master = hub.cfg.read().unwrap().settings.sound_volume.min(200) as f32 / 100.0;
    let mut unsaved: Option<Instant> = None;
    hub.update(|s| s.board = master);
    let settings = || { let c = hub.cfg.read().unwrap(); (c.settings.sound_volume.min(200) as f32 / 100.0, c.settings.sound_out.clone()) };
    let prepare = |mic: &mut bool, out: &str, told: bool| {
        let want = out == "virtual";
        if want != *mic {
            match os::virtual_mic(want) {
                Ok(()) => *mic = want,
                Err(e) if told => hub.toast(&e),
                Err(_) => {}
            }
        }
    };
    prepare(&mut mic, &settings().1, false);
    loop {
        let wait = if !playing.is_empty() { Duration::from_millis(80) } else if unsaved.is_some() || out.is_some() { Duration::from_millis(500) } else { Duration::from_secs(86400) };
        let cmd = match rx.recv_timeout(wait) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => None,
            Err(_) => return,
        };
        let idle = cmd.is_none() && playing.is_empty();
        for v in playing.iter().filter(|v| v.again && v.sink.len() < 2) {
            if let Ok(s) = open(&hub.store, &v.name, v.cut.0, v.cut.1) {
                v.sink.append(s);
            }
        }
        playing.retain(|p| !p.sink.empty());
        match cmd {
            Some(Cmd::Stop(None)) => playing.clear(),
            Some(Cmd::Stop(Some(n))) => playing.retain(|p| p.name != n),
            Some(Cmd::Quit(done)) => {
                playing.clear();
                prepare(&mut mic, "", false);
                if unsaved.is_some() {
                    keep(&hub, master);
                }
                let _ = done.send(());
                return;
            }
            Some(Cmd::Volume(c)) => {
                master = match c {
                    os::Change::Set(v) => v,
                    os::Change::Add(v) => master + v,
                    os::Change::Mute(_) => master,
                }.clamp(0.0, 2.0);
                unsaved = Some(Instant::now());
            }
            Some(Cmd::Config) => {
                let (v, to) = settings();
                if unsaved.is_none() {
                    master = v;
                }
                other = None;
                prepare(&mut mic, &to, true);
            }
            Some(Cmd::Play { path, volume, again, test }) => {
                let was = playing.iter().any(|p| p.name == path);
                if again != "overlap" {
                    playing.retain(|p| p.name != path);
                }
                if !(was && (again == "stop" || again == "loop")) {
                    if out.is_none() {
                        out = OutputStream::try_default().ok();
                    }
                    let to = settings().1;
                    if !test {
                        prepare(&mut mic, &to, true);
                    }
                    let mine = hub.cfg.read().unwrap().sounds.iter().find(|s| s.file == path).cloned().unwrap_or_default();
                    let (volume, cut, again) = (volume * mine.volume as f32 / 100.0, (mine.start, mine.end), again == "loop");
                    let new = |h: &OutputStreamHandle| {
                        let sink = Sink::try_new(h).map_err(|e| e.to_string())?;
                        sink.set_volume(volume * master);
                        sink.append(open(&hub.store, &path, cut.0, cut.1)?);
                        Ok::<_, String>(sink)
                    };
                    match out.as_ref().ok_or("No speakers found".to_string()).and_then(|o| new(&o.1)) {
                        Ok(sink) => {
                            let second = target(&to).filter(|_| !test).map(|d| {
                                if cfg!(target_os = "linux") {
                                    return pipe(&hub.store, &path, cut, again, volume * master, d);
                                }
                                if other.is_none() {
                                    other = Some(device(d)?);
                                }
                                new(&other.as_ref().unwrap().1).map(Second::Sink)
                            });
                            let second = second.and_then(|r| r.map_err(fail).ok());
                            playing.push(Voice { name: path, volume, again, test, cut, sink, second });
                        }
                        Err(e) => fail(e),
                    }
                }
            }
            None => {}
        }
        for v in &playing {
            v.sink.set_volume(v.volume * master);
            if let Some(s) = &v.second {
                s.volume(v.volume * master);
            }
            if let (true, Some(Second::Sink(s))) = (v.again, &v.second) {
                if s.len() < 2 {
                    if let Ok(x) = open(&hub.store, &v.name, v.cut.0, v.cut.1) {
                        s.append(x);
                    }
                }
            }
        }
        if unsaved.is_some_and(|t| t.elapsed() > Duration::from_millis(900)) {
            keep(&hub, master);
            unsaved = None;
        }
        // Kept open for a moment, so the end of a sound isn't cut off.
        if idle {
            out = None;
            other = None;
        }
        let names: BTreeSet<String> = playing.iter().map(|p| p.name.clone()).collect();
        let on: BTreeSet<String> = playing.iter().filter(|p| !p.test).map(|p| p.name.clone()).collect();
        tell(&hub, names);
        hub.update(|s| {
            s.sounds = on;
            s.board = master;
        });
    }
}

/// Tells the window what plays, if that is new.
fn tell(hub: &Shared, names: BTreeSet<String>) {
    static LAST: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let mut last = LAST.lock().unwrap();
    if *last != names {
        hub.event("sounds", serde_json::json!(names));
        *last = names;
    }
}

/// Remembers the volume that was set with a key or knob.
fn keep(hub: &Shared, master: f32) {
    let v = (master * 100.0).round() as u32;
    let mut c = hub.cfg.write().unwrap();
    if c.settings.sound_volume != v {
        c.settings.sound_volume = v;
        let _ = hub.store.save(&c);
        hub.event("sound_volume", serde_json::json!(v));
    }
}

// ---------------------------------------------------------------- adding sounds

/// How long a sound is, and how loud in each of `parts` parts of it.
pub fn shape(store: &Store, name: &str, parts: usize) -> Res<(f32, Vec<f32>)> {
    let s = open(store, name, 0.0, 0.0)?;
    let per = s.sample_rate() as f32 * s.channels() as f32;
    // First in small steps, because the length isn't known yet.
    let (mut n, mut top, mut steps) = (0u64, 0f32, Vec::new());
    for x in s {
        top = top.max(x.abs());
        n += 1;
        if n % 512 == 0 {
            steps.push(std::mem::take(&mut top));
        }
        if n as f32 / per > 3600.0 {
            break;
        }
    }
    steps.push(top);
    let out = (0..parts).map(|i| {
        let (a, b) = (i * steps.len() / parts, (i + 1) * steps.len() / parts);
        steps[a..b.max(a + 1).min(steps.len())].iter().copied().fold(0.0, f32::max).min(1.0)
    }).collect();
    Ok((n as f32 / per, out))
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// A place to write a new sound to. Deleted again if it isn't used.
struct Part(std::path::PathBuf);

impl Part {
    fn new(store: &Store) -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        Part(store.dir.join("assets").join(format!("new-{}-s{}.part", std::process::id(), N.fetch_add(1, Relaxed))))
    }

    fn keep(&self, store: &Store, ext: &str, name: &str) -> Res<Sound> {
        let file = format!("file:{}", store.adopt(&self.0, ext).map_err(text)?);
        let r = shape(store, &file, 1);
        let secs = r.map_or(0.0, |s| s.0);
        if secs <= 0.0 {
            if let Some(p) = store.asset(&file[5..]) {
                let _ = std::fs::remove_file(p);
            }
            return Err("There is no sound in it".into());
        }
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
        Ok(Sound { file, name: if name.is_empty() { "My sound".into() } else { name }, secs, ..Default::default() })
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Whether FFmpeg is needed for this file: videos, unusual kinds and very big ones.
pub fn needs_ffmpeg(path: &std::path::Path) -> bool {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let size = path.metadata().map_or(0, |m| m.len());
    !FILES.contains(&ext.as_str()) || size > BIG
        || File::open(path).ok().and_then(|f| decoder(BufReader::new(f))).is_none()
}

pub fn from_file(store: &Store, path: &std::path::Path, name: &str, progress: impl Fn(u32, u32)) -> Res<Option<Sound>> {
    let part = Part::new(store);
    if !needs_ffmpeg(path) {
        std::fs::copy(path, &part.0).map_err(text)?;
        return part.keep(store, &path.extension().unwrap_or_default().to_string_lossy().to_lowercase(), name).map(Some);
    }
    let mut c = tools::command("ffmpeg");
    c.args(["-nostdin", "-protocol_whitelist", "file", "-i"]).arg(path);
    let info = c.stdin(Stdio::null()).stdout(Stdio::null()).output().map_err(|_| "FFmpeg is missing")?;
    let all = film::seconds(&String::from_utf8_lossy(&info.stderr)).unwrap_or(0);
    let mut c = tools::command("ffmpeg");
    c.args(["-nostdin", "-protocol_whitelist", "file", "-i"]).arg(path);
    convert(store, c, &part, all, progress)?.then(|| part.keep(store, "mp3", name)).transpose()
}

/// The sound of a video or sound on a website.
pub fn from_link(store: &Store, url: &str, progress: impl Fn(u32, u32)) -> Res<Option<Sound>> {
    let m = stream::find(url, true).or_else(|e| if !stream::direct(url) && tools::renew() { stream::find(url, true) } else { Err(e) })?;
    let Some(length) = m.length else { return Err("This is live and has no end. Choose a video or sound that does.".into()) };
    if film::STOP.load(Relaxed) {
        return Ok(None);
    }
    // Links to a moment in a video start there.
    let from = moment(url).filter(|s| (*s as u64) < length.as_secs()).unwrap_or(0);
    let given: Vec<_> = stream::input(&m.url, &m.headers).get_args().map(|a| a.to_os_string()).collect();
    let (before, i) = given.split_at(given.len() - 2);
    let mut c = tools::command("ffmpeg");
    c.args(before).args(["-ss", &from.to_string()]).args(i);
    let part = Part::new(store);
    let name = if m.title.is_empty() { name_of(url) } else { m.title };
    convert(store, c, &part, length.as_secs() as u32 - from, progress)?.then(|| part.keep(store, "mp3", &name)).transpose()
}

/// Seconds from "…?t=1m30s", "…&t=90" or "…&start=90".
fn moment(url: &str) -> Option<u32> {
    let t = url.split(['?', '&', '#']).skip(1).find_map(|p| p.strip_prefix("t=").or(p.strip_prefix("start=")))?;
    let (mut all, mut n) = (0u32, String::new());
    for c in t.chars() {
        match c {
            '0'..='9' => n.push(c),
            'h' | 'm' | 's' => all = all.checked_add(std::mem::take(&mut n).parse::<u32>().ok()?.checked_mul(match c { 'h' => 3600, 'm' => 60, _ => 1 })?)?,
            _ => break,
        }
    }
    all.checked_add(n.parse().unwrap_or(0)).filter(|s| *s > 0)
}

/// "https://a.b/My%20clip.mp3?x" is called "My clip".
fn name_of(url: &str) -> String {
    let file = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    let stem = file.rsplit_once('.').map_or(file, |f| f.0).as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < stem.len() {
        let hex = (stem[i] == b'%').then(|| stem.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(if stem[i] == b'_' { b' ' } else { stem[i] }));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Writes an MP3 that is about as loud as the other sounds. `false` if the user stopped it.
fn convert(store: &Store, mut c: std::process::Command, part: &Part, all: u32, progress: impl Fn(u32, u32)) -> Res<bool> {
    let _ = store;
    let all = all.min(MOST);
    c.args(["-v", "error", "-map", "0:a:0", "-vn", "-map_metadata", "-1", "-t", &MOST.to_string()])
        .args(["-af", "loudnorm=I=-16:TP=-1.5:LRA=11", "-ar", "44100", "-ac", "2", "-c:a", "libmp3lame", "-q:a", "4", "-f", "mp3", "-progress", "pipe:1", "-y"])
        .arg(&part.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|_| "FFmpeg is missing")?;
    let mut err = child.stderr.take().unwrap();
    let err = std::thread::spawn(move || { let mut s = String::new(); let _ = err.read_to_string(&mut s); s });
    for l in std::io::BufRead::lines(BufReader::new(child.stdout.take().unwrap())).map_while(Result::ok) {
        if film::STOP.load(Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        if let Some(us) = l.strip_prefix("out_time_us=").and_then(|t| t.parse::<u64>().ok()) {
            progress((us / 1_000_000) as u32, all);
        }
    }
    let ok = child.wait().map_err(text)?.success();
    let err = err.join().unwrap_or_default();
    match ok {
        true => Ok(true),
        false if err.contains("matches no streams") => Err("There is no sound in it".into()),
        false => Err("The sound can't be read".into()),
    }
}

/// Sounds for "Random sound": the folder's, or those of the library.
pub fn choice(hub: &Shared, from: &str, folder: &str) -> Res<Vec<String>> {
    if from == "folder" || from.is_empty() {
        let all: Vec<String> = std::fs::read_dir(folder).map_err(|_| "The folder with sounds was not found")?.flatten().map(|f| f.path())
            .filter(|f| f.extension().is_some_and(|e| FILES.contains(&e.to_string_lossy().to_lowercase().as_str())))
            .map(|f| f.to_string_lossy().into_owned()).collect();
        return if all.is_empty() { Err("There are no sounds in this folder".into()) } else { Ok(all) };
    }
    let c = hub.cfg.read().unwrap();
    let mine = c.sounds.iter().map(|s| s.file.clone());
    let all: Vec<String> = match from {
        "fav" => c.sound_favs.clone(),
        "mine" => mine.collect(),
        g => ready().into_iter().filter(|s| s.1 == g).map(|s| s.0).collect(),
    };
    match (all.is_empty(), from) {
        (false, _) => Ok(all),
        (_, "fav") => Err("You have no favourite sounds yet. Mark some with the star in the soundboard.".into()),
        _ => Err("You haven't added any sounds yet".into()),
    }
}

/// Name and group of the ready-made sounds.
fn ready() -> Vec<(String, String)> {
    let v: Vec<serde_json::Value> = serde_json::from_str(LIST).unwrap_or_default();
    v.iter().map(|s| (format!("{OURS}{}", s["id"].as_str().unwrap_or("")), s["group"].as_str().unwrap_or("").to_string())).collect()
}

/// Whether these bytes, from someone else's profile, are a sound.
pub fn check(data: &[u8]) -> bool {
    decoder(Cursor::new(data.to_vec())).is_some_and(|d| d.take(100).count() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::render;

    fn store(name: &str) -> Store {
        let d = std::env::temp_dir().join(format!("s10-sound-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Store::new(d).unwrap()
    }

    fn wav(secs: f32) -> Vec<u8> {
        let n = (secs * 8000.0) as u32;
        let mut b = b"RIFF".to_vec();
        b.extend((36 + n * 2).to_le_bytes());
        b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        b.extend(8000u32.to_le_bytes());
        b.extend(16000u32.to_le_bytes());
        b.extend(b"\x02\0\x10\0data");
        b.extend((n * 2).to_le_bytes());
        // Quiet first half, loud second half.
        (0..n).for_each(|i| b.extend((if i < n / 2 { 1000i16 } else { 20000 } * if i % 20 < 10 { 1 } else { -1 }).to_le_bytes()));
        b
    }

    #[test]
    fn ready_made_sounds_are_complete_and_play() {
        let s = store("ready");
        let v: Vec<serde_json::Value> = serde_json::from_str(LIST).unwrap();
        assert!(v.len() >= 60 && v.len() == DATA.len());
        let mut ids = BTreeSet::new();
        for x in &v {
            let id = x["id"].as_str().unwrap();
            assert!(ids.insert(id), "{id} is there twice");
            assert!(render::ICONS.contains_key(&format!("lucide:{}", x["icon"].as_str().unwrap())), "{id}");
            let (secs, loud) = shape(&s, &format!("{OURS}{id}"), 20).unwrap();
            assert!((secs - x["secs"].as_f64().unwrap() as f32).abs() < 0.15, "{id} {secs}");
            assert!(loud.iter().copied().fold(0.0, f32::max) > 0.15, "{id} is silent");
        }
    }

    #[test]
    fn keeps_and_cuts_own_sounds() {
        let s = store("own");
        let f = s.dir.join("Loud one.wav");
        std::fs::write(&f, wav(2.0)).unwrap();
        assert!(!needs_ffmpeg(&f));
        let x = from_file(&s, &f, "Loud one", |_, _| ()).unwrap().unwrap();
        assert!(x.file.starts_with("file:") && x.file.ends_with(".wav") && x.name == "Loud one" && (x.secs - 2.0).abs() < 0.01, "{x:?}");
        let (_, p) = shape(&s, &x.file, 10).unwrap();
        assert!(p[1] < 0.1 && p[8] > 0.5, "{p:?}");
        let cut: Vec<f32> = open(&s, &x.file, 1.2, 1.7).unwrap().collect();
        assert!((cut.len() as f32 / 8000.0 - 0.5).abs() < 0.02 && cut[100].abs() > 0.5, "{}", cut.len());
        std::fs::write(&f, wav(60.0)).unwrap();
        let loud = |a: f32| open(&s, &f.to_string_lossy(), a, a + 0.5).unwrap().all(|x| x.abs() > 0.5);
        assert!(!loud(29.4) && loud(30.1) && loud(50.0));
        assert!(open(&s, "file:../config.json", 0.0, 0.0).is_err() && open(&s, "s10:nothing", 0.0, 0.0).is_err());
        assert!(check(&wav(0.5)) && !check(b"no sound at all") && !check(b"\0\0\0\x20ftypM4A \0\0\0\0 and so on"));
        // Nothing is left behind.
        assert_eq!(std::fs::read_dir(s.dir.join("assets")).unwrap().count(), 1);
    }

    #[test]
    fn converts_what_it_cannot_play() {
        if !tools::has("ffmpeg") {
            return;
        }
        let s = store("convert");
        let (from, to) = (s.dir.join("a.wav"), s.dir.join("My talk.m4a"));
        std::fs::write(&from, wav(3.0)).unwrap();
        assert!(tools::command("ffmpeg").args(["-v", "error", "-i"]).arg(&from).arg(&to).status().unwrap().success());
        film::STOP.store(false, Relaxed);
        assert!(needs_ffmpeg(&to));
        let x = from_file(&s, &to, "My talk", |_, _| ()).unwrap().unwrap();
        assert!(x.file.ends_with(".mp3") && (x.secs - 3.0).abs() < 0.2, "{x:?}");
        std::fs::write(&to, "no sound").unwrap();
        assert!(from_file(&s, &to, "x", |_, _| ()).is_err());
        assert_eq!(std::fs::read_dir(s.dir.join("assets")).unwrap().count(), 1);
    }

    /// Files with a quiet first half and a loud second one, given by `FILES` and at least 50 seconds long.
    #[test]
    #[ignore]
    fn real_files() {
        let s = store("real");
        for f in std::env::var("FILES").unwrap().split(' ') {
            let half = shape(&s, f, 1).unwrap().0 / 2.0;
            let loud = |a: f32| open(&s, f, a, a + 0.5).unwrap().map(f32::abs).fold(0.0, f32::max) > 0.3;
            assert_eq!([loud(3.0), loud(half - 0.7), loud(half + 0.1), loud(half + 9.0)], [false, false, true, true], "{f}");
        }
    }

    #[test]
    fn names_and_moments_of_links() {
        assert_eq!(name_of("https://a.b/x/My%20big_clip.mp3?v=1"), "My big clip");
        assert_eq!([moment("https://y.z/w?v=t=5&t=1m30s"), moment("https://y.z/a?t=90"), moment("https://y.z/a?x=1#t=7s"), moment("https://y.z/t=3")], [Some(90), Some(90), Some(7), None]);
    }
}
