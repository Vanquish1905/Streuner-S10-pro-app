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
    render::{self, Art, Live, Pic, GRAPH},
    web,
};

/// Seconds between two refreshes, or `None` for tiles that don't ask anything.
pub fn every(a: &Action) -> Option<u64> {
    Some(match a.kind.as_str() {
        "vpn.toggle" | "vpn.connect" | "vpn.disconnect" | "info.vpn" => 2,
        "sys.theme" => 5,
        "info.ip" => 300,
        "info.window" | "info.locks" | "info.progress" => 1,
        "info.net" | "info.playing" | "info.cover" | "info.graph" => 2,
        "info.slideshow" => a.num("every", 30.0).clamp(3.0, 86400.0) as u64,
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
            Some(os::Track { title: t, artist: by, .. }) => big(match a.str("show") {
                "title" => os::lines(&t, 11, 3),
                "artist" => os::lines(&by, 11, 3),
                _ => [os::lines(&t, 12, 2), os::lines(&by, 12, 1)].join("\n").trim().to_string(),
            }),
        }),
        "info.progress" => Ok(match os::playing() {
            None => Live::default(),
            Some(t) => {
                let left = a.str("show") == "left" && t.length > 0.0;
                let s = if left { t.length - t.at } else { t.at }.max(0.0) as u64;
                let time = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
                Live { bar: (t.length > 0.0).then(|| (t.at / t.length) as f32), ..big(format!("{}{time}", if left { "-" } else { "" })) }
            }
        }),
        "info.cover" => Ok(os::playing().map_or(Live::default(), |t| Live {
            big: a.bool("text").then(|| [os::lines(&t.title, 12, 2), os::lines(&t.artist, 12, 1)].join("\n").trim().to_string()),
            pic: cover(&t),
            ..Default::default()
        })),
        "info.graph" => graph(a.str("what")),
        "info.slideshow" => slideshow(a),
        "info.locks" => {
            let on = os::lock_key(match a.str("which") { "" => "caps", w => w });
            Ok(Live { on: on.ok_or("This keyboard doesn't tell")?, ..Default::default() })
        }
        "vpn.toggle" | "vpn.connect" | "vpn.disconnect" | "info.vpn" => Ok(crate::vpn::state(a)),
        "sys.theme" => Ok(Live { on: os::is_dark().unwrap_or(false), ..Default::default() }),
        "info.ip" => web::agent(8).get("https://www.cloudflare.com/cdn-cgi/trace").call().ok()
            .and_then(|mut r| r.body_mut().read_to_string().ok())
            .and_then(|t| crate::vpn::address(&t, a.str("show"))).map(big).ok_or("Your public address can't be loaded".into()),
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

/// The last cover is kept, because it is asked for every two seconds.
fn cover(t: &os::Track) -> Option<Pic> {
    static LAST: Mutex<Option<(String, Option<Pic>, Instant)>> = Mutex::new(None);
    let key = format!("{}\n{}\n{}", t.title, t.artist, t.cover);
    let mut last = LAST.lock().unwrap();
    if let Some((k, p, when)) = &*last {
        // Players often deliver the picture a little later than the title.
        if *k == key && (p.is_some() || when.elapsed() > Duration::from_secs(12)) {
            return p.clone();
        }
    }
    let since = last.as_ref().filter(|l| l.0 == key).map_or_else(Instant::now, |l| l.2);
    let p = os::cover(t).and_then(|b| render::decode(&b, 176)).map(|i| Pic::new(&i.resize(176, 176, image::imageops::FilterType::Triangle)));
    *last = Some((key, p.clone(), since));
    p
}

fn slideshow(a: &Action) -> Res<Live> {
    static AT: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
    let dir = need(a, "path")?;
    let mut all: Vec<_> = std::fs::read_dir(&dir).map_err(|_| "The folder with pictures was not found")?.flatten().map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|e| {
            ["png", "jpg", "jpeg", "webp", "gif", "bmp"].contains(&e.to_string_lossy().to_lowercase().as_str())
        })).collect();
    all.sort();
    if all.is_empty() {
        return Err("There are no pictures in this folder".into());
    }
    let mut at = AT.lock().unwrap();
    let n = at.get_or_insert_with(HashMap::new).entry(key(a)).or_default();
    if a.str("order") == "random" && all.len() > 1 {
        *n += 1 + crate::actions::random() % (all.len() - 1); // never the same one twice
    } else {
        *n += 1;
    }
    let file = all[(*n - 1) % all.len()].clone();
    drop(at);
    if std::fs::metadata(&file).map_or(0, |m| m.len()) > 60 << 20 {
        return Ok(big("–"));
    }
    let img = std::fs::read(&file).ok().and_then(|b| render::decode(&b, 176));
    Ok(img.map_or_else(|| big("–"), |i| Live { pic: Some(Pic::new(&render::shrink(i, 176, 112))), ..Default::default() }))
}

fn cpu() -> f32 {
    static LAST: Mutex<Option<(Instant, (u64, u64), f32)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    let now = os::cpu_times();
    let v = match *last {
        Some((t, _, v)) if t.elapsed() < Duration::from_millis(900) => return v,
        Some((_, old, v)) => {
            let all = now.1.saturating_sub(old.1);
            if all > 0 { (now.0.saturating_sub(old.0) as f32 / all as f32).clamp(0.0, 1.0) } else { v }
        }
        None => 0.0,
    };
    *last = Some((Instant::now(), now, v));
    v
}

fn graph(what: &str) -> Res<Live> {
    static ALL: Mutex<Option<HashMap<String, Vec<f32>>>> = Mutex::new(None);
    let part = |v: f32| (v * 100.0, format!("{}%", (v * 100.0).round()));
    let (v, text) = match what {
        "ram" => part(os::memory()),
        "gpu" => match gpu("load")?.bar {
            Some(v) => part(v),
            None => return Ok(big("–")),
        },
        "down" | "up" => {
            let s = speeds();
            let s = if what == "up" { s.1 } else { s.0 };
            (s as f32, format!("{}/s", size(s)))
        }
        "ping" => match ping("one.one.one.one")?.big {
            Some(t) => (t.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0.0), t),
            None => return Ok(big("–")),
        },
        _ => part(cpu()),
    };
    let mut all = ALL.lock().unwrap();
    let past = all.get_or_insert_with(HashMap::new).entry(what.into()).or_default();
    past.push(v);
    if past.len() > GRAPH {
        past.remove(0);
    }
    // Percentages have a fixed height, everything else fills the graph.
    let top = match what {
        "down" | "up" => past.iter().copied().fold(100_000.0, f32::max),
        "ping" => past.iter().copied().fold(50.0, f32::max),
        _ => 100.0,
    };
    Ok(Live { art: Some(Art::Graph(past.iter().map(|v| (v / top * 100.0).round() as u8).collect())), ..big(text) })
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

/// Bytes per second, received and sent.
fn speeds() -> (f64, f64) {
    /// Time and counters of the last look, and the speed that came out of it.
    type Last = (Instant, (u64, u64), (f64, f64));
    static LAST: Mutex<Option<Last>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    let now = os::net_bytes();
    match *last {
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
    }
}

fn net(show: &str) -> Live {
    let speed = speeds();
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
        ("latitude", &lat.to_string()), ("longitude", &lon.to_string()), ("timezone", "auto"), ("forecast_days", "2"),
        ("current", "temperature_2m,weather_code,wind_speed_10m,is_day,apparent_temperature,relative_humidity_2m"),
        ("daily", "temperature_2m_max,temperature_2m_min,precipitation_probability_max,weather_code,sunrise,sunset"),
        ("temperature_unit", if fahrenheit { "fahrenheit" } else { "celsius" }),
    ])?;
    Ok(forecast(&v, show))
}

fn forecast(v: &Value, show: &str) -> Live {
    let n = |v: &Value| v.as_f64().map_or("–".to_string(), |x| format!("{}", x.round()));
    let (c, d) = (&v["current"], &v["daily"]);
    // "2026-12-27T07:44"
    let time = |v: &Value| v.as_str().and_then(|s| s.split_once('T')).map_or("–".to_string(), |x| x.1.into());
    let sky = |code: &Value, day: bool| match (code.as_u64().unwrap_or(3), day) {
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
    let icon = sky(&c["weather_code"], c["is_day"] != 0);
    let (icon, text) = match show {
        "feels" => ("thermometer-sun", format!("{}°", n(&c["apparent_temperature"]))),
        "humidity" => ("droplets", format!("{}%", n(&c["relative_humidity_2m"]))),
        "tomorrow" => (sky(&d["weather_code"][1], true), format!("{}° / {}°", n(&d["temperature_2m_max"][1]), n(&d["temperature_2m_min"][1]))),
        "sunrise" => ("sunrise", time(&d["sunrise"][0])),
        "sunset" => ("sunset", time(&d["sunset"][0])),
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
            "daily": {"temperature_2m_max": [25.2], "temperature_2m_min": [11.0], "precipitation_probability_max": [80],
                "sunset": ["2026-07-01T20:58"], "weather_code": [61, 0]}});
        let l = forecast(&v, "");
        assert_eq!((l.big.as_deref(), l.icon.as_deref()), (Some("21°"), Some("lucide:cloud-rain")));
        assert_eq!(forecast(&v, "range").big.as_deref(), Some("25° / 11°"));
        assert_eq!(forecast(&v, "sunset").big.as_deref(), Some("20:58"));
        assert_eq!(forecast(&v, "tomorrow").icon.as_deref(), Some("lucide:sun"));
        assert_eq!(forecast(&json!({}), "rain").big.as_deref(), Some("–%"));
    }

    #[test]
    fn slideshow_goes_through_a_folder() {
        let d = std::env::temp_dir().join(format!("s10-show-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (n, c) in [("a.png", 10u8), ("b.png", 200)] {
            image::RgbaImage::from_pixel(300, 200, image::Rgba([c, 0, 0, 255])).save(d.join(n)).unwrap();
        }
        std::fs::write(d.join("notes.txt"), "x").unwrap();
        let a = crate::config::act("info.slideshow", json!({"path": d.to_string_lossy()}));
        let p: Vec<_> = (0..3).map(|_| slideshow(&a).unwrap().pic.unwrap()).collect();
        assert!(p[0] != p[1] && p[0] == p[2]);
        std::fs::remove_dir_all(d).unwrap();
        assert!(slideshow(&a).is_err());
    }

    #[test]
    fn graphs_collect_values() {
        graph("ram").unwrap();
        let Some(Art::Graph(v)) = graph("ram").unwrap().art else { panic!() };
        assert!(v.len() >= 2 && v.iter().all(|v| *v <= 100));
    }

    #[test]
    fn this_pc_answers() {
        assert!(os::disk("").is_some_and(|(f, t)| f <= t && t > 0));
        assert!(os::uptime() > 0);
        net("");
    }
}
