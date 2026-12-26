//! Macros: recorded or hand-made lists of key presses, clicks and pauses, and keys that stay down.

use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use crate::{
    config::Action,
    hub::Shared,
    platform::{self as os, Res},
};

/// One line of a macro.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Step {
    /// `tap`, `down`, `up`, `wait`, `text`, `click`, `mdown`, `mup`, `move`, `by` or `scroll`.
    pub t: String,
    /// Shortcut, text or mouse button.
    pub k: String,
    pub ms: u64,
    pub x: i32,
    pub y: i32,
}

/// Running macros by the key that started them.
static RUNNING: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);
/// Keys and buttons that stay down until they are pressed again.
static LATCHED: Mutex<Vec<(String, Hold)>> = Mutex::new(Vec::new());

#[derive(Debug, Clone, PartialEq)]
pub enum Hold {
    Keys(String),
    Mouse(String),
}

impl Hold {
    fn set(&self, down: bool) -> Res {
        match self {
            Hold::Keys(k) => os::press(k, down),
            Hold::Mouse(b) => os::mouse_button(b, down),
        }
    }
}

fn active(hub: &Shared, origin: &str, on: bool) {
    hub.update(|s| {
        if on { s.active.insert(origin.into()) } else { s.active.remove(origin) };
    });
}

/// Presses and holds on the first call, releases on the second.
pub fn latch(hub: &Shared, origin: &str, h: Hold) -> Res {
    let mut l = LATCHED.lock().unwrap();
    if let Some(i) = l.iter().position(|x| x.1 == h) {
        let (from, h) = l.remove(i);
        active(hub, &from, false);
        return h.set(false);
    }
    h.set(true)?;
    l.push((origin.into(), h));
    active(hub, origin, true);
    Ok(())
}

/// Stops every macro and lets go of every key, so nothing can stay stuck.
pub fn stop_all(hub: &Shared) {
    for stop in RUNNING.lock().unwrap().iter().flat_map(|r| r.values()) {
        stop.store(true, Ordering::Relaxed);
    }
    for (from, h) in LATCHED.lock().unwrap().drain(..) {
        let _ = h.set(false);
        active(hub, &from, false);
    }
}

/// Tells one macro to stop. Returns whether it was running.
pub fn stop(origin: &str) -> bool {
    let r = RUNNING.lock().unwrap();
    let Some(s) = r.as_ref().and_then(|r| r.get(origin)) else { return false };
    s.store(true, Ordering::Relaxed);
    true
}

/// Sleeps, but wakes up soon after a stop. Returns false when stopped.
fn wait(ms: u64, stop: &AtomicBool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(15)));
    }
}

fn play(steps: &[Step], speed: f64, stop: &AtomicBool, down: &mut Vec<Hold>) -> Res {
    for s in steps {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let mut hold = |h: Hold, on: bool| -> Res {
            down.retain(|x| *x != h);
            h.set(on)?;
            if on {
                down.push(h);
            }
            Ok(())
        };
        match s.t.as_str() {
            "tap" => os::tap(&s.k)?,
            "down" => hold(Hold::Keys(s.k.clone()), true)?,
            "up" => hold(Hold::Keys(s.k.clone()), false)?,
            "wait" => {
                wait((s.ms as f64 / speed) as u64, stop);
            }
            "text" => os::type_text(&s.k)?,
            "click" => os::mouse_click(&s.k)?,
            "mdown" => hold(Hold::Mouse(s.k.clone()), true)?,
            "mup" => hold(Hold::Mouse(s.k.clone()), false)?,
            "move" => os::mouse_to(s.x, s.y)?,
            "by" => os::mouse_by(s.x, s.y)?,
            "scroll" => os::mouse_scroll(0, s.y.clamp(-100, 100))?,
            x => return Err(format!("Unknown macro step {x}")),
        }
    }
    Ok(())
}

fn steps(a: &Action) -> Vec<Step> {
    if a.kind == "key.repeat" {
        let what = a.str("what");
        let press = if what == "key" {
            Step { t: "tap".into(), k: a.str("keys").into(), ..Default::default() }
        } else {
            Step { t: "click".into(), k: what.into(), ..Default::default() }
        };
        return vec![press, Step { t: "wait".into(), ms: a.num("ms", 100.0).clamp(1.0, 3_600_000.0) as u64, ..Default::default() }];
    }
    a.p.get("events").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// Plays a macro in the calling thread until it is done or stopped.
pub fn run(hub: &Shared, a: &Action, origin: &str) -> Res {
    match begin(hub, a, origin)? {
        Some((steps, token)) => finish(hub, a, origin, &steps, &token),
        None => Ok(()),
    }
}

/// Registers a macro, so that it can be stopped from now on. `None` if there is nothing to start.
#[allow(clippy::type_complexity)]
fn begin(hub: &Shared, a: &Action, origin: &str) -> Res<Option<(Vec<Step>, Arc<AtomicBool>)>> {
    let steps = steps(a);
    if steps.is_empty() {
        return Err("This macro is still empty".into());
    }
    if a.str("repeat") == "toggle" && stop(origin) {
        return Ok(None);
    }
    let token = Arc::new(AtomicBool::new(false));
    {
        let mut r = RUNNING.lock().unwrap();
        let r = r.get_or_insert_with(HashMap::new);
        if r.contains_key(origin) {
            return Ok(None); // still busy with the last press
        }
        r.insert(origin.into(), token.clone());
    }
    active(hub, origin, true);
    Ok(Some((steps, token)))
}

fn finish(hub: &Shared, a: &Action, origin: &str, steps: &[Step], token: &AtomicBool) -> Res {
    let times = match a.str("repeat") {
        "times" => a.num("times", 3.0).clamp(1.0, 100_000.0) as u64,
        "held" | "toggle" => u64::MAX,
        _ => 1,
    };
    let speed = a.num("speed", 100.0).clamp(10.0, 1000.0) / 100.0;
    let mut down = vec![];
    let mut result = Ok(());
    for i in 0..times {
        result = play(steps, speed, token, &mut down);
        // The short pause keeps an endless macro without any wait from flooding the PC.
        if result.is_err() || token.load(Ordering::Relaxed) || i + 1 < times && !wait(5, token) {
            break;
        }
    }
    for h in down.into_iter().rev() {
        let _ = h.set(false);
    }
    RUNNING.lock().unwrap().as_mut().map(|r| r.remove(origin));
    active(hub, origin, false);
    result
}

/// A macro that runs while the key is held. Both calls return at once.
pub fn momentary(hub: &Shared, a: &Action, origin: &str, down: bool) -> Res {
    if !down {
        stop(origin);
    } else if let Some((steps, token)) = begin(hub, a, origin)? {
        let (hub, a, origin) = (hub.clone(), a.clone(), origin.to_string());
        std::thread::spawn(move || {
            if let Err(e) = finish(&hub, &a, &origin, &steps, &token) {
                hub.toast(&e);
                hub.send(crate::hub::Msg::Failed(origin));
            }
        });
    }
    Ok(())
}
