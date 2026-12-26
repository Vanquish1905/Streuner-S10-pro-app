//! Home Assistant through its REST interface. Nothing is asked unless a key needs it.

use serde::Serialize;
use serde_json::{json, Value};
use std::{sync::LazyLock, time::Duration};
use ureq::Agent;

use crate::{
    config::Action,
    hub::{Hub, Msg, Shared},
    platform::Res,
    render::Live,
};

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
    Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).user_agent("S10Studio").build().into()
});

#[derive(Debug, Serialize, PartialEq)]
pub struct Entity {
    pub id: String,
    pub name: String,
    pub state: String,
}

/// People usually type "homeassistant.local:8123". At home that is http.
fn base(url: &str) -> Res<String> {
    let u = url.trim().trim_end_matches('/');
    if u.is_empty() {
        return Err("Home Assistant is not set up. Open Settings > Home Assistant.".into());
    }
    Ok(if u.contains("://") { u.into() } else { format!("http://{u}") })
}

fn call(hub: &Hub, path: &str, body: Option<Value>) -> Res<Value> {
    let url = base(&hub.cfg.read().unwrap().settings.ha_url)? + path;
    let token = hub.secrets.lock().unwrap().ha_token.clone();
    if token.is_empty() {
        return Err("The Home Assistant token is missing. Open Settings > Home Assistant.".into());
    }
    let auth = format!("Bearer {token}");
    let r = match body {
        Some(b) => AGENT.post(&url).header("Authorization", &auth).send_json(b),
        None => AGENT.get(&url).header("Authorization", &auth).call(),
    };
    let mut r = r.map_err(|e| match e {
        ureq::Error::StatusCode(401 | 403) => "Home Assistant does not accept the token".to_string(),
        ureq::Error::StatusCode(404) => "Home Assistant does not know this device".into(),
        ureq::Error::StatusCode(400) => "Home Assistant did not accept this command".into(),
        e => format!("Home Assistant can't be reached: {e}"),
    })?;
    r.body_mut().with_config().limit(32 << 20).read_json().map_err(|_| "Home Assistant sent an unexpected answer".into())
}

pub fn entities(hub: &Hub) -> Res<Vec<Entity>> {
    let v = call(hub, "/api/states", None)?;
    let mut l: Vec<Entity> = v.as_array().into_iter().flatten().filter_map(|e| {
        let id = e["entity_id"].as_str()?.to_string();
        let name = e["attributes"]["friendly_name"].as_str().unwrap_or(&id).to_string();
        Some(Entity { id, name, state: e["state"].as_str().unwrap_or("").into() })
    }).collect();
    l.sort_by_cached_key(|e| e.name.to_lowercase());
    Ok(l)
}

fn entity(a: &Action) -> Res<&str> {
    let e = a.str("entity").trim();
    let ok = e.split_once('.').is_some_and(|(d, n)| {
        !d.is_empty() && !n.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    });
    if ok { Ok(e) } else { Err("This key still needs a device from Home Assistant".into()) }
}

fn service(hub: &Hub, name: &str, mut data: Value, entity: &str) -> Res {
    let (domain, service) = name.split_once('.').ok_or("A service looks like light.turn_on")?;
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
        return Err("A service looks like light.turn_on".into());
    }
    if !entity.is_empty() {
        data["entity_id"] = entity.into();
    }
    call(hub, &format!("/api/services/{domain}/{service}"), Some(data)).map(|_| ())
}

fn state(hub: &Hub, a: &Action) -> Res<Value> {
    call(hub, &format!("/api/states/{}", entity(a)?), None)
}

/// Turns "up" and "down" into a signed step; `None` means set the value.
fn step(a: &Action, default: f64) -> (Option<f64>, f64) {
    let v = a.num("value", default);
    match a.str("mode") {
        "up" => (Some(v), v),
        "down" => (Some(-v), v),
        _ => (None, v),
    }
}

pub fn run(hub: &Shared, a: &Action) -> Res {
    let e = if a.kind == "ha.service" { a.str("entity").trim() } else { entity(a)? };
    let domain = e.split('.').next().unwrap_or("");
    match a.kind.as_str() {
        "ha.toggle" => {
            let s = match a.str("mode") {
                "on" => "homeassistant.turn_on",
                "off" => "homeassistant.turn_off",
                _ => "homeassistant.toggle",
            };
            service(hub, s, json!({}), e)
        }
        "ha.brightness" => {
            let data = match step(a, 10.0) {
                (Some(d), _) => json!({"brightness_step_pct": d.clamp(-100.0, 100.0)}),
                (None, v) => json!({"brightness_pct": v.clamp(0.0, 100.0)}),
            };
            service(hub, "light.turn_on", data, e)
        }
        "ha.color" => {
            let c = crate::render::color(a.str("color")).ok_or("Choose a color first")?;
            service(hub, "light.turn_on", json!({"rgb_color": [c.0[0], c.0[1], c.0[2]]}), e)
        }
        "ha.warmth" => {
            let k = match step(a, 250.0) {
                (Some(d), _) => {
                    let s = &state(hub, a)?["attributes"];
                    let n = |k: &str, or: f64| s[k].as_f64().unwrap_or(or);
                    (n("color_temp_kelvin", 3500.0) + d).clamp(n("min_color_temp_kelvin", 2000.0), n("max_color_temp_kelvin", 6500.0))
                }
                (None, v) => v,
            };
            service(hub, "light.turn_on", json!({"color_temp_kelvin": k.round()}), e)
        }
        "ha.run" => match domain {
            "automation" => service(hub, "automation.trigger", json!({}), e),
            "button" | "input_button" => service(hub, &format!("{domain}.press"), json!({}), e),
            _ => service(hub, &format!("{domain}.turn_on"), json!({}), e),
        },
        "ha.climate" => {
            let t = match step(a, 0.5) {
                (Some(d), _) => {
                    let s = state(hub, a)?;
                    s["attributes"]["temperature"].as_f64().ok_or("This thermostat has no target temperature right now")? + d
                }
                (None, v) => v,
            };
            service(hub, "climate.set_temperature", json!({"temperature": (t * 10.0).round() / 10.0}), e)
        }
        "ha.cover" => {
            let s = match a.str("do") {
                "open" => "cover.open_cover",
                "close" => "cover.close_cover",
                "stop" => "cover.stop_cover",
                _ => "cover.toggle",
            };
            service(hub, s, json!({}), e)
        }
        "ha.media" => {
            let s = match a.str("do") {
                "next" => "media_player.media_next_track",
                "prev" => "media_player.media_previous_track",
                "up" => "media_player.volume_up",
                "down" => "media_player.volume_down",
                _ => "media_player.media_play_pause",
            };
            service(hub, s, json!({}), e)
        }
        "ha.service" => {
            let data = match a.str("data").trim() {
                "" => json!({}),
                d => serde_json::from_str::<Value>(d).ok().filter(Value::is_object)
                    .ok_or("The extra data must look like {\"brightness_pct\": 50}")?,
            };
            service(hub, a.str("service").trim(), data, e)
        }
        _ => Ok(()),
    }?;
    // Home Assistant needs a moment until the new state is known.
    let hub = hub.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(450));
        hub.send(Msg::Stale("ha."));
    });
    Ok(())
}

/// What a key shows about its device.
pub fn live(hub: &Hub, a: &Action) -> Res<Live> {
    let s = state(hub, a)?;
    Ok(look(&a.kind, &s))
}

fn look(kind: &str, s: &Value) -> Live {
    let state = s["state"].as_str().unwrap_or("");
    let at = &s["attributes"];
    let on = matches!(state, "on" | "open" | "opening" | "playing" | "home" | "heat" | "cool" | "heat_cool" | "auto" | "unlocked" | "detected");
    match kind {
        "ha.brightness" => {
            let v = at["brightness"].as_f64().unwrap_or(0.0) as f32 / 255.0;
            Live { on, big: Some(if on { format!("{}%", (v * 100.0).round()) } else { "Off".into() }), bar: Some(v), ..Default::default() }
        }
        "ha.climate" => Live {
            big: Some(at["temperature"].as_f64().or(at["current_temperature"].as_f64()).map_or("Off".into(), |t| format!("{t}°"))),
            ..Default::default()
        },
        "ha.state" => {
            let unit = at["unit_of_measurement"].as_str().unwrap_or("");
            let text = match state.parse::<f64>() {
                // Long fractions such as 21.483333 don't fit a key.
                Ok(n) => format!("{}{}{unit}", (n * 10.0).round() / 10.0, if unit.chars().count() > 2 { "\n" } else { "" }),
                Err(_) => {
                    let mut c = state.replace('_', " ").chars().collect::<Vec<_>>();
                    if let Some(f) = c.first_mut() {
                        *f = f.to_ascii_uppercase();
                    }
                    crate::platform::lines(&c.into_iter().collect::<String>(), 11, 3)
                }
            };
            Live { on, big: Some(text), ..Default::default() }
        }
        "ha.run" | "ha.color" | "ha.warmth" | "ha.service" => Live::default(),
        _ => Live { on, ..Default::default() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::act;

    #[test]
    fn addresses_and_names() {
        assert_eq!(base("homeassistant.local:8123/").unwrap(), "http://homeassistant.local:8123");
        assert_eq!(base("https://x.duckdns.org").unwrap(), "https://x.duckdns.org");
        assert!(base(" ").is_err());
        assert!(entity(&act("ha.toggle", json!({"entity": "light.kitchen"}))).is_ok());
        for bad in ["", "light", "light.x/../../y", "light.a b"] {
            assert!(entity(&act("ha.toggle", json!({"entity": bad}))).is_err(), "{bad}");
        }
    }

    #[test]
    fn states_become_pictures() {
        let l = look("ha.brightness", &json!({"state": "on", "attributes": {"brightness": 128}}));
        assert_eq!((l.on, l.big.as_deref()), (true, Some("50%")));
        let l = look("ha.state", &json!({"state": "21.4833", "attributes": {"unit_of_measurement": "°C"}}));
        assert_eq!(l.big.as_deref(), Some("21.5°C"));
        let l = look("ha.state", &json!({"state": "not_home", "attributes": {}}));
        assert_eq!((l.on, l.big.as_deref()), (false, Some("Not home")));
        assert!(look("ha.toggle", &json!({"state": "on"})).on);
    }
}
