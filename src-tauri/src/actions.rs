//! Runs what the user put on a key.

use serde_json::json;
use std::time::Duration;

use crate::{
    config::Action,
    discord::Cmd as D,
    hub::{Msg, Shared},
    obs::Cmd as O,
    platform::{self as os, Change, Res},
    sound,
};

/// Actions that do something while held and something else on release.
pub fn is_momentary(a: &Action) -> bool {
    matches!(a.kind.as_str(), "mic.ptt" | "mic.ptm" | "discord.ptt" | "discord.ptm")
        || a.kind == "key.hotkey" && a.bool("hold")
}

/// Handled by the engine because they change what the deck shows.
fn is_deck(kind: &str) -> bool {
    ["page.", "folder.enter", "folder.back", "profile.", "deck.", "info.timer", "info.stopwatch", "info.counter",
     "flow.toggle", "key.switch"].iter().any(|p| kind.starts_with(p))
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

/// Uses the Discord connection, or the backup shortcut without one.
fn discord(hub: &Shared, a: &Action, cmd: D) -> Res {
    if hub.status.lock().unwrap().discord.connected {
        return hub.discord.send(cmd).map_err(|e| e.to_string());
    }
    match a.str("keys") {
        "" => Err("Discord is not connected. Set it up in Settings > Discord.".into()),
        k => os::tap(k),
    }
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
pub fn momentary(hub: &Shared, a: &Action, down: bool) -> Res {
    match a.kind.as_str() {
        "mic.ptt" => os::change_level(true, Change::Mute(Some(!down))),
        "mic.ptm" => os::change_level(true, Change::Mute(Some(down))),
        "discord.ptt" | "discord.ptm" => {
            if hub.status.lock().unwrap().discord.connected {
                let mute = down == (a.kind == "discord.ptm");
                hub.discord.send(D::Mute(Some(mute))).map_err(|e| e.to_string())
            } else if a.str("keys").is_empty() {
                if down { discord(hub, a, D::Mute(None)) } else { Ok(()) }
            } else {
                os::press(a.str("keys"), down)
            }
        }
        _ => os::press(a.str("keys"), down),
    }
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
        momentary(hub, a, true)?;
        std::thread::sleep(Duration::from_millis(150));
        return momentary(hub, a, false);
    }
    let step = a.num("step", 2.0) as f32 / 100.0;
    let level = Change::Set(a.num("value", 50.0) as f32 / 100.0);
    match k {
        "" => Ok(()),
        "app.open" => os::launch_app(need(a, "app", "an app")?, a.str("args")),
        "web.open" => os::open(&crate::web::normalize(a.str("url"))?),
        "file.open" => os::open(need(a, "path", "a file")?),
        "folder.open" => os::open(need(a, "path", "a folder")?),
        "cmd.run" => os::run(need(a, "cmd", "a command")?),
        "app.close" => os::close_app(need(a, "name", "a program name")?, a.bool("force")),

        "key.hotkey" => os::tap(a.str("keys")),
        "key.text" => {
            os::type_text(need(a, "text", "some text")?)?;
            if a.bool("enter") { os::tap("Enter") } else { Ok(()) }
        }
        "mouse.click" => os::mouse_click(a.str("button")),
        "mouse.scroll" => {
            let n = a.num("amount", 3.0).clamp(1.0, 30.0) as i32;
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
        "sound.stop" => hub.sound.send(sound::Cmd::Stop).map_err(|e| e.to_string()),

        "vol.mute" => os::change_level(false, Change::Mute(switch(a))),
        "info.volume" => os::change_level(false, Change::Mute(None)),
        "vol.up" => os::change_level(false, Change::Add(step)),
        "vol.down" => os::change_level(false, Change::Add(-step)),
        "vol.set" => os::change_level(false, level),
        "vol.app" => os::change_app(need(a, "app", "an app")?, change(a)),
        "audio.output" => os::set_audio_device(false, need(a, "device", "a device")?),
        "audio.output_next" => next_device(false),

        "mic.mute" => os::change_level(true, Change::Mute(switch(a))),
        "info.mic" => os::change_level(true, Change::Mute(None)),
        "mic.up" => os::change_level(true, Change::Add(step)),
        "mic.down" => os::change_level(true, Change::Add(-step)),
        "mic.set" => os::change_level(true, level),
        "audio.input" => os::set_audio_device(true, need(a, "device", "a device")?),
        "audio.input_next" => next_device(true),

        "discord.mute" => discord(hub, a, D::Mute(switch(a))),
        "discord.deafen" => discord(hub, a, D::Deaf(switch(a))),
        "discord.join" => discord(hub, a, D::Voice(Some(need(a, "channel", "a channel ID")?.into()))),
        "discord.leave" => discord(hub, a, D::Voice(None)),
        "discord.text" => discord(hub, a, D::Text(need(a, "channel", "a channel ID")?.into())),
        "discord.input" => discord(hub, a, D::Volume { input: true, change: change(a) }),
        "discord.output" => discord(hub, a, D::Volume { input: false, change: change(a) }),
        "discord.noise" => discord(hub, a, D::Noise),
        "discord.mode" => discord(hub, a, D::Mode),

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

        "info.clock" | "info.date" => Ok(()),
        "info.cpu" | "info.ram" => os::system("taskmgr"),

        "flow.multi" => a.steps().iter().try_for_each(|s| run(hub, s, origin, depth + 1)),
        "flow.random" => {
            let s = a.steps();
            // The clock is random enough to pick a key press.
            let n = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.subsec_nanos() as usize / 1000);
            if s.is_empty() { Err("This key still needs steps".into()) } else { run(hub, &s[n % s.len()], origin, depth + 1) }
        }
        "flow.delay" => {
            std::thread::sleep(Duration::from_millis(a.num("ms", 500.0).clamp(0.0, 60000.0) as u64));
            Ok(())
        }
        "http.request" => http(a),
        _ => match k.strip_prefix("sys.") {
            Some(s) => os::system(s),
            None => Err(format!("Unknown action {k}")),
        },
    }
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
