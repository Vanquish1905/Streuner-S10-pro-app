//! Minecraft shows "F13" for a key that no keyboard has. A small resource pack gives it the name it has on the deck.

use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    config::{Action, Config},
    platform::{self as os, Res},
};

const PACK: &str = "S10 Studio";

/// Name of every own key in a profile, by key code. The title of a key is its name.
pub fn names(cfg: &Config, profile: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut add = |a: &Action, title: &str| {
        a.walk(&mut |a| {
            let name = [a.str("name"), title].into_iter().map(clean).find(|n| !n.is_empty());
            if let ("game.own", false, Some(n)) = (a.kind.as_str(), a.str("key").is_empty(), name) {
                out.entry(a.str("key").to_string()).or_insert(n);
            }
        });
    };
    for page in cfg.profiles.iter().filter(|p| p.id == profile).flat_map(|p| &p.pages) {
        for t in page.keys.iter().chain(&page.strip).flatten() {
            add(&t.press, &t.title);
            add(&t.hold, "");
        }
        for a in page.dials.iter().flat_map(|d| d.actions()) {
            add(a, "");
        }
    }
    out
}

fn clean(s: &str) -> String {
    // "%" and the paragraph sign have a meaning in Minecraft's texts.
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !"%\u{a7}".contains(*c)).take(40).collect()
}

/// What Minecraft calls a key internally.
fn label(code: &str) -> Option<String> {
    match code.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
        Some(n) => Some(format!("key.keyboard.f{n}")),
        None => os::scan_code(code).map(|n| format!("scancode.{n}")),
    }
}

/// Every Minecraft folder on this PC, also those of other launchers.
fn folders(home: &Path, data: &Path) -> Vec<PathBuf> {
    let mut v = vec![data.join(".minecraft"), home.join(".minecraft"), home.join(".var/app/com.mojang.Minecraft/.minecraft")];
    for list in [
        data.join("PrismLauncher/instances"),
        home.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher/instances"),
        data.join("ModrinthApp/profiles"),
        home.join("curseforge/minecraft/Instances"),
        home.join("Documents/curseforge/minecraft/Instances"),
    ] {
        for d in fs::read_dir(list).into_iter().flatten().flatten() {
            v.extend([d.path(), d.path().join(".minecraft"), d.path().join("minecraft")]);
        }
    }
    // Minecraft creates this file at its first start.
    v.retain(|d| d.join("options.txt").is_file());
    v.sort();
    v.dedup();
    v
}

fn write(game: &Path, names: &BTreeMap<String, String>) -> std::io::Result<()> {
    let texts: Map<String, Value> = names.iter().filter_map(|(k, n)| Some((label(k)?, json!(n)))).collect();
    let dir = game.join("resourcepacks").join(PACK);
    let lang = dir.join("assets/minecraft/lang");
    fs::create_dir_all(&lang)?;
    // One pack for every version since 1.13.
    let meta = json!({"pack": {"pack_format": 34, "supported_formats": [4, 9999], "min_format": 4, "max_format": 9999,
        "description": "Names of your stream deck keys"}});
    fs::write(dir.join("pack.mcmeta"), meta.to_string())?;
    let options = fs::read_to_string(game.join("options.txt")).unwrap_or_default();
    let own = options.lines().find_map(|l| l.strip_prefix("lang:")).unwrap_or("en_us").trim().to_lowercase();
    for l in ["en_us", own.as_str()] {
        if l.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            fs::write(lang.join(format!("{l}.json")), Value::Object(texts.clone()).to_string())?;
        }
    }
    Ok(())
}

/// Writes the names into every Minecraft folder and tells how many there are.
pub fn update(cfg: &Config) -> Res<usize> {
    let names = names(cfg, &cfg.settings.mc_profile);
    if names.is_empty() {
        return Err("Give your own keys a title first".into());
    }
    let dir = |k: &str| std::env::var_os(k).map(PathBuf::from).unwrap_or_default();
    let (home, data) = match cfg!(windows) {
        true => (dir("USERPROFILE"), dir("APPDATA")),
        false => (dir("HOME"), dir("HOME").join(".local/share")),
    };
    let all = folders(&home, &data);
    if all.is_empty() {
        return Err("Minecraft was not found. Start it once, then try again.".into());
    }
    all.iter().try_for_each(|g| write(g, &names)).map_err(|e| format!("Could not write the names: {e}"))?;
    Ok(all.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{act, Tile};

    #[test]
    fn own_keys_get_their_names() {
        let mut c = Config::default();
        c.normalize();
        let id = c.profiles[0].id.clone();
        let p = &mut c.profiles[0].pages[0];
        let own = |key: &str, name: &str| act("game.own", json!({"key": key, "name": name}));
        p.keys[0] = Some(Tile { title: "World\nmap 100%".into(), press: own("F13", ""), ..Default::default() });
        p.keys[1] = Some(Tile { press: own("F14", ""), ..Default::default() });
        p.dials[0].press = own("Own1", "Zoom");
        let n = names(&c, &id);
        assert_eq!(n.len(), 2, "a key without a title has no name: {n:?}");

        let home = std::env::temp_dir().join(format!("s10-mc-{}", std::process::id()));
        let game = home.join("PrismLauncher/instances/One/minecraft");
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(home.join(".minecraft")).unwrap(); // never started, so not touched
        fs::write(game.join("options.txt"), "fov:0.0\nlang:de_de\n").unwrap();
        assert_eq!(folders(&home, &home), [game.clone()]);
        write(&game, &n).unwrap();
        let lang = game.join("resourcepacks/S10 Studio/assets/minecraft/lang");
        for l in ["en_us", "de_de"] {
            let v: Value = serde_json::from_str(&fs::read_to_string(lang.join(format!("{l}.json"))).unwrap()).unwrap();
            assert_eq!(v["key.keyboard.f13"], "World map 100");
            assert_eq!(v[format!("scancode.{}", os::scan_code("Own1").unwrap())], "Zoom");
        }
        fs::remove_dir_all(home).unwrap();
    }
}
