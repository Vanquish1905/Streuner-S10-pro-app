//! Live tiles that need to ask something. They are only refreshed while they are on the deck.

use serde_json::Value;
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::{
    config::Action,
    hub::Shared,
    platform::{self as os, Res},
    render::Live,
    web,
};

/// Seconds between two refreshes, or `None` for tiles that don't ask anything.
pub fn every(a: &Action) -> Option<u64> {
    Some(match a.kind.as_str() {
        "info.window" => 1,
        "info.net" | "info.playing" => 2,
        "ha.toggle" | "ha.brightness" | "ha.climate" | "ha.cover" | "ha.media" | "ha.state" => 3,
        "info.gpu" | "info.ping" => 5,
        "info.disk" | "info.battery" | "info.uptime" => 30,
        "info.weather" => 900,
        "info.http" | "info.command" => a.num("every", 60.0).clamp(1.0, 86400.0) as u64,
        _ => return None,
    })
}

pub fn key(a: &Action) -> String {
    format!("{}{}", a.kind, Value::Object(a.p.clone()))
}

fn big(s: impl Into<String>) -> Live {
    Live { big: Some(s.into()), ..Default::default() }
}

fn meter(v: f32) -> Live {
    Live { big: Some(format!("{}%", (v * 100.0).round())), bar: Some(v), ..Default::default() }
}

pub fn size(n: f64) -> String {
    let (v, u) = match n {
        n if n >= 1e12 => (n / 1e12, "TB"),
        n if n >= 1e9 => (n / 1e9, "GB"),
        n if n >= 1e6 => (n / 1e6, "MB"),
        n => (n / 1e3, "KB"),
    };
    if v < 10.0 { format!("{v:.1} {u}") } else { format!("{v:.0} {u}") }
}

fn need(a: &Action, k: &str) -> Res<String> {
    match a.str(k).trim() {
        "" => Err(String::new()), // not filled in yet, that is no error to complain about
        s => Ok(s.into()),
    }
}

pub fn fetch(hub: &Shared, a: &Action) -> Res<Live> {
    match a.kind.as_str() {
        "info.window" => Ok(big(os::lines(&os::active_app().unwrap_or("–".into()), 11, 2))),
        "info.net" => Ok(net(a.str("show"))),
        "info.playing" => Ok(match os::playing() {
            None => Live::default(),
            Some((t, by)) => big(match a.str("show") {
                "title" => os::lines(&t, 11, 3),
                "artist" => os::lines(&by, 11, 3),
                _ => [os::lines(&t, 12, 2), os::lines(&by, 12, 1)].join("\n").trim().to_string(),
            }),
        }),
        "info.gpu" => gpu(a.str("show")),
        "info.ping" => ping(&need(a, "host")?),
        "info.disk" => {
            let (free, total) = os::disk(a.str("path")).ok_or("This drive was not found")?;
            Ok(Live { big: Some(size(free as f64)), bar: Some(1.0 - free as f32 / total.max(1) as f32), ..Default::default() })
        }
        "info.battery" => Ok(match os::battery() {
            None => big("No\nbattery"),
            Some((v, charging)) => Live { on: charging, ..meter(v) },
        }),
        "info.uptime" => {
            let m = os::uptime() / 60;
            Ok(big(if m >= 1440 { format!("{}d {}h", m / 1440, m / 60 % 24) } else { format!("{}h {}m", m / 60, m % 60) }))
        }
        "info.weather" => weather(&need(a, "place")?, a.str("unit") == "f", a.str("show")),
        "info.http" => {
            let url = web::normalize(&need(a, "url")?)?;
            let mut r = web::agent(10).get(&url).call().map_err(|e| format!("{url}: {e}"))?;
            let body = r.body_mut().with_config().limit(2 << 20).read_to_string().map_err(|e| e.to_string())?;
            Ok(big(format!("{}{}", os::lines(&pick(&body, a.str("path")), 11, 3), a.str("unit"))))
        }
        "info.command" => Ok(big(os::lines(&os::capture(&need(a, "cmd")?)?, 11, 3))),
        k if k.starts_with("ha.") => {
            need(a, "entity")?;
            crate::ha::live(hub, a)
        }
        _ => Ok(Live::default()),
    }
}

/// Follows a path such as `main.temp` or `items.0.name` through a JSON answer.
fn pick(body: &str, path: &str) -> String {
    if path.trim().is_empty() {
        return body.trim().into();
    }
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let found = path.trim().split('.').fold(&v, |v, k| match k.parse::<usize>() {
        Ok(i) if v.is_array() => &v[i],
        _ => &v[k],
    });
    match found {
        Value::String(s) => s.clone(),
        Value::Null => "–".into(),
        v => v.to_string(),
    }
}

fn net(show: &str) -> Live {
    /// Time and counters of the last look, and the speed that came out of it.
    type Last = (Instant, (u64, u64), (f64, f64));
    static LAST: Mutex<Option<Last>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    let now = os::net_bytes();
    let speed = match *last {
        // Two tiles that ask at the same moment share one measurement.
        Some((t, _, speed)) if t.elapsed() < Duration::from_millis(900) => speed,
        Some((t, old, _)) => {
            let s = t.elapsed().as_secs_f64();
            let v = (now.0.saturating_sub(old.0) as f64 / s, now.1.saturating_sub(old.1) as f64 / s);
            *last = Some((Instant::now(), now, v));
            v
        }
        None => {
            *last = Some((Instant::now(), now, (0.0, 0.0)));
            (0.0, 0.0)
        }
    };
    big(match show {
        "down" => format!("{}\n/s", size(speed.0)),
        "up" => format!("{}\n/s", size(speed.1)),
        _ => format!("D {}\nU {}", size(speed.0), size(speed.1)),
    })
}

fn gpu(show: &str) -> Res<Live> {
    let q = "nvidia-smi --query-gpu=utilization.gpu,temperature.gpu,memory.used,memory.total --format=csv,noheader,nounits";
    if let Ok(s) = os::capture(q) {
        let v: Vec<f32> = s.lines().next().unwrap_or("").split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let [load, temp, used, total] = v[..] {
            return Ok(match show {
                "temp" => big(format!("{temp}°")),
                "memory" => meter(used / total.max(1.0)),
                _ => meter(load / 100.0),
            });
        }
    }
    match os::gpu_load() {
        Some(v) if show == "load" || show.is_empty() => Ok(meter(v)),
        _ => Ok(big("–")),
    }
}

fn ping(host: &str) -> Res<Live> {
    use std::net::{TcpStream, ToSocketAddrs};
    let host = host.split("://").last().unwrap_or(host).split('/').next().unwrap_or("");
    let at = if host.contains(':') { host.to_string() } else { format!("{host}:443") };
    let addr = at.to_socket_addrs().ok().and_then(|mut a| a.next());
    let t = Instant::now();
    Ok(match addr.map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(3))) {
        // A refused connection still came back from the other side.
        Some(Ok(_)) => big(format!("{} ms", t.elapsed().as_millis())),
        Some(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => big(format!("{} ms", t.elapsed().as_millis())),
        _ => big("Offline"),
    })
}

fn weather(place: &str, fahrenheit: bool, show: &str) -> Res<Live> {
    static PLACES: Mutex<Option<HashMap<String, (f64, f64)>>> = Mutex::new(None);
    let get = |url: &str, q: &[(&str, &str)]| -> Res<Value> {
        web::agent(10).get(url).query_pairs(q.iter().copied()).call()
            .and_then(|mut r| r.body_mut().read_json()).map_err(|e| format!("The weather can't be loaded: {e}"))
    };
    let known = PLACES.lock().unwrap().as_ref().and_then(|p| p.get(place).copied());
    let (lat, lon) = match known {
        Some(p) => p,
        None => {
            let v = get("https://geocoding-api.open-meteo.com/v1/search", &[("name", place), ("count", "1")])?;
            let r = &v["results"][0];
            let p = r["latitude"].as_f64().zip(r["longitude"].as_f64()).ok_or(format!("No place called {place} was found"))?;
            PLACES.lock().unwrap().get_or_insert_with(HashMap::new).insert(place.into(), p);
            p
        }
    };
    let v = get("https://api.open-meteo.com/v1/forecast", &[
        ("latitude", &lat.to_string()), ("longitude", &lon.to_string()), ("timezone", "auto"), ("forecast_days", "1"),
        ("current", "temperature_2m,weather_code,wind_speed_10m,is_day"),
        ("daily", "temperature_2m_max,temperature_2m_min,precipitation_probability_max"),
        ("temperature_unit", if fahrenheit { "fahrenheit" } else { "celsius" }),
    ])?;
    Ok(forecast(&v, show))
}

fn forecast(v: &Value, show: &str) -> Live {
    let n = |v: &Value| v.as_f64().map_or("–".to_string(), |x| format!("{}", x.round()));
    let (c, d) = (&v["current"], &v["daily"]);
    let icon = match (c["weather_code"].as_u64().unwrap_or(3), c["is_day"] != 0) {
        (0 | 1, true) => "sun",
        (0 | 1, false) => "moon",
        (2, true) => "cloud-sun",
        (2, false) => "cloud-moon",
        (3, _) => "cloud",
        (45 | 48, _) => "cloud-fog",
        (51..=57, _) => "cloud-drizzle",
        (71..=77 | 85 | 86, _) => "cloud-snow",
        (95..=99, _) => "cloud-lightning",
        _ => "cloud-rain",
    };
    let (icon, text) = match show {
        "range" => ("thermometer", format!("{}° / {}°", n(&d["temperature_2m_max"][0]), n(&d["temperature_2m_min"][0]))),
        "rain" => ("umbrella", format!("{}%", n(&d["precipitation_probability_max"][0]))),
        "wind" => ("wind", format!("{} km/h", n(&c["wind_speed_10m"]))),
        _ => (icon, format!("{}°", n(&c["temperature_2m"]))),
    };
    Live { big: Some(text), icon: Some(format!("lucide:{icon}")), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_values_out_of_answers() {
        let b = r#"{"a":[{"n":"x"},{"n":4.5}],"0":"zero"}"#;
        assert_eq!(pick(b, "a.0.n"), "x");
        assert_eq!(pick(b, "a.1.n"), "4.5");
        assert_eq!(pick(b, "0"), "zero");
        assert_eq!(pick(b, "nope.x"), "–");
        assert_eq!(pick(" plain ", ""), "plain");
    }

    #[test]
    fn readable_sizes() {
        assert_eq!(size(1500.0), "1.5 KB");
        assert_eq!(size(25_000_000.0), "25 MB");
        assert_eq!(size(2.5e12), "2.5 TB");
    }

    #[test]
    fn weather_answers() {
        let v = json!({"current": {"temperature_2m": 21.4, "weather_code": 61, "is_day": 1},
            "daily": {"temperature_2m_max": [25.2], "temperature_2m_min": [11.0], "precipitation_probability_max": [80]}});
        let l = forecast(&v, "");
        assert_eq!((l.big.as_deref(), l.icon.as_deref()), (Some("21°"), Some("lucide:cloud-rain")));
        assert_eq!(forecast(&v, "range").big.as_deref(), Some("25° / 11°"));
        assert_eq!(forecast(&json!({}), "rain").big.as_deref(), Some("–%"));
    }

    #[test]
    fn this_pc_answers() {
        assert!(os::disk("").is_some_and(|(f, t)| f <= t && t > 0));
        assert!(os::uptime() > 0);
        net("");
    }
}
