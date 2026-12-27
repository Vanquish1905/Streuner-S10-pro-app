//! Runs what the user put on a key.

use serde_json::json;
use std::time::Duration;

use crate::{
    config::Action,
    hub::{Msg, Shared},
    macros::{self, Hold},
    obs::Cmd as O,
    platform::{self as os, Change, Res},
    render::Live,
    sound,
};

/// Actions that do something while held and something else on release.
pub fn is_momentary(a: &Action) -> bool {
    match a.kind.as_str() {
        "mic.ptt" | "mic.ptm" | "discord.ptt" | "discord.ptm" => true,
        "key.hotkey" => a.bool("hold"),
        "game.key" | "game.own" => a.str("mode") == "follow",
        "macro.run" | "key.repeat" => a.str("repeat") == "held",
        k => k.starts_with("pack.") && a.bool("follow"),
    }
}

/// Shortcuts of a program ("pack."): the chosen command, or the user's own keys for it.
fn keys(a: &Action) -> &str {
    if a.kind == "game.own" {
        return a.str("key");
    }
    if a.kind.starts_with("discord.") && a.str("keys").is_empty() {
        return crate::render::KINDS.get(&a.kind).map_or("", |k| &k.key);
    }
    if a.kind.starts_with("pack.") && a.str("keys").is_empty() { a.str("cmd") } else { a.str("keys") }
}

/// Long enough for games, which look at the keyboard only once per picture.
pub const GAME_TAP: u64 = 55;

/// Handled by the engine because they change what the deck shows.
fn is_deck(kind: &str) -> bool {
    ["page.", "folder.enter", "folder.back", "profile.", "deck.", "info.timer", "info.focus", "info.stopwatch", "info.counter",
     "flow.toggle", "flow.cycle", "key.switch", "game.cooldown"].iter().any(|p| kind.starts_with(p))
}

fn change(a: &Action) -> Change {
    let v = a.num("value", 5.0) as f32 / 100.0;
    match a.str("mode") {
        "down" => Change::Add(-v),
        "set" => Change::Set(v),
        "mute" => Change::Mute(None),
        _ => Change::Add(v),
    }
}

fn switch(a: &Action) -> Option<bool> {
    match a.str("mode") {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn need<'a>(a: &'a Action, k: &str, what: &str) -> Res<&'a str> {
    match a.str(k).trim() {
        "" => Err(format!("This key still needs {what}")),
        s => Ok(s),
    }
}

/// The desktop app opens its own links without a browser.
fn channel(a: &Action) -> Res {
    let link = need(a, "channel", "a channel link")?;
    let path = link.split_once("/channels/").map(|x| x.1.trim_end_matches('/')).unwrap_or("");
    let ok = path.contains('/') && path.chars().all(|c| c.is_ascii_digit() || "/@me".contains(c));
    if !ok {
        return Err("Paste the channel's link: right-click it in Discord and choose Copy Link".into());
    }
    os::open(&format!("discord://-/channels/{path}"))
}

/// Discord goes by several names in the list of programs that play sound.
fn discord_volume(c: Change) -> Res {
    let hits = crate::meters::DISCORD.map(|n| os::change_app(n, c));
    if hits.iter().any(|h| h.is_ok()) { Ok(()) } else { Err("Discord is not playing any sound right now".into()) }
}

fn app_volume(hub: &Shared, app: &str, c: Change) -> Res {
    let r = if crate::meters::plain(app) == "discord" { discord_volume(c) } else { os::change_app(app, c) };
    hub.meters.poke();
    r
}

/// The program at a place of the mixer.
fn mixer_app(hub: &Shared, a: &Action) -> Res<String> {
    let st = hub.status.lock().unwrap();
    let app = crate::meters::find(&st, a).ok_or("No program plays sound at this place of the mixer")?;
    Ok(app.names[0].clone())
}

fn front() -> Res<String> {
    os::active_app().ok_or("This desktop doesn't tell which program is in front".into())
}

fn obs(hub: &Shared, c: O) -> Res {
    if !hub.status.lock().unwrap().obs.connected {
        return Err("OBS is not connected. Set it up in Settings > OBS.".into());
    }
    hub.obs.send(c).map_err(|e| e.to_string())
}

fn next_device(input: bool) -> Res {
    let l = os::audio_devices(input)?;
    if l.len() < 2 {
        return Err("There is only one device".into());
    }
    let i = l.iter().position(|d| d.default).unwrap_or(0);
    os::set_audio_device(input, &l[(i + 1) % l.len()].id)
}

/// Press and release of a momentary action.
pub fn momentary(hub: &Shared, a: &Action, origin: &str, down: bool) -> Res {
    match a.kind.as_str() {
        "macro.run" | "key.repeat" => macros::momentary(hub, a, origin, down),
        "mic.ptt" => os::change_level(true, Change::Mute(Some(!down))),
        "mic.ptm" => os::change_level(true, Change::Mute(Some(down))),
        _ => {
            #[cfg(test)]
            tests::PRESSED.lock().unwrap().push((origin.into(), keys(a).into(), down));
            os::press(keys(a), down)
        }
    }
}

/// Runs an action for a knob that was turned by `n` steps. Bigger steps are quicker than many small ones.
pub fn turn(hub: &Shared, a: &Action, origin: &str, n: u32) -> Res {
    if n > 1 {
        for k in ["step", "value", "px", "amount"] {
            let moves = k != "value" || matches!(a.str("mode"), "up" | "down");
            if moves && a.p.contains_key(k) {
                let mut b = a.clone();
                b.p.insert(k.into(), json!(a.num(k, 1.0) * n as f64));
                return run(hub, &b, origin, 0);
            }
        }
    }
    // Skipping five pages at once would only confuse.
    let n = if is_deck(&a.kind) && a.kind != "info.counter" { 1 } else { n.min(25) };
    (0..n).try_for_each(|_| run(hub, a, origin, 0))
}

/// Runs in its own thread, so waiting here never blocks the deck.
pub fn run(hub: &Shared, a: &Action, origin: &str, depth: u8) -> Res {
    if depth > 8 {
        return Err("Actions are nested too deeply".into());
    }
    let k = a.kind.as_str();
    if is_deck(k) {
        hub.send(Msg::Deck(a.clone(), origin.into()));
        return Ok(());
    }
    if is_momentary(a) {
        // Without a real "hold" (multi actions, knobs) this is a short press.
        if k == "macro.run" || k == "key.repeat" {
            let mut once = a.clone();
            once.p.insert("repeat".into(), json!("once"));
            return macros::run(hub, &once, origin);
        }
        if k.starts_with("pack.") || k == "game.key" || k == "game.own" {
            return os::tap_for(keys(a), GAME_TAP);
        }
        momentary(hub, a, origin, true)?;
        std::thread::sleep(Duration::from_millis(150));
        return momentary(hub, a, origin, false);
    }
    let step = a.num("step", 2.0) as f32 / 100.0;
    let level = Change::Set(a.num("value", 50.0) as f32 / 100.0);
    match k {
        "" => Ok(()),
        "app.open" => {
            let app = need(a, "app", "an app")?;
            os::in_front(os::app_names(app), || os::launch_app(app, a.str("args")))
        }
        "web.open" => {
            let url = crate::web::normalize(a.str("url"))?;
            let private = a.p.get("private").and_then(|v| v.as_bool()).unwrap_or(false);
            os::in_front(os::browser(), || if private { os::open_private(&url) } else { os::open(&url) })
        }
        "file.open" => {
            let path = need(a, "path", "a file")?;
            os::in_front(vec![], || os::open(path))
        }
        "folder.open" => {
            let path = need(a, "path", "a folder")?;
            os::in_front(vec![], || os::open(path))
        }
        "cmd.run" => {
            let cmd = need(a, "cmd", "a command")?;
            os::in_front(vec![], || os::run(cmd))
        }
        "app.close" => os::close_app(need(a, "name", "a program name")?, a.bool("force")),

        "key.hotkey" => os::tap(a.str("keys")),
        "key.text" => {
            os::type_text(need(a, "text", "some text")?)?;
            if a.bool("enter") { os::tap("Enter") } else { Ok(()) }
        }
        "key.latch" => macros::latch(hub, origin, Hold::Keys(need(a, "keys", "a shortcut")?.into())),
        "macro.run" | "key.repeat" => macros::run(hub, a, origin),
        "macro.stop" => {
            macros::stop_all(hub);
            Ok(())
        }
        "game.key" | "game.own" => {
            let key = need(a, if k == "game.own" { "key" } else { "keys" }, "a key")?;
            let ms = a.num("ms", GAME_TAP as f64).clamp(1.0, 10_000.0) as u64;
            match a.str("mode") {
                "toggle" => macros::latch(hub, origin, Hold::Keys(key.into())),
                "double" => {
                    os::tap_for(key, GAME_TAP)?;
                    pause(70);
                    os::tap_for(key, GAME_TAP)
                }
                _ => os::tap_for(key, ms),
            }
        }
        "game.cycle" => os::tap_for(&next_key(a)?, GAME_TAP),
        "game.chat" => {
            let text = need(a, "text", "a message")?;
            os::tap_for(need(a, "keys", "the key that opens the chat")?, GAME_TAP)?;
            pause(a.num("ms", 150.0).clamp(0.0, 5000.0) as u64);
            os::type_text(text)?;
            if a.bool("enter") {
                pause(50);
                os::tap_for("Enter", GAME_TAP)?;
            }
            Ok(())
        }
        "text.date" => os::type_text(&date(a.str("format"))),
        "text.line" => {
            let all: Vec<&str> = a.str("text").lines().filter(|l| !l.trim().is_empty()).collect();
            if all.is_empty() {
                return Err("This key still needs some lines of text".into());
            }
            let i = if a.str("order") == "next" { turn_of(a.str("text"), 1, all.len()) } else { random() % all.len() };
            os::type_text(all[i])?;
            if a.bool("enter") { os::tap("Enter") } else { Ok(()) }
        }

        "mouse.click" => os::mouse_click(a.str("button")),
        "mouse.latch" => macros::latch(hub, origin, Hold::Mouse(a.str("button").into())),
        "mouse.move" => os::mouse_to(px(a, "x"), px(a, "y")),
        "mouse.nudge" => match (a.str("dir"), px(a, "px")) {
            ("left", n) => os::mouse_by(-n, 0),
            ("up", n) => os::mouse_by(0, -n),
            ("down", n) => os::mouse_by(0, n),
            (_, n) => os::mouse_by(n, 0),
        },
        "mouse.click_at" => {
            let old = os::mouse_pos().ok().filter(|_| a.bool("back"));
            os::mouse_to(px(a, "x"), px(a, "y"))?;
            pause(40);
            os::mouse_click(a.str("button"))?;
            pause(40);
            old.map_or(Ok(()), |(x, y)| os::mouse_to(x, y))
        }
        "mouse.drag" => {
            let (x, y, x2, y2, b) = (px(a, "x"), px(a, "y"), px(a, "x2"), px(a, "y2"), a.str("button"));
            os::mouse_to(x, y)?;
            pause(40);
            os::mouse_button(b, true)?;
            // Small steps, because many programs ignore a drag that jumps.
            let r = (1..=20).try_for_each(|i| {
                pause(12);
                os::mouse_to(x + (x2 - x) * i / 20, y + (y2 - y) * i / 20)
            });
            pause(40);
            os::mouse_button(b, false).and(r)
        }
        "mouse.scroll" => {
            let n = a.num("amount", 3.0).clamp(1.0, 100.0) as i32;
            match a.str("dir") {
                "up" => os::mouse_scroll(0, n),
                "left" => os::mouse_scroll(-n, 0),
                "right" => os::mouse_scroll(n, 0),
                _ => os::mouse_scroll(0, -n),
            }
        }

        "media.play" => os::tap("MediaPlayPause"),
        "media.next" => os::tap("MediaTrackNext"),
        "media.prev" => os::tap("MediaTrackPrevious"),
        "media.stop" => os::tap("MediaStop"),
        "sound.play" => hub
            .sound
            .send(sound::Cmd::Play {
                path: need(a, "path", "a sound file")?.into(),
                volume: a.num("volume", 80.0) as f32 / 100.0,
                again: a.str("restart").into(),
            })
            .map_err(|e| e.to_string()),
        "sound.random" => {
            let dir = need(a, "path", "a folder with sounds")?;
            let all: Vec<_> = std::fs::read_dir(dir).map_err(|_| "The folder with sounds was not found")?.flatten().map(|f| f.path())
                .filter(|f| f.extension().is_some_and(|e| {
                    ["mp3", "wav", "ogg", "flac", "m4a", "aac"].contains(&e.to_string_lossy().to_lowercase().as_str())
                })).collect();
            if all.is_empty() {
                return Err("There are no sounds in this folder".into());
            }
            hub.sound
                .send(sound::Cmd::Play {
                    path: all[random() % all.len()].to_string_lossy().into(),
                    volume: a.num("volume", 80.0) as f32 / 100.0,
                    again: "restart".into(),
                })
                .map_err(|e| e.to_string())
        }
        "sound.stop" => hub.sound.send(sound::Cmd::Stop).map_err(|e| e.to_string()),

        "vol.mute" => os::change_level(false, Change::Mute(switch(a))),
        "info.volume" => os::change_level(false, Change::Mute(None)),
        "vol.up" => os::change_level(false, Change::Add(step)),
        "vol.down" => os::change_level(false, Change::Add(-step)),
        "vol.set" => os::change_level(false, level),
        "vol.app" => app_volume(hub, need(a, "app", "an app")?, change(a)),
        "vol.front" => app_volume(hub, &front()?, change(a)),
        "vol.mixer" => app_volume(hub, &mixer_app(hub, a)?, change(a)),
        "info.app_volume" => app_volume(hub, need(a, "app", "an app")?, Change::Mute(None)),
        "info.front_volume" => app_volume(hub, &front()?, Change::Mute(None)),
        "info.mixer" => app_volume(hub, &mixer_app(hub, a)?, Change::Mute(None)),
        "info.loud" => os::change_level(a.str("what") == "mic", Change::Mute(None)),
        "audio.output" => os::set_audio_device(false, need(a, "device", "a device")?),
        "audio.output_next" => next_device(false),

        "mic.mute" => os::change_level(true, Change::Mute(switch(a))),
        "info.mic" => os::change_level(true, Change::Mute(None)),
        "mic.up" => os::change_level(true, Change::Add(step)),
        "mic.down" => os::change_level(true, Change::Add(-step)),
        "mic.set" => os::change_level(true, level),
        "audio.input" => os::set_audio_device(true, need(a, "device", "a device")?),
        "audio.input_next" => next_device(true),

        "discord.output" => app_volume(hub, "discord", change(a)),
        "discord.join" | "discord.text" => channel(a),
        "discord.mute" | "discord.deafen" | "discord.mode" | "discord.streamer" | "discord.overlay" | "discord.leave" => {
            os::tap_for(keys(a), GAME_TAP)
        }

        "obs.scene" => {
            obs(hub, O::Request("SetCurrentProgramScene", json!({"sceneName": need(a, "scene", "a scene")?})))
        }
        "obs.record" => obs(hub, O::Request("ToggleRecord", json!({}))),
        "obs.pause" => obs(hub, O::Request("ToggleRecordPause", json!({}))),
        "obs.stream" => obs(hub, O::Request("ToggleStream", json!({}))),
        "obs.replay" => obs(hub, O::Request("ToggleReplayBuffer", json!({}))),
        "obs.replay_save" => obs(hub, O::Request("SaveReplayBuffer", json!({}))),
        "obs.vcam" => obs(hub, O::Request("ToggleVirtualCam", json!({}))),
        "obs.mute" => obs(hub, O::Request("ToggleInputMute", json!({"inputName": need(a, "source", "a source")?}))),
        "obs.source" => {
            obs(hub, O::ToggleSource { scene: a.str("scene").into(), source: need(a, "source", "a source")?.into() })
        }
        "obs.studio" => obs(hub, O::ToggleStudio),
        "obs.transition" => obs(hub, O::Request("TriggerStudioModeTransition", json!({}))),

        "info.cpu" | "info.ram" | "info.graph" | "info.gpu" | "info.net" | "info.disk" => os::in_front(vec![], || os::system("taskmgr")),
        "info.playing" | "info.progress" | "info.cover" => os::tap("MediaPlayPause"),
        "info.locks" => os::tap(match a.str("which") {
            "num" => "NumLock",
            "scroll" => "ScrollLock",
            _ => "CapsLock",
        }),
        "info.vpn" | "vpn.toggle" | "vpn.connect" | "vpn.disconnect" | "vpn.set" => crate::vpn::run(hub, a),
        "sys.awake" => {
            let on = switch(a).unwrap_or(!hub.status.lock().unwrap().awake);
            os::keep_awake(on)?;
            hub.update(|s| s.awake = on);
            Ok(())
        }
        "sys.theme" => {
            let dark = match a.str("mode") {
                "dark" => true,
                "light" => false,
                _ => !os::is_dark().unwrap_or(false),
            };
            os::set_dark(dark)?;
            hub.send(Msg::Stale("sys.theme"));
            Ok(())
        }
        "info.ip" | "info.weather" | "info.http" | "info.command" | "info.ping" | "info.slideshow" => {
            hub.send(Msg::Stale("info."));
            Ok(())
        }
        "info.dice" => {
            let n = 1 + random() % a.num("sides", 6.0).clamp(2.0, 1_000_000.0) as usize;
            hub.update(|s| {
                s.feeds.insert(crate::feeds::key(a), Live { big: Some(n.to_string()), ..Default::default() });
            });
            Ok(())
        }
        _ if k.starts_with("info.") => Ok(()),

        "clip.medal" => {
            // Medal saves a clip on a tap and starts or stops a long recording when the key is held.
            let ms = if a.str("do") == "record" { 1400 } else { GAME_TAP };
            os::tap_for(need(a, "keys", "Medal's clip key")?, ms)
        }
        "clip.fthr" => match a.str("cmd").trim() {
            "" => os::tap_for(need(a, "keys", "the clip shortcut you set in FTHR Clips")?, GAME_TAP),
            c => os::run(c),
        },
        "clip.other" => os::tap_for(need(a, "keys", "your clip app's shortcut")?, GAME_TAP),
        "ps.brush" => brush_drag(a),
        "ps.opacity" => opacity(a),
        _ if k.starts_with("ha.") => crate::ha::run(hub, a),
        _ if k.starts_with("pack.") => os::tap_for(need(a, if a.str("keys").is_empty() { "cmd" } else { "keys" }, "a command")?, GAME_TAP),

        "flow.multi" => a.steps().iter().try_for_each(|s| run(hub, s, origin, depth + 1)),
        "flow.random" => {
            let s = a.steps();
            if s.is_empty() { Err("This key still needs steps".into()) } else { run(hub, &s[random() % s.len()], origin, depth + 1) }
        }
        "flow.delay" => {
            std::thread::sleep(Duration::from_millis(a.num("ms", 500.0).clamp(0.0, 60000.0) as u64));
            Ok(())
        }
        "http.request" => http(a),
        _ => match k.strip_prefix("sys.") {
            Some(s @ ("taskmgr" | "files" | "settings" | "calc")) => os::in_front(vec![], || os::system(s)),
            Some(s) => os::system(s),
            None => Err(format!("Unknown action {k}")),
        },
    }
}

/// Goes through a list one by one. Keys with the same list share their place, so a knob can go both ways.
fn turn_of(list: &str, step: i64, len: usize) -> usize {
    static AT: std::sync::Mutex<std::collections::BTreeMap<String, i64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    let mut all = AT.lock().unwrap();
    let at = all.entry(list.into()).or_insert(if step > 0 { -1 } else { 0 });
    *at = (*at + step).rem_euclid(len as i64);
    *at as usize
}

fn next_key(a: &Action) -> Res<String> {
    let all: Vec<&str> = ["k1", "k2", "k3", "k4", "k5", "k6"].iter().map(|k| a.str(k)).filter(|k| !k.is_empty()).collect();
    if all.is_empty() {
        return Err("This key still needs some keys to go through".into());
    }
    let step = if a.str("dir") == "prev" { -1 } else { 1 };
    Ok(all[turn_of(&all.join(" "), step, all.len())].into())
}

fn date(format: &str) -> String {
    let f = match format {
        "time" => "%H:%M",
        "iso" => "%Y-%m-%d",
        "both" => "%d.%m.%Y %H:%M",
        "us" => "%m/%d/%Y",
        _ => "%d.%m.%Y",
    };
    chrono::Local::now().format(f).to_string()
}

/// The clock is random enough for a key press.
pub fn random() -> usize {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.subsec_nanos() as usize / 1000)
}

fn px(a: &Action, k: &str) -> i32 {
    a.num(k, 10.0).clamp(-30_000.0, 30_000.0) as i32
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Photoshop changes the brush when you drag with Alt and the right button: sideways the size, up and down the
/// hardness. Unlike the [ and ] shortcuts this works with every keyboard layout.
fn brush_drag(a: &Action) -> Res {
    let n = px(a, "px").clamp(-400, 400) * if a.str("mode") == "down" { -1 } else { 1 };
    let (x, y) = if a.str("what") == "hardness" { (0, -n) } else { (n, 0) };
    let old = os::mouse_pos();
    os::press("AltLeft", true)?;
    let r = os::mouse_button("right", true).and_then(|()| {
        pause(15);
        let r = os::mouse_by(x, y);
        pause(15);
        os::mouse_button("right", false).and(r)
    });
    os::press("AltLeft", false).and(r)?;
    old.map_or(Ok(()), |(x, y)| os::mouse_to(x, y))
}

/// Photoshop sets the opacity when you type a number, but has no shortcut for "more" or "less".
fn opacity(a: &Action) -> Res {
    static NOW: std::sync::Mutex<f64> = std::sync::Mutex::new(100.0);
    let mut now = NOW.lock().unwrap();
    let v = a.num("value", 10.0);
    *now = match a.str("mode") {
        "up" => *now + v,
        "down" => *now - v,
        _ => v,
    }.clamp(1.0, 100.0);
    let digits = match *now as u32 {
        100 => "0".into(),
        n if n % 10 == 0 => (n / 10).to_string(),
        n => format!("{n:02}"),
    };
    digits.chars().try_for_each(|d| os::tap(&format!("Numpad{d}")))
}

fn http(a: &Action) -> Res {
    let url = crate::web::normalize(a.str("url"))?;
    let method = match a.str("method") {
        "" => "GET",
        m => m,
    };
    let mut r = ureq::http::Request::builder().method(method).uri(url);
    if let Some((k, v)) = a.str("header").split_once(':') {
        r = r.header(k.trim(), v.trim());
    }
    let body = a.str("body");
    if body.trim_start().starts_with(['{', '[']) {
        r = r.header("Content-Type", "application/json");
    }
    let agent = crate::web::agent(10);
    let res = if method == "GET" || method == "DELETE" {
        agent.run(r.body(()).map_err(|e| e.to_string())?)
    } else {
        agent.run(r.body(body.to_string()).map_err(|e| e.to_string())?)
    };
    res.map(|_| ()).map_err(|e| format!("Web request failed: {e}"))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::config::act;

    /// What was pressed and released, for the tests of the engine.
    pub static PRESSED: std::sync::Mutex<Vec<(String, String, bool)>> = std::sync::Mutex::new(vec![]);

    #[test]
    fn discord_needs_no_setup_on_the_key() {
        assert_eq!(keys(&act("discord.ptt", json!({}))), "F24|F24");
        assert_eq!(keys(&act("discord.mute", json!({"keys": "KeyM|M"}))), "KeyM|M", "own keybinds still work");
        assert!(channel(&act("discord.join", json!({"channel": "12345"}))).is_err());
        assert!(channel(&act("discord.join", json!({"channel": "https://discord.com/channels/1/2;rm"}))).is_err());
    }

    #[test]
    fn keys_in_turn_go_both_ways() {
        let a = |dir: &str| act("game.cycle", json!({"dir": dir, "k1": "KeyA|A", "k2": "KeyB|B", "k3": "KeyC|C"}));
        let go = |d: &str| next_key(&a(d)).unwrap();
        assert_eq!([go("next"), go("next"), go("next"), go("next")], ["KeyA|A", "KeyB|B", "KeyC|C", "KeyA|A"]);
        assert_eq!([go("prev"), go("prev")], ["KeyC|C", "KeyB|B"]);
        assert!(next_key(&act("game.cycle", json!({}))).is_err());
    }

    #[test]
    fn own_keys_follow_the_deck_key() {
        let a = act("game.own", json!({"key": "F13", "mode": "follow"}));
        assert!(is_momentary(&a));
        assert_eq!(keys(&a), "F13");
    }
}
