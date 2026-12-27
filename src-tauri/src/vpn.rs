//! Proton VPN. On Linux through Proton's official command line app. On Windows Proton offers no such thing, so there
//! the buttons of its own app are pressed. Signing in always happens in Proton's own app, never here.

use std::sync::Mutex;

use crate::{
    config::Action,
    hub::{Msg, Shared},
    platform::{self as os, Res},
    render::Live,
};

/// Arguments for the command line app. Values are joined with "=", so none of them can pass for an option.
fn wish(a: &Action) -> Res<Vec<String>> {
    let v = |k: &str, what: &str| match a.str(k).trim() {
        "" => Err(format!("This key still needs {what}")),
        s => Ok(s.to_string()),
    };
    let mut out = vec!["connect".to_string()];
    match a.str("to") {
        "country" => out.push(format!("--country={}", v("country", "a country")?)),
        "city" => out.push(format!("--city={}", v("city", "a city")?)),
        "server" => {
            let s = v("server", "a server, such as NL#12")?;
            if !s.chars().all(|c| c.is_ascii_alphanumeric() || "#-".contains(c)) || s.starts_with('-') {
                return Err("Servers are called like NL#12 or US-TX#5".into());
            }
            out.push(s);
        }
        "random" => out.push("--random".into()),
        _ => {}
    }
    match a.str("extra") {
        "p2p" => out.push("--p2p".into()),
        "securecore" => out.push("--securecore".into()),
        "tor" => out.push("--tor".into()),
        _ => {}
    }
    Ok(out)
}

pub fn run(hub: &Shared, a: &Action) -> Res {
    static ONE: Mutex<()> = Mutex::new(()); // two at the same time would get in each other's way
    let _one = ONE.try_lock().map_err(|_| "Proton VPN is still busy with the last key press")?;
    let r = match a.kind.as_str() {
        "vpn.connect" => os::vpn_connect(&wish(a)?),
        "vpn.disconnect" => os::vpn_disconnect(),
        "vpn.set" => {
            let (k, v) = a.str("set").split_once('=').ok_or("This key still needs a setting")?;
            os::vpn_set(k, v)
        }
        // The key and the display switch it on and off.
        _ if os::vpn_device().is_some() => os::vpn_disconnect(),
        _ => os::vpn_connect(&if a.kind == "info.vpn" { vec!["connect".into()] } else { wish(a)? }),
    };
    hub.send(Msg::Stale("vpn."));
    hub.send(Msg::Stale("info.vpn"));
    hub.send(Msg::Stale("info.ip"));
    r
}

pub fn state(a: &Action) -> Live {
    // Asking for the server takes a moment, so it only happens after something changed.
    static KNOWN: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));
    let Some(dev) = os::vpn_device() else { return Live::default() };
    if a.kind != "info.vpn" {
        return Live { on: true, ..Default::default() };
    }
    let mut k = KNOWN.lock().unwrap();
    if k.0 != dev {
        *k = (dev, os::vpn_status().map(|s| server(&s)).unwrap_or_default());
    }
    Live { on: true, icon: Some("lucide:shield-check".into()), big: Some(if k.1.is_empty() { "On".into() } else { k.1.clone() }), ..Default::default() }
}

/// "Server: NL#12 in Amsterdam, Netherlands" becomes two short lines.
fn server(status: &str) -> String {
    let Some(l) = status.lines().find_map(|l| l.trim().strip_prefix("Server:")) else { return String::new() };
    let (name, place) = l.trim().split_once(" in ").unwrap_or((l.trim(), ""));
    let place = place.split(',').next().unwrap_or("").trim();
    [os::lines(place, 11, 1), name.to_string()].join("\n").trim().to_string()
}

/// Address and country as the internet sees them: "ip=…" and "loc=…" lines.
pub fn address(answer: &str, show: &str) -> Option<String> {
    let get = |k: &str| answer.lines().find_map(|l| l.strip_prefix(k)).filter(|v| !v.is_empty());
    let (ip, loc) = (get("ip=")?, get("loc=").unwrap_or("–"));
    let ip = if ip.len() > 15 { format!("{}…", ip.chars().take(14).collect::<String>()) } else { ip.into() };
    Some(match show {
        "country" => loc.into(),
        "ip" => ip,
        _ => format!("{loc}\n{ip}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::act;
    use serde_json::json;

    #[test]
    fn wishes_become_arguments() {
        let w = |p| wish(&act("vpn.connect", p));
        assert_eq!(w(json!({})).unwrap(), ["connect"]);
        assert_eq!(w(json!({"to": "country", "country": "NL", "extra": "p2p"})).unwrap(), ["connect", "--country=NL", "--p2p"]);
        assert_eq!(w(json!({"to": "city", "city": "--tor"})).unwrap(), ["connect", "--city=--tor"]);
        assert_eq!(w(json!({"to": "server", "server": "US-TX#5"})).unwrap(), ["connect", "US-TX#5"]);
        for bad in ["--tor", "a b", ""] {
            assert!(w(json!({"to": "server", "server": bad})).is_err());
        }
        assert!(w(json!({"to": "country"})).is_err());
    }

    #[test]
    fn answers_are_read() {
        assert_eq!(server("Status: Connected\nServer: NL#12 in Amsterdam, Netherlands\nLoad: 4%"), "Amsterdam\nNL#12");
        assert_eq!(server("Status: Disconnected"), "");
        let t = "fl=1\nip=203.0.113.7\nloc=NL\n";
        assert_eq!(address(t, "").unwrap(), "NL\n203.0.113.7");
        assert_eq!(address(t, "country").unwrap(), "NL");
        assert!(address("<html>", "").is_none());
    }
}
