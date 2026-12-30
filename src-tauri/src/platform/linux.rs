use super::*;
use evdev::{uinput::VirtualDevice, AbsInfo, AbsoluteAxisCode, UinputAbsSetup, AttributeSet, EventType, InputEvent, KeyCode, RelativeAxisCode as Rel};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};

// ---------------------------------------------------------------- processes

/// A command that runs in the user's normal environment, detached from this app.
fn command(prog: &str) -> Command {
    let mut c = Command::new(prog);
    if std::env::var_os("APPIMAGE").is_some() {
        // An AppImage changes these for itself; other programs would break with them.
        for (k, v) in std::env::vars() {
            if v.contains("/.mount_") {
                let clean: Vec<&str> = v.split(':').filter(|p| !p.contains("/.mount_")).collect();
                if clean.is_empty() || !k.contains("PATH") && !k.contains("DIRS") {
                    c.env_remove(k);
                } else {
                    c.env(k, clean.join(":"));
                }
            }
        }
        for k in ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GDK_BACKEND"] {
            c.env_remove(k);
        }
    }
    c.env_remove("WEBKIT_DISABLE_DMABUF_RENDERER");
    c
}

fn spawn(mut c: Command) -> Res {
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    let name = c.get_program().to_string_lossy().into_owned();
    let mut child = c.spawn().map_err(|e| format!("could not start {name}: {e}"))?;
    std::thread::spawn(move || child.wait()); // no zombies
    Ok(())
}

fn output(prog: &str, args: &[&str]) -> Res<String> {
    let o = command(prog)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{prog}: {e}"))?;
    if !o.status.success() {
        return Err(format!("{prog}: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

fn on_path(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

fn first_of(progs: &[&str]) -> Res {
    match progs.iter().find(|p| on_path(p)) {
        Some(p) => spawn(command(p)),
        None => Err(format!("none of these is installed: {}", progs.join(", "))),
    }
}

pub fn open(target: &str) -> Res {
    let mut c = command("xdg-open");
    c.arg(target);
    spawn(c)
}

pub fn run(cmd: &str) -> Res {
    let mut c = command("sh");
    c.args(["-c", cmd]);
    if let Some(h) = std::env::var_os("HOME") {
        c.current_dir(h);
    }
    spawn(c)
}

pub fn close_app(name: &str, force: bool) -> Res {
    let me = unsafe { libc::getuid() };
    let want = name.trim().trim_end_matches(".exe").to_lowercase();
    let mut hit = false;
    for (pid, exe) in processes() {
        use std::os::unix::fs::MetadataExt;
        let mine = fs::metadata(format!("/proc/{pid}")).is_ok_and(|m| m.uid() == me);
        if mine && exe == want && pid != std::process::id() {
            hit = true;
            unsafe { libc::kill(pid as i32, if force { libc::SIGKILL } else { libc::SIGTERM }) };
        }
    }
    if hit { Ok(()) } else { Err(format!("{name} is not running")) }
}

fn processes() -> Vec<(u32, String)> {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let exe = fs::read_link(e.path().join("exe")).ok();
            let name = exe
                .as_deref()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().trim_end_matches(" (deleted)").to_string())
                .or_else(|| fs::read_to_string(e.path().join("comm")).ok().map(|s| s.trim().to_string()))?;
            Some((pid, name.to_lowercase()))
        })
        .collect()
}

pub fn running() -> HashSet<String> {
    processes().into_iter().map(|p| p.1).collect()
}

// ---------------------------------------------------------------- keyboard & mouse

/// Keys of Japanese, Korean and Brazilian keyboards, for when F13 to F24 are used up.
const OWN: [u16; 8] = [89, 90, 92, 93, 94, 95, 122, 124];

/// The number games know a key by.
pub fn scan_code(code: &str) -> Option<u16> {
    key(code).map(|k| k.code() + 8)
}

fn key(code: &str) -> Option<KeyCode> {
    use KeyCode as K;
    if let Some(n) = code.strip_prefix("Raw").and_then(|n| n.parse().ok()) {
        return Some(K::new(n));
    }
    if let Some(l) = code.strip_prefix("Key").filter(|l| l.len() == 1) {
        return format!("KEY_{l}").parse().ok();
    }
    if let Some(d) = code.strip_prefix("Digit") {
        return format!("KEY_{d}").parse().ok();
    }
    if let Some(d) = code.strip_prefix("Numpad").filter(|d| d.len() == 1) {
        return format!("KEY_KP{d}").parse().ok();
    }
    if let Some(n) = code.strip_prefix("Own").and_then(|n| n.parse::<usize>().ok()) {
        return OWN.get(n.wrapping_sub(1)).map(|n| K::new(*n));
    }
    if code.starts_with('F') && code[1..].parse::<u8>().is_ok() {
        return format!("KEY_{code}").parse().ok();
    }
    Some(match code {
        "Escape" => K::KEY_ESC, "Tab" => K::KEY_TAB, "CapsLock" => K::KEY_CAPSLOCK, "Space" => K::KEY_SPACE,
        "Enter" => K::KEY_ENTER, "Backspace" => K::KEY_BACKSPACE, "Delete" => K::KEY_DELETE,
        "Insert" => K::KEY_INSERT, "Home" => K::KEY_HOME, "End" => K::KEY_END, "PageUp" => K::KEY_PAGEUP,
        "PageDown" => K::KEY_PAGEDOWN, "ArrowUp" => K::KEY_UP, "ArrowDown" => K::KEY_DOWN,
        "ArrowLeft" => K::KEY_LEFT, "ArrowRight" => K::KEY_RIGHT, "ShiftLeft" => K::KEY_LEFTSHIFT,
        "ShiftRight" => K::KEY_RIGHTSHIFT, "ControlLeft" => K::KEY_LEFTCTRL, "ControlRight" => K::KEY_RIGHTCTRL,
        "AltLeft" => K::KEY_LEFTALT, "AltRight" => K::KEY_RIGHTALT, "MetaLeft" | "OSLeft" => K::KEY_LEFTMETA,
        "MetaRight" | "OSRight" => K::KEY_RIGHTMETA, "ContextMenu" => K::KEY_COMPOSE,
        "PrintScreen" => K::KEY_SYSRQ, "ScrollLock" => K::KEY_SCROLLLOCK, "Pause" => K::KEY_PAUSE,
        "NumLock" => K::KEY_NUMLOCK, "NumpadAdd" => K::KEY_KPPLUS, "NumpadSubtract" => K::KEY_KPMINUS,
        "NumpadMultiply" => K::KEY_KPASTERISK, "NumpadDivide" => K::KEY_KPSLASH,
        "NumpadDecimal" => K::KEY_KPDOT, "NumpadEnter" => K::KEY_KPENTER, "Minus" => K::KEY_MINUS,
        "Equal" => K::KEY_EQUAL, "BracketLeft" => K::KEY_LEFTBRACE, "BracketRight" => K::KEY_RIGHTBRACE,
        "Backslash" => K::KEY_BACKSLASH, "IntlBackslash" => K::KEY_102ND, "Semicolon" => K::KEY_SEMICOLON,
        "Quote" => K::KEY_APOSTROPHE, "Backquote" => K::KEY_GRAVE, "Comma" => K::KEY_COMMA,
        "Period" => K::KEY_DOT, "Slash" => K::KEY_SLASH, "MediaPlayPause" => K::KEY_PLAYPAUSE,
        "MediaTrackNext" => K::KEY_NEXTSONG, "MediaTrackPrevious" => K::KEY_PREVIOUSSONG,
        "MediaStop" => K::KEY_STOPCD, "AudioVolumeUp" => K::KEY_VOLUMEUP, "AudioVolumeDown" => K::KEY_VOLUMEDOWN,
        "AudioVolumeMute" => K::KEY_MUTE,
        _ => return None,
    })
}

#[cfg(test)]
pub fn has_key(code: &str) -> bool {
    key(code).is_some()
}

static UINPUT: Mutex<Option<VirtualDevice>> = Mutex::new(None);

fn create_uinput() -> std::io::Result<VirtualDevice> {
    let keys: AttributeSet<KeyCode> = (1..248).map(KeyCode::new)
        .chain([KeyCode::BTN_LEFT, KeyCode::BTN_RIGHT, KeyCode::BTN_MIDDLE, KeyCode::BTN_SIDE, KeyCode::BTN_EXTRA]).collect();
    let rel: AttributeSet<Rel> = [Rel::REL_X, Rel::REL_Y, Rel::REL_WHEEL, Rel::REL_HWHEEL].into_iter().collect();
    VirtualDevice::builder()?.name("S10 Studio keyboard").with_keys(&keys)?.with_relative_axes(&rel)?.build()
}

/// Creates the virtual keyboard early, because desktops need a moment to notice it.
pub fn prepare_input() -> bool {
    let mut d = UINPUT.lock().unwrap();
    if d.is_none() {
        *d = create_uinput().ok();
    }
    d.is_some()
}

fn emit(events: &[InputEvent]) -> Res {
    if prepare_input() {
        let mut d = UINPUT.lock().unwrap();
        return d.as_mut().unwrap().emit(events).map_err(|e| e.to_string());
    }
    xtest(events)
}

/// Works without extra permissions, but only on X11.
fn xtest(events: &[InputEvent]) -> Res {
    use x11rb::{connection::Connection, protocol::xtest::ConnectionExt, wrapper::ConnectionExt as _};
    let help = "Keyboard access is not set up. Open Settings and click \"Set up access\".";
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") {
        return Err(help.into());
    }
    let (c, screen) = x11rb::connect(None).map_err(|_| help.to_string())?;
    let root = c.setup().roots[screen].root;
    for e in events {
        let fake = |t, d| c.xtest_fake_input(t, d, 0, root, 0, 0, 0).map(|_| ()).map_err(|e| e.to_string());
        if e.event_type() == EventType::KEY {
            let mouse = [(KeyCode::BTN_LEFT, 1), (KeyCode::BTN_MIDDLE, 2), (KeyCode::BTN_RIGHT, 3), (KeyCode::BTN_SIDE, 8),
                         (KeyCode::BTN_EXTRA, 9)];
            match mouse.iter().find(|m| m.0.code() == e.code()) {
                Some((_, b)) => fake(if e.value() == 1 { 4 } else { 5 }, *b)?,
                None => fake(if e.value() == 1 { 2 } else { 3 }, (e.code() + 8) as u8)?,
            }
        } else if [Rel::REL_X.0, Rel::REL_Y.0].contains(&e.code()) && e.event_type() == EventType::RELATIVE {
            let (x, y) = if e.code() == Rel::REL_X.0 { (e.value(), 0) } else { (0, e.value()) };
            c.xtest_fake_input(6, 1, 0, x11rb::NONE, x as i16, y as i16, 0).map_err(|e| e.to_string())?;
        } else if e.event_type() == EventType::RELATIVE {
            let b = match (e.code() == Rel::REL_WHEEL.0, e.value() > 0) {
                (true, true) => 4, (true, false) => 5, (false, false) => 6, (false, true) => 7,
            };
            for _ in 0..e.value().abs() {
                fake(4, b)?;
                fake(5, b)?;
            }
        }
    }
    c.sync().map_err(|e| e.to_string())
}

pub fn press(shortcut: &str, down: bool) -> Res {
    let mut keys = Vec::new();
    for c in &resolve(shortcut) {
        keys.push(key(c).ok_or_else(|| format!("unknown key {c}"))?);
    }
    if keys.is_empty() {
        return Err("No shortcut set for this key".into());
    }
    if !down {
        keys.reverse();
    }
    // One at a time, so that programs see modifiers before the key.
    keys.iter().try_for_each(|k| emit(&[InputEvent::new(EventType::KEY.0, k.code(), down as i32)]))
}

pub fn mouse_button(button: &str, down: bool) -> Res {
    let b = match button {
        "right" => KeyCode::BTN_RIGHT,
        "middle" => KeyCode::BTN_MIDDLE,
        "back" => KeyCode::BTN_SIDE,
        "forward" => KeyCode::BTN_EXTRA,
        _ => KeyCode::BTN_LEFT,
    };
    emit(&[InputEvent::new(EventType::KEY.0, b.code(), down as i32)])
}

/// Moves the pointer by some pixels.
pub fn mouse_by(x: i32, y: i32) -> Res {
    let e = |axis: Rel, v| InputEvent::new(EventType::RELATIVE.0, axis.0, v);
    let v: Vec<_> = [(x != 0).then(|| e(Rel::REL_X, x)), (y != 0).then(|| e(Rel::REL_Y, y))].into_iter().flatten().collect();
    if v.is_empty() { Ok(()) } else { emit(&v) }
}

fn x_root() -> Res<(x11rb::rust_connection::RustConnection, u32, (u16, u16))> {
    use x11rb::connection::Connection;
    let (c, n) = x11rb::connect(None).map_err(|_| "The mouse position is not available on this desktop")?;
    let s = &c.setup().roots[n];
    let (root, size) = (s.root, (s.width_in_pixels, s.height_in_pixels));
    Ok((c, root, size))
}

pub fn mouse_pos() -> Res<(i32, i32)> {
    use x11rb::protocol::xproto::ConnectionExt;
    let (c, root, _) = x_root()?;
    let p = c.query_pointer(root).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
    Ok((p.root_x as i32, p.root_y as i32))
}

pub fn mouse_to(x: i32, y: i32) -> Res {
    use x11rb::{protocol::xproto::ConnectionExt, wrapper::ConnectionExt as _};
    let (c, root, (w, h)) = x_root()?;
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") {
        return pointer_to(x, y, w as i32, h as i32);
    }
    c.warp_pointer(x11rb::NONE, root, 0, 0, 0, 0, x as i16, y as i16).map_err(|e| e.to_string())?;
    c.sync().map_err(|e| e.to_string())
}

/// Wayland has no way to set the position, but it accepts a tablet that points at it.
fn pointer_to(x: i32, y: i32, w: i32, h: i32) -> Res {
    static TABLET: Mutex<Option<VirtualDevice>> = Mutex::new(None);
    let mut t = TABLET.lock().unwrap();
    if t.is_none() {
        let axis = |a| UinputAbsSetup::new(a, AbsInfo::new(0, 0, 65535, 0, 0, 1));
        let keys: AttributeSet<KeyCode> = [KeyCode::BTN_LEFT, KeyCode::BTN_RIGHT].into_iter().collect();
        let make = || VirtualDevice::builder()?.name("S10 Studio pointer").with_keys(&keys)?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_X))?.with_absolute_axis(&axis(AbsoluteAxisCode::ABS_Y))?.build();
        *t = Some(make().map_err(|_| "Keyboard access is not set up. Open Settings and click \"Set up access\".")?);
        std::thread::sleep(Duration::from_millis(400)); // desktops need a moment to notice it
    }
    let e = |axis: AbsoluteAxisCode, v: i32, max: i32| {
        InputEvent::new(EventType::ABSOLUTE.0, axis.0, (v.clamp(0, max) as i64 * 65535 / max.max(1) as i64) as i32)
    };
    t.as_mut().unwrap().emit(&[e(AbsoluteAxisCode::ABS_X, x, w), e(AbsoluteAxisCode::ABS_Y, y, h)]).map_err(|e| e.to_string())
}

/// The keys that type a character on the current keyboard layout.
pub fn char_keys(ch: char) -> Option<Vec<String>> {
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
    let (c, _, _) = x_root().ok()?;
    let (min, max) = (c.setup().min_keycode, c.setup().max_keycode);
    let m = c.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
    let per = m.keysyms_per_keycode as usize;
    // Columns: normal, Shift, then twice the second layout, then AltGr.
    for (col, modifier) in [(0, ""), (1, "ShiftLeft"), (4, "AltRight")] {
        if col >= per {
            break;
        }
        if let Some(i) = m.keysyms.chunks(per).position(|k| k[col] == ch as u32) {
            let code = format!("Raw{}", min as usize + i - 8);
            return Some([modifier.to_string(), code].into_iter().filter(|s| !s.is_empty()).collect());
        }
    }
    None
}

pub fn mouse_scroll(x: i32, y: i32) -> Res {
    if y != 0 {
        emit(&[InputEvent::new(EventType::RELATIVE.0, Rel::REL_WHEEL.0, y)])?;
    }
    if x != 0 {
        emit(&[InputEvent::new(EventType::RELATIVE.0, Rel::REL_HWHEEL.0, x)])?;
    }
    Ok(())
}

pub fn type_text(s: &str) -> Res {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    if wayland && on_path("wtype") && output("wtype", &["--", s]).is_ok() {
        return Ok(());
    }
    if !wayland && on_path("xdotool") {
        return output("xdotool", &["type", "--clearmodifiers", "--delay", "4", "--", s]).map(|_| ());
    }
    // Otherwise paste it and put the old clipboard back.
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let old = cb.get_text().ok();
    cb.set_text(s).map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_millis(60));
    let r = tap("ControlLeft+KeyV");
    std::thread::sleep(Duration::from_millis(400));
    if let Some(old) = old {
        let _ = cb.set_text(old);
    }
    std::thread::sleep(Duration::from_millis(100));
    r
}

// ---------------------------------------------------------------- sound (PulseAudio / PipeWire)

fn target(input: bool) -> (&'static str, &'static str) {
    if input { ("source", "@DEFAULT_SOURCE@") } else { ("sink", "@DEFAULT_SINK@") }
}

fn percent(s: &str) -> Option<f32> {
    let end = s.find('%')?;
    let start = s[..end].rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1);
    Some(s[start..end].parse::<f32>().ok()? / 100.0)
}

pub fn level(input: bool) -> Res<Level> {
    let (kind, dev) = target(input);
    Ok(Level {
        volume: percent(&output("pactl", &[&format!("get-{kind}-volume"), dev])?).unwrap_or(0.0),
        muted: output("pactl", &[&format!("get-{kind}-mute"), dev])?.contains("yes"),
    })
}

pub fn change_level(input: bool, c: Change) -> Res {
    let (kind, dev) = target(input);
    match c {
        Change::Mute(m) => {
            let v = m.map_or("toggle", |m| if m { "1" } else { "0" });
            output("pactl", &[&format!("set-{kind}-mute"), dev, v])?;
        }
        _ => {
            let v = c.volume(level(input)?.volume).unwrap_or(0.0);
            output("pactl", &[&format!("set-{kind}-volume"), dev, &format!("{}%", (v * 100.0).round())])?;
        }
    }
    Ok(())
}

pub fn audio_devices(input: bool) -> Res<Vec<AudioDevice>> {
    let (kind, _) = target(input);
    let default = output("pactl", &[&format!("get-default-{kind}")])?;
    let list: Vec<serde_json::Value> =
        serde_json::from_str(&output("pactl", &["-f", "json", "list", &format!("{kind}s")])?)
            .map_err(|e| e.to_string())?;
    Ok(list
        .iter()
        .filter_map(|d| {
            let id = d["name"].as_str()?.to_string();
            (!id.ends_with(".monitor")).then(|| AudioDevice {
                name: d["description"].as_str().unwrap_or(&id).into(),
                default: id == default.trim(),
                id,
            })
        })
        .collect())
}

/// Name of the device the virtual microphone listens to.
pub const BOARD: &str = "s10_board";

/// A microphone for voice chats with your voice and the soundboard, while the app runs.
pub fn virtual_mic(on: bool) -> Res {
    // Also what an earlier start may have left behind.
    for l in output("pactl", &["list", "short", "modules"])?.lines().filter(|l| l.contains("s10_board") || l.contains("s10_mic")) {
        let _ = output("pactl", &["unload-module", l.split('\t').next().unwrap_or("")]);
    }
    if !on {
        return Ok(());
    }
    let err = |e: String| format!("The microphone for the soundboard can't be created: {e}");
    output("pactl", &["load-module", "module-null-sink", "sink_name=s10_board", "sink_properties=device.description=S10-Studio-Soundboard"]).map_err(err)?;
    // Without a real microphone, the others only hear the sounds.
    let mics = audio_devices(true).unwrap_or_default();
    if let Some(m) = mics.iter().find(|m| m.default).or(mics.first()) {
        let _ = output("pactl", &["load-module", "module-loopback", &format!("source={}", m.id), "sink=s10_board", "latency_msec=30"]);
    }
    output("pactl", &["load-module", "module-remap-source", "master=s10_board.monitor", "source_name=s10_mic", "source_properties=device.description=S10-Studio-Microphone"]).map(|_| ()).map_err(err)
}

pub fn set_audio_device(input: bool, id: &str) -> Res {
    let (kind, _) = target(input);
    output("pactl", &[&format!("set-default-{kind}"), id]).map(|_| ())
}

fn sink_inputs() -> Res<Vec<serde_json::Value>> {
    serde_json::from_str(&output("pactl", &["-f", "json", "list", "sink-inputs"])?).map_err(|e| e.to_string())
}

fn stream_names(s: &serde_json::Value) -> impl Iterator<Item = &str> {
    ["application.process.binary", "application.name"].into_iter().filter_map(|k| s["properties"][k].as_str())
}

pub fn audio_apps() -> Res<Vec<String>> {
    let mut v: Vec<String> =
        sink_inputs()?.iter().filter_map(|s| stream_names(s).next().map(String::from)).collect();
    v.sort();
    v.dedup();
    Ok(v)
}

pub fn change_app(name: &str, c: Change) -> Res {
    let want = name.trim().trim_end_matches(".exe").to_lowercase();
    let mut hit = false;
    for s in sink_inputs()? {
        if !stream_names(&s).any(|n| n.to_lowercase() == want) {
            continue;
        }
        hit = true;
        let id = s["index"].to_string();
        if let Change::Mute(m) = c {
            let on = m.unwrap_or(!s["mute"].as_bool().unwrap_or(false));
            output("pactl", &["set-sink-input-mute", &id, if on { "1" } else { "0" }])?;
        } else {
            let now = s["volume"].as_object().and_then(|o| o.values().next())
                .and_then(|v| percent(v["value_percent"].as_str()?)).unwrap_or(1.0);
            let v = c.volume(now).unwrap_or(now);
            output("pactl", &["set-sink-input-volume", &id, &format!("{}%", (v * 100.0).round())])?;
        }
    }
    if hit { Ok(()) } else { Err(format!("{name} is not playing any sound")) }
}

/// Calls `f` when a level may have changed, with `true` for the one of a program. Blocks forever; costs nothing while quiet.
pub fn watch_audio(f: impl Fn(bool)) {
    loop {
        let mut c = command("pactl");
        c.arg("subscribe").env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // End together with this app.
        unsafe {
            c.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            })
        };
        if let Ok(mut child) = c.spawn() {
            f(false);
            for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
                if ["on sink #", "on source #", "on server"].iter().any(|s| line.contains(s)) {
                    f(false);
                } else if line.contains("on sink-input #") {
                    f(true);
                }
            }
            let _ = child.wait();
        }
        std::thread::sleep(Duration::from_secs(10));
    }
}

/// Volumes and loudness of the programs that play sound.
pub struct Mixer {
    /// Numbers of the sounds of each program.
    streams: Vec<(String, u64)>,
    ears: HashMap<(crate::meters::Target, u64), Ear>,
}

/// Listens to one sound at very low quality, just enough to see how loud it is.
struct Ear {
    child: std::process::Child,
    peak: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

impl Drop for Ear {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Ear {
    fn new(source: &str) -> Option<Self> {
        use std::sync::atomic::Ordering::Relaxed;
        let mut c = command("parec");
        c.args(["--raw", "--format=s16le", "--rate=8000", "--channels=1", "--latency-msec=50", "--client-name=S10 Studio", source])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // SAFETY: prctl is safe to call between fork and exec. The listener ends together with this app.
        unsafe {
            c.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            })
        };
        let mut child = c.spawn().ok()?;
        let mut sound = child.stdout.take()?;
        let peak = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let p = peak.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 800]; // 50 ms
            while std::io::Read::read_exact(&mut sound, &mut buf).is_ok() {
                let top = buf.chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap_or(0);
                p.fetch_max(top as u32, Relaxed);
            }
        });
        Some(Self { child, peak })
    }
}

impl Mixer {
    /// Changes are reported by `watch_audio`, this is only for the program in front.
    pub const PAUSE: Duration = Duration::from_millis(1500);

    pub fn new() -> Self {
        Self { streams: vec![], ears: HashMap::new() }
    }

    pub fn apps(&mut self) -> Vec<(Vec<String>, Level)> {
        self.streams.clear();
        let mut out = Vec::new();
        for s in sink_inputs().unwrap_or_default() {
            let mut names: Vec<String> = stream_names(&s).map(crate::meters::plain).filter(|n| !n.is_empty()).collect();
            names.dedup();
            let Some(first) = names.first() else { continue };
            self.streams.push((first.clone(), s["index"].as_u64().unwrap_or(0)));
            let volume = s["volume"].as_object().and_then(|o| o.values().next())
                .and_then(|v| percent(v["value_percent"].as_str()?)).unwrap_or(1.0);
            out.push((names, Level { volume, muted: s["mute"].as_bool().unwrap_or(false) }));
        }
        out
    }

    /// The loudest moment since the last call.
    pub fn peaks(&mut self, want: &[crate::meters::Target]) -> HashMap<crate::meters::Target, f32> {
        use crate::meters::Target;
        let mut keys = Vec::new();
        for t in want {
            match t {
                Target::App(n) => keys.extend(self.streams.iter().filter(|s| s.0 == *n).map(|s| (t.clone(), s.1))),
                _ => keys.push((t.clone(), 0)),
            }
        }
        self.ears.retain(|k, _| keys.contains(k));
        let mut out = HashMap::new();
        for k in keys {
            if !self.ears.contains_key(&k) {
                let source = match k.0 {
                    Target::Out => "--device=@DEFAULT_MONITOR@".into(),
                    Target::Mic => "--device=@DEFAULT_SOURCE@".into(),
                    Target::App(_) => format!("--monitor-stream={}", k.1),
                };
                if let Some(e) = Ear::new(&source) {
                    self.ears.insert(k.clone(), e);
                }
            }
            let v = self.ears.get(&k).map_or(0, |e| e.peak.swap(0, std::sync::atomic::Ordering::Relaxed)) as f32 / 32768.0;
            let old = out.entry(k.0).or_insert(0.0f32);
            *old = old.max(v);
        }
        out
    }
}

/// Whether Caps Lock ("caps"), Num Lock ("num") or Scroll Lock ("scroll") is on.
pub fn lock_key(which: &str) -> Option<bool> {
    let end = format!("::{which}lock");
    let mut leds = fs::read_dir("/sys/class/leds").ok()?.flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(&end))
        .filter_map(|e| Some(fs::read_to_string(e.path().join("brightness")).ok()?.trim() != "0")).peekable();
    leds.peek()?;
    Some(leds.any(|on| on))
}

// ---------------------------------------------------------------- installed programs

fn data_dirs() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut v = vec![std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or(home.join(".local/share"))];
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    v.extend(dirs.split(':').filter(|s| !s.is_empty() && !s.contains("/.mount_")).map(PathBuf::from));
    for d in ["/usr/local/share", "/usr/share", "/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"] {
        v.push(d.into());
    }
    v.push(home.join(".local/share/flatpak/exports/share"));
    let mut seen = HashSet::new();
    v.retain(|d| seen.insert(d.clone()));
    v
}

fn desktop_files() -> Vec<(String, PathBuf)> {
    fn walk(dir: &Path, prefix: &str, depth: u8, out: &mut Vec<(String, PathBuf)>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".desktop") {
                out.push((format!("{prefix}{name}"), e.path()));
            } else if depth > 0 && e.path().is_dir() {
                walk(&e.path(), &format!("{prefix}{name}-"), depth - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    for d in data_dirs() {
        walk(&d.join("applications"), "", 2, &mut out);
    }
    // The first hit wins: that's how a user overrides a system entry.
    let mut seen = HashSet::new();
    out.retain(|(id, _)| seen.insert(id.clone()));
    out
}

fn parse_desktop(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .skip_while(|l| l.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect()
}

/// Splits an Exec line and drops the placeholders for files and URLs.
fn parse_exec(exec: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (vec![], String::new(), false, false);
    let mut it = exec.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => { quoted = !quoted; any = true; }
            '\\' if quoted => cur.extend(it.next()),
            '%' => match it.next() {
                Some('%') => cur.push('%'),
                _ => {}
            },
            ' ' if !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out.retain(|a| !matches!(a.as_str(), "@@" | "@@u"));
    out
}

fn exe_name(args: &[String]) -> String {
    let skip = |a: &&String| {
        let b = a.rsplit('/').next().unwrap_or("");
        !(a.contains('=') || a.starts_with('-') || matches!(b, "env" | "sh" | "bash" | "flatpak" | "run" | "snap"))
    };
    let a = args.iter().find(skip).cloned().unwrap_or_default();
    a.rsplit('/').next().unwrap_or("").to_lowercase()
}

pub fn list_apps() -> Vec<App> {
    let lang = std::env::var("LANG").unwrap_or_default();
    let lang = lang.split(['.', '@']).next().unwrap_or("");
    let short = lang.split('_').next().unwrap_or("");
    let mut out = Vec::new();
    for (id, path) in desktop_files() {
        let Ok(text) = fs::read_to_string(path) else { continue };
        let d = parse_desktop(&text);
        let yes = |k| d.get(k) == Some(&"true");
        if d.get("Type") != Some(&"Application") || yes("NoDisplay") || yes("Hidden") {
            continue;
        }
        let Some(exec) = d.get("Exec") else { continue };
        let name = [format!("Name[{lang}]"), format!("Name[{short}]"), "Name".into()]
            .iter().find_map(|k| d.get(k.as_str()).copied());
        let Some(name) = name else { continue };
        out.push(App { id, name: name.into(), exe: exe_name(&parse_exec(exec)), suggested: false });
    }
    rank(out, &running())
}

fn find_desktop(id: &str) -> Option<String> {
    desktop_files().into_iter().find(|d| d.0 == id).and_then(|d| fs::read_to_string(d.1).ok())
}

/// The program's icon file as (bytes, extension).
pub fn app_icon(id: &str) -> Option<(Vec<u8>, String)> {
    let text = find_desktop(id)?;
    let icon = parse_desktop(&text).get("Icon")?.to_string();
    let path = if icon.starts_with('/') { PathBuf::from(&icon) } else { find_icon(&icon)? };
    let ext = path.extension()?.to_str()?.to_lowercase();
    (ext != "xpm").then_some((fs::read(path).ok()?, ext))
}

fn find_icon(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = data_dirs().iter().map(|d| d.join("icons")).collect();
    dirs.push(PathBuf::from(std::env::var_os("HOME")?).join(".icons"));
    for d in &dirs {
        for size in ["256x256", "512x512", "scalable", "192x192", "128x128", "96x96", "64x64", "48x48", "32x32"] {
            for ext in ["png", "svg"] {
                let p = d.join("hicolor").join(size).join("apps").join(format!("{name}.{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    for d in data_dirs() {
        for ext in ["png", "svg"] {
            let p = d.join("pixmaps").join(format!("{name}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    // Only in the desktop's own theme: look through all of them, prefer the largest file.
    fn walk(dir: &Path, name: &str, depth: u8, best: &mut Option<(u64, PathBuf)>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth > 0 && !e.file_type().is_ok_and(|t| t.is_symlink()) {
                    walk(&p, name, depth - 1, best);
                }
            } else if p.file_stem().is_some_and(|s| s == name)
                && p.extension().is_some_and(|x| x == "png" || x == "svg")
            {
                let len = fs::metadata(&p).map_or(0, |m| m.len());
                if best.as_ref().is_none_or(|b| len > b.0) {
                    *best = Some((len, p));
                }
            }
        }
    }
    let mut best = None;
    for d in dirs {
        walk(&d, name, 4, &mut best);
    }
    best.map(|b| b.1)
}

pub fn launch_app(id: &str, args: &str) -> Res {
    let text = find_desktop(id).ok_or("This app is no longer installed")?;
    let d = parse_desktop(&text);
    let mut argv = parse_exec(d.get("Exec").ok_or("This app has no start command")?);
    argv.extend(parse_exec(args));
    if d.get("Terminal") == Some(&"true") {
        let term = [("x-terminal-emulator", "-e"), ("gnome-terminal", "--"), ("konsole", "-e"), ("xfce4-terminal", "-x"),
                    ("kitty", ""), ("alacritty", "-e"), ("foot", ""), ("xterm", "-e")]
            .into_iter().find(|t| on_path(t.0)).ok_or("No terminal program found")?;
        argv.splice(0..0, [term.0, term.1].iter().filter(|s| !s.is_empty()).map(|s| s.to_string()));
    }
    let mut c = command(argv.first().ok_or("This app has no start command")?);
    c.args(&argv[1..]);
    if let Some(p) = d.get("Path").filter(|p| Path::new(p).is_dir()) {
        c.current_dir(p);
    }
    spawn(c)
}

/// What the windows of an app may be called.
pub fn app_names(id: &str) -> Vec<String> {
    let Some(text) = find_desktop(id) else { return vec![] };
    let d = parse_desktop(&text);
    let mut v = vec![exe_name(&parse_exec(d.get("Exec").unwrap_or(&"")))];
    v.extend(d.get("StartupWMClass").map(|s| s.to_lowercase()));
    v.push(id.trim_end_matches(".desktop").to_lowercase());
    v.retain(|n| !n.is_empty());
    v
}

/// Programs that say they can open web addresses.
pub fn browsers() -> Vec<Browser> {
    let mut v: Vec<Browser> = desktop_files().into_iter().filter_map(|(id, path)| {
        let text = fs::read_to_string(path).ok()?;
        let d = parse_desktop(&text);
        let web = d.get("MimeType")?.split(';').any(|m| m == "x-scheme-handler/https");
        let hidden = ["NoDisplay", "Hidden"].iter().any(|k| d.get(k) == Some(&"true"));
        (web && !hidden && d.contains_key("Exec")).then(|| Browser { id, name: d.get("Name").unwrap_or(&"?").to_string() })
    }).collect();
    v.sort_by_key(|b| b.name.to_lowercase());
    v
}

/// Opens an address in this browser, or in the standard one if it is empty.
pub fn open_web(browser: &str, url: &str, private: bool) -> Res {
    if browser.is_empty() && !private {
        return open(url);
    }
    let (id, gone) = match browser {
        "" => (output("xdg-settings", &["get", "default-web-browser"])?.trim().to_string(), "No standard browser is set"),
        b => (b.to_string(), NO_BROWSER),
    };
    let text = find_desktop(&id).ok_or(gone)?;
    let mut argv = parse_exec(parse_desktop(&text).get("Exec").ok_or("The browser has no start command")?);
    argv.retain(|a| !a.starts_with("@@"));
    if private {
        argv.push(private_flag(&format!("{id} {}", argv.join(" "))).ok_or(NO_PRIVATE)?.into());
    }
    let mut c = command(argv.first().ok_or("The browser has no start command")?);
    c.args(&argv[1..]).arg(url);
    spawn(c)
}

/// What the windows of this browser, or of the standard one, may be called.
pub fn browser_names(browser: &str) -> Vec<String> {
    match browser {
        "" => output("xdg-settings", &["get", "default-web-browser"]).map(|s| app_names(s.trim())).unwrap_or_default(),
        b => app_names(b),
    }
}

pub fn allow_front() {}

fn x_atom(c: &x11rb::rust_connection::RustConnection, name: &str) -> Option<u32> {
    use x11rb::protocol::xproto::ConnectionExt;
    Some(c.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom)
}

fn x_windows(name: &str) -> Option<(x11rb::rust_connection::RustConnection, Vec<u32>)> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let (c, root, _) = x_root().ok()?;
    let p = c.get_property(false, root, x_atom(&c, name)?, AtomEnum::WINDOW, 0, 4096).ok()?.reply().ok()?;
    let v = p.value32()?.collect();
    Some((c, v))
}

/// All windows, the last used ones first. On Wayland only those of programs that still use X11.
pub fn windows() -> Vec<Window> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let Some((c, v)) = x_windows("_NET_CLIENT_LIST_STACKING").or_else(|| x_windows("_NET_CLIENT_LIST")) else { return vec![] };
    v.iter().rev().map(|w| {
        let class = c.get_property(false, *w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256).ok().and_then(|r| r.reply().ok());
        let class = class.map(|r| String::from_utf8_lossy(&r.value).to_lowercase()).unwrap_or_default();
        (*w as u64, class.split('\0').filter(|s| !s.is_empty()).map(String::from).collect())
    }).collect()
}

pub fn front_window() -> Option<u64> {
    x_windows("_NET_ACTIVE_WINDOW")?.1.first().filter(|w| **w != 0).map(|w| *w as u64)
}

pub fn raise(w: u64) {
    use x11rb::{protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask}, wrapper::ConnectionExt as _};
    let Ok((c, root, _)) = x_root() else { return };
    let Some(atom) = x_atom(&c, "_NET_ACTIVE_WINDOW") else { return };
    // 2 means that the user asked for it, so the window manager doesn't hold it back.
    let e = ClientMessageEvent::new(32, w as u32, atom, [2, 0, 0, 0, 0]);
    let _ = c.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, e);
    let _ = c.sync();
}

/// Name of the program in front. Wayland does not tell, so this is X11 only.
pub fn active_app() -> Option<String> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") {
        return None;
    }
    type X = (x11rb::rust_connection::RustConnection, u32, u32);
    static X: Mutex<Option<X>> = Mutex::new(None);
    let mut x = X.lock().unwrap();
    if x.is_none() {
        let (c, s) = x11rb::connect(None).ok()?;
        let root = x11rb::connection::Connection::setup(&c).roots[s].root;
        let atom = c.intern_atom(false, b"_NET_ACTIVE_WINDOW").ok()?.reply().ok()?.atom;
        *x = Some((c, root, atom));
    }
    let (c, root, atom) = x.as_ref()?;
    let win = c.get_property(false, *root, *atom, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?.value32()?.next()?;
    let class = c.get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256).ok()?.reply().ok()?.value;
    let last = class.split(|b| *b == 0).filter(|s| !s.is_empty()).next_back()?;
    Some(String::from_utf8_lossy(last).to_lowercase())
}

// ---------------------------------------------------------------- session & system

pub fn is_locked() -> bool {
    type P = zbus::blocking::Proxy<'static>;
    static P: Mutex<Option<P>> = Mutex::new(None);
    let mut p = P.lock().unwrap();
    if p.is_none() {
        *p = zbus::blocking::Connection::system().ok().and_then(|c| {
            zbus::blocking::proxy::Builder::new(&c)
                .destination("org.freedesktop.login1").ok()?
                .path("/org/freedesktop/login1/session/auto").ok()?
                .interface("org.freedesktop.login1.Session").ok()?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build().ok()
        });
    }
    p.as_ref().and_then(|p| p.get_property::<bool>("LockedHint").ok()).unwrap_or(false)
}

pub fn system(what: &str) -> Res {
    let cmd = |s: &str| {
        let mut p = s.split(' ');
        let mut c = command(p.next().unwrap());
        c.args(p);
        spawn(c)
    };
    match what {
        "lock" => output("loginctl", &["lock-session"]).map(|_| ()).or_else(|_| cmd("xdg-screensaver lock")),
        "sleep" => cmd("systemctl suspend"),
        "shutdown" => cmd("systemctl poweroff"),
        "restart" => cmd("systemctl reboot"),
        "logout" if on_path("gnome-session-quit") => cmd("gnome-session-quit --logout --no-prompt"),
        "logout" => {
            let id = std::env::var("XDG_SESSION_ID").map_err(|_| "Could not find the current session")?;
            output("loginctl", &["terminate-session", &id]).map(|_| ())
        }
        "screenshot" => tap("PrintScreen"),
        "desktop" => tap("MetaLeft+KeyD"),
        "taskmgr" => first_of(&["missioncenter", "gnome-system-monitor", "plasma-systemmonitor", "ksysguard",
                                "xfce4-taskmanager", "mate-system-monitor", "cinnamon-system-monitor"]),
        "files" => open(&std::env::var("HOME").unwrap_or("/".into())),
        "settings" => first_of(&["gnome-control-center", "systemsettings", "systemsettings5", "xfce4-settings-manager",
                                 "cinnamon-settings", "mate-control-center", "cosmic-settings"]),
        "calc" => first_of(&["gnome-calculator", "kcalc", "mate-calc", "galculator", "qalculate-gtk", "xcalc"]),
        _ => Err(format!("unknown system action {what}")),
    }
}

/// (busy, total) processor time since boot.
pub fn cpu_times() -> (u64, u64) {
    let s = fs::read_to_string("/proc/stat").unwrap_or_default();
    let v: Vec<u64> = s.lines().next().unwrap_or("").split_whitespace().skip(1).take(8)
        .filter_map(|n| n.parse().ok()).collect();
    let total = v.iter().sum();
    let idle = v.get(3).unwrap_or(&0) + v.get(4).unwrap_or(&0);
    (total - idle, total)
}

/// Used share of the memory, 0.0 ..= 1.0
pub fn memory() -> f32 {
    let s = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| s.lines().find(|l| l.starts_with(k))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<f32>().ok()).unwrap_or(0.0);
    let total = get("MemTotal:");
    if total > 0.0 { 1.0 - get("MemAvailable:") / total } else { 0.0 }
}

/// Bytes received and sent since boot, without virtual adapters.
pub fn net_bytes() -> (u64, u64) {
    let s = fs::read_to_string("/proc/net/dev").unwrap_or_default();
    let mut sum = (0, 0);
    for l in s.lines().skip(2) {
        let Some((name, v)) = l.split_once(':') else { continue };
        let name = name.trim();
        if ["lo", "veth", "docker", "br-", "virbr", "tun", "tap", "wg", "tailscale"].iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let n: Vec<u64> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        sum.0 += n.first().unwrap_or(&0);
        sum.1 += n.get(8).unwrap_or(&0);
    }
    sum
}

/// (free, total) bytes of the drive that holds `path`.
pub fn disk(path: &str) -> Option<(u64, u64)> {
    let p = std::ffi::CString::new(if path.is_empty() { "/" } else { path }).ok()?;
    // SAFETY: statvfs only writes into the struct it is given.
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(p.as_ptr(), &mut s) == 0).then(|| (s.f_bavail as u64 * s.f_frsize as u64, s.f_blocks as u64 * s.f_frsize as u64))
    }
}

/// Charge (0.0 ..= 1.0) and whether it is charging.
pub fn battery() -> Option<(f32, bool)> {
    let dir = fs::read_dir("/sys/class/power_supply").ok()?.flatten().map(|e| e.path())
        .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("BAT")))?;
    let read = |f: &str| fs::read_to_string(dir.join(f)).ok();
    let pct: f32 = read("capacity")?.trim().parse().ok()?;
    Some((pct / 100.0, matches!(read("status").unwrap_or_default().trim(), "Charging" | "Full" | "Not charging")))
}

/// Load of an AMD graphics card (NVIDIA is asked through its own tool).
pub fn gpu_load() -> Option<f32> {
    fs::read_dir("/sys/class/drm").ok()?.flatten()
        .find_map(|e| fs::read_to_string(e.path().join("device/gpu_busy_percent")).ok()?.trim().parse::<f32>().ok())
        .map(|v| v / 100.0)
}

pub fn uptime() -> u64 {
    fs::read_to_string("/proc/uptime").ok()
        .and_then(|s| s.split('.').next()?.parse().ok()).unwrap_or(0)
}

/// Runs a command and returns what it prints.
pub fn capture(cmd: &str) -> Res<String> {
    output("sh", &["-c", cmd])
}

/// A helper program, started without any window.
pub fn tool(prog: &str) -> Command {
    command(prog)
}

// ---------------------------------------------------------------- Proton VPN

const PROTON: &str = "protonvpn";

fn proton(args: &[String]) -> Res<String> {
    if !on_path(PROTON) {
        return Err("Proton VPN's command line app is missing. Get it from protonvpn.com/support/linux-cli and sign in once with: protonvpn signin".into());
    }
    let o = command(PROTON).args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    // Some problems are only printed, without an error code.
    if o.status.success() && !out.trim_start().starts_with("Error") {
        return Ok(out.into_owned());
    }
    let all = format!("{err}\n{out}");
    let line = all.lines().map(str::trim).find(|l| l.starts_with("Error")).or(all.lines().map(str::trim).rfind(|l| !l.is_empty()));
    Err(format!("Proton VPN: {}", line.unwrap_or("something went wrong").trim_start_matches("Error:").trim()))
}

/// Something that changes with every connection, or `None` while there is none.
pub fn vpn_device() -> Option<String> {
    fs::read_to_string("/sys/class/net/proton0/ifindex").ok().map(|s| s.trim().into())
}

pub fn vpn_status() -> Option<String> {
    proton(&["status".into()]).ok()
}

pub fn vpn_connect(args: &[String]) -> Res {
    proton(args).map(|_| ())
}

pub fn vpn_disconnect() -> Res {
    proton(&["disconnect".into()]).map(|_| ())
}

pub fn vpn_set(key: &str, value: &str) -> Res {
    proton(&["config".into(), "set".into(), key.into(), value.into()]).map(|_| ())
}

// ---------------------------------------------------------------- staying awake, dark mode

/// The desktop forgets the wish as soon as the connection is closed, so nothing can be left over.
pub fn keep_awake(on: bool) -> Res {
    static HELD: Mutex<Option<(Option<zbus::blocking::Connection>, Option<std::process::Child>)>> = Mutex::new(None);
    let mut held = HELD.lock().unwrap();
    if let Some((_, Some(mut c))) = held.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    if !on {
        return Ok(());
    }
    let bus = zbus::blocking::Connection::session().ok().filter(|c| {
        ["/org/freedesktop/ScreenSaver", "/ScreenSaver"].iter().any(|path| {
            c.call_method(Some("org.freedesktop.ScreenSaver"), *path, Some("org.freedesktop.ScreenSaver"), "Inhibit",
                &("S10 Studio", "Keep awake")).is_ok()
        })
    });
    // Ends together with this app, because its input is closed then.
    let child = command("systemd-inhibit").args(["--what=idle:sleep", "--who=S10 Studio", "--why=Keep awake", "cat"])
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
    std::thread::sleep(Duration::from_millis(150));
    let child = child.and_then(|mut c| matches!(c.try_wait(), Ok(None)).then_some(c));
    if bus.is_none() && child.is_none() {
        return Err("This desktop can't be kept awake".into());
    }
    *held = Some((bus, child));
    Ok(())
}

fn on_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("KDE"))
}

pub fn is_dark() -> Option<bool> {
    let s = if on_kde() {
        ["kreadconfig6", "kreadconfig5"].iter().find_map(|p| output(p, &["--group", "General", "--key", "ColorScheme"]).ok())
    } else {
        output("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"]).ok()
    };
    s.map(|s| s.to_lowercase().contains("dark"))
}

pub fn set_dark(on: bool) -> Res {
    if on_kde() {
        return output("plasma-apply-colorscheme", &[if on { "BreezeDark" } else { "BreezeLight" }]).map(|_| ());
    }
    output("gsettings", &["set", "org.gnome.desktop.interface", "color-scheme", if on { "prefer-dark" } else { "default" }])
        .map(|_| ()).map_err(|_| "This desktop has no dark mode that can be switched".into())
}

/// What is playing, through the desktop's media interface.
pub fn playing() -> Option<Track> {
    use zbus::{blocking::{fdo::DBusProxy, Connection, Proxy}, zvariant::{Array, OwnedValue}};
    static C: Mutex<Option<Connection>> = Mutex::new(None);
    let c = {
        let mut c = C.lock().unwrap();
        if c.is_none() {
            *c = Connection::session().ok();
        }
        c.clone()?
    };
    let names = DBusProxy::new(&c).ok()?.list_names().ok()?;
    let players: Vec<_> = names.iter().filter(|n| n.starts_with("org.mpris.MediaPlayer2."))
        .filter_map(|n| Proxy::new(&c, n.to_string(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player").ok()).collect();
    let state = |p: &Proxy| p.get_property::<String>("PlaybackStatus").unwrap_or_default();
    let p = players.iter().find(|p| state(p) == "Playing").or_else(|| players.iter().find(|p| state(p) == "Paused"))?;
    let m: HashMap<String, OwnedValue> = p.get_property("Metadata").ok()?;
    let title = m.get("xesam:title").and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default();
    let artist = m.get("xesam:artist").and_then(|v| v.downcast_ref::<Array>().ok())
        .and_then(|a| a.iter().next().and_then(|v| v.downcast_ref::<String>().ok())).unwrap_or_default();
    let micros = |v: Option<i64>| v.unwrap_or(0).max(0) as f64 / 1e6;
    let length = m.get("mpris:length")
        .and_then(|v| v.downcast_ref::<i64>().ok().or_else(|| v.downcast_ref::<u64>().ok().map(|n| n as i64)));
    (!title.is_empty()).then(|| Track {
        title,
        artist,
        cover: m.get("mpris:artUrl").and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default(),
        at: micros(p.get_property("Position").ok()),
        length: micros(length),
        playing: state(p) == "Playing",
    })
}

/// The picture of the song or album.
pub fn cover(t: &Track) -> Option<Vec<u8>> {
    if let Some(path) = t.cover.strip_prefix("file://") {
        let mut out = Vec::new();
        let b = path.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let hex = (b[i] == b'%').then(|| path.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
            out.push(hex.unwrap_or(b[i]));
            i += if hex.is_some() { 3 } else { 1 };
        }
        return fs::read(PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(out))).ok();
    }
    if !t.cover.starts_with("http") {
        return None;
    }
    crate::web::agent(10).get(&t.cover).call().ok()?.body_mut().with_config().limit(10 << 20).read_to_vec().ok()
}

// ---------------------------------------------------------------- one-time device permissions

const RULES: &str = include_str!("../../packaging/60-s10-studio.rules");
const RULES_PATH: &str = "/etc/udev/rules.d/60-s10-studio.rules";

pub fn needs_setup() -> bool {
    fs::OpenOptions::new().write(true).open("/dev/uinput").is_err()
}

/// Asks for the admin password once and installs the udev rule.
pub fn setup_access() -> Res {
    let script = format!(
        "set -e\ncat > {RULES_PATH} <<'EOF'\n{RULES}\nEOF\nmodprobe uinput || true\n\
         udevadm control --reload\nudevadm trigger --subsystem-match=hidraw --subsystem-match=misc\nudevadm settle -t 5 || true\n"
    );
    let st = command("pkexec").args(["sh", "-c", &script]).status().map_err(|e| format!("pkexec: {e}"))?;
    if st.success() { Ok(()) } else { Err("Setup was cancelled".into()) }
}

/// Installs a downloaded package with the system's package manager.
pub fn install_package(path: &Path) -> Res {
    let p = path.to_string_lossy();
    let args: Vec<&str> = if p.ends_with(".deb") {
        vec!["apt-get", "install", "-y", "--allow-downgrades", &p]
    } else if on_path("dnf") {
        vec!["dnf", "install", "-y", &p]
    } else if on_path("zypper") {
        vec!["zypper", "--non-interactive", "install", "--allow-unsigned-rpm", &p]
    } else {
        vec!["rpm", "-U", &p]
    };
    let st = command("pkexec").args(args).status().map_err(|e| format!("pkexec: {e}"))?;
    if st.success() { Ok(()) } else { Err("The update was not installed".into()) }
}

/// Puts quotes around the program in an autostart entry written as `Exec=/path --background`.
pub fn quote_exec(entry: &str) -> String {
    let line = |l: &str| match l.strip_prefix("Exec=").and_then(|x| x.strip_suffix(" --background")) {
        Some(path) if !path.starts_with('"') => {
            format!("Exec=\"{}\" --background\n", path.replace('\\', "\\\\").replace('"', "\\\""))
        }
        _ => format!("{l}\n"),
    };
    entry.lines().map(line).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn autostart_path_with_spaces() {
        let q = super::quote_exec("Name=a b\nExec=/a b/S10 Studio.AppImage --background\n");
        assert_eq!(q, "Name=a b\nExec=\"/a b/S10 Studio.AppImage\" --background\n");
        assert_eq!(super::quote_exec(&q), q);
    }

    use super::*;

    #[test]
    fn exec_lines() {
        assert_eq!(parse_exec(r#"env A=b "/opt/My App/app" --x=%% %U"#), ["env", "A=b", "/opt/My App/app", "--x=%"]);
        assert_eq!(exe_name(&parse_exec("env A=b /usr/bin/Firefox %u")), "firefox");
        assert_eq!(exe_name(&parse_exec("/usr/bin/flatpak run --command=x com.spotify.Client @@u %U @@")), "com.spotify.client");
    }

    #[test]
    fn desktop_entry() {
        let d = parse_desktop("#c\n[Desktop Entry]\nName=A=B\nExec=a\n[Desktop Action x]\nName=C\n");
        assert_eq!((d["Name"], d["Exec"]), ("A=B", "a"));
    }

    #[test]
    fn percentages() {
        assert_eq!(percent("Volume: front-left: 29491 /  45% / -20.81 dB"), Some(0.45));
        assert_eq!(percent("nothing"), None);
    }

    #[test]
    fn system_numbers_are_sane() {
        let (b, t) = cpu_times();
        assert!(t > 0 && b <= t);
        assert!((0.0..=1.0).contains(&memory()));
    }
}
