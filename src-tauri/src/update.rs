//! Finds, checks and installs new versions from the project's GitHub releases.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

type Res<T> = Result<T, String>;

pub const REPO: &str = "Vanquish1905/Streuner-S10-pro-app";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Update {
    pub version: String,
    pub notes: String,
    pub size: u64,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    name: String,
    #[serde(skip)]
    sha256: String,
}

/// Without the "v" in front, also when typed as "v.1.2.3" or "V 1.2.3".
fn plain(tag: &str) -> &str {
    tag.trim_start_matches(['v', 'V', '.', ' '])
}

fn numbers(v: &str) -> Option<[u64; 3]> {
    let v = plain(v).split(['-', '+']).next()?;
    let mut it = v.split('.').map(|n| n.parse().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

/// The kind of package this copy was installed from.
fn suffix() -> &'static str {
    if cfg!(windows) {
        "-setup.exe"
    } else if std::env::var_os("APPIMAGE").is_some() {
        ".AppImage"
    } else if Path::new("/usr/bin/dpkg").exists() {
        ".deb"
    } else {
        ".rpm"
    }
}

fn pick(release: &Value, current: &str, suffix: &str) -> Result<Option<Update>, String> {
    let tag = release["tag_name"].as_str().unwrap_or("");
    let new = numbers(tag).ok_or("The latest release has no version number")?;
    if Some(new) <= numbers(current) {
        return Ok(None);
    }
    let asset = release["assets"].as_array().into_iter().flatten()
        .find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(suffix)))
        .ok_or("The new version is not available for this system yet")?;
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    // Without a checksum the download could not be verified, so don't offer it.
    let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:"))
        .ok_or("The new version has no checksum")?.to_lowercase();
    let name = text(&asset["name"]);
    if name.contains(['/', '\\']) {
        return Err("The new version has an invalid file name".into());
    }
    Ok(Some(Update {
        version: plain(tag).into(),
        notes: text(&release["body"]),
        size: asset["size"].as_u64().unwrap_or(0),
        url: text(&asset["url"]),
        name,
        sha256,
    }))
}

fn get(url: &str, accept: &str, token: &str, secs: u64) -> Result<ureq::Body, String> {
    let mut r = crate::web::agent(secs).get(url).header("Accept", accept);
    if !token.is_empty() {
        r = r.header("Authorization", format!("Bearer {token}"));
    }
    match r.call() {
        Ok(r) => Ok(r.into_body()),
        Err(ureq::Error::StatusCode(404)) => Err("No published version found".into()),
        Err(e) => Err(format!("Could not reach GitHub: {e}")),
    }
}

pub fn check(token: &str) -> Res<Option<Update>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let v: Value = get(&url, "application/vnd.github+json", token, 15)?.read_json().map_err(|e| e.to_string())?;
    pick(&v, VERSION, suffix())
}

/// Downloads a newer version to `to`, if there is one, for an installer that is older than the newest release.
pub fn fetch_newer(to: &Path) -> Res<bool> {
    let Some(u) = check("")? else { return Ok(false) };
    let body = get(&u.url, "application/octet-stream", "", 600)?;
    save_verified(body.into_reader(), to, &u.sha256, u.size, |_| ())?;
    Ok(true)
}

pub fn dir(base: &Path) -> PathBuf {
    base.join("update")
}

/// Removes leftovers of the previous update.
pub fn clean(base: &Path) {
    let _ = fs::remove_dir_all(dir(base));
}

fn save_verified(mut from: impl Read, to: &Path, sha256: &str, size: u64, mut progress: impl FnMut(f32)) -> Result<(), String> {
    let mut f = fs::File::create(to).map_err(|e| e.to_string())?;
    let (mut hash, mut buf, mut done) = (Sha256::new(), vec![0; 64 << 10], 0u64);
    loop {
        let n = from.read(&mut buf).map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done as f32 / size.max(1) as f32);
    }
    f.sync_all().map_err(|e| e.to_string())?;
    if crate::config::hex(&hash.finalize()) != sha256 {
        let _ = fs::remove_file(to);
        return Err("The download was damaged and has been deleted. Please try again.".into());
    }
    Ok(())
}

/// Downloads and installs. When this returns `Ok`, the app should restart (Windows: just quit).
pub fn install(u: &Update, base: &Path, token: &str, progress: impl FnMut(f32)) -> Result<(), String> {
    let d = dir(base);
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let file = d.join(&u.name);
    let body = get(&u.url, "application/octet-stream", token, 1800)?;
    save_verified(body.into_reader(), &file, &u.sha256, u.size, progress)?;
    if let Some(me) = std::env::var_os("APPIMAGE") {
        return replace_appimage(&file, Path::new(&me));
    }
    let r = crate::platform::install_package(&file);
    if !cfg!(windows) {
        clean(base); // the Windows installer is still using its file
    }
    r
}

/// Swaps the file in one step: at no time is there half an app or a second copy.
fn replace_appimage(new: &Path, me: &Path) -> Result<(), String> {
    let tmp = me.with_extension("new");
    fs::copy(new, &tmp).map_err(|e| format!("Can't write next to the app: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, me).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(new.parent().unwrap());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str) -> Value {
        json!({"tag_name": tag, "assets": [
            {"name": "a_amd64.deb", "url": "u", "size": 3, "digest": "sha256:AB"},
            {"name": "a-setup.exe", "url": "w", "size": 3},
        ]})
    }

    #[test]
    fn only_newer_versions() {
        assert_eq!(pick(&release("v0.1.0"), "0.1.0", ".deb").unwrap(), None);
        assert_eq!(pick(&release("v0.0.9"), "0.1.0", ".deb").unwrap(), None);
        let u = pick(&release("v0.10.0"), "0.9.5", ".deb").unwrap().unwrap();
        assert_eq!((u.version.as_str(), u.sha256.as_str()), ("0.10.0", "ab"));
        assert!(pick(&release("v2.0.0"), "0.1.0", "-setup.exe").is_err(), "no checksum");
        assert!(pick(&release("v2.0.0"), "0.1.0", ".rpm").is_err());
        assert_eq!(pick(&release("v.0.6.0"), "0.5.0", ".deb").unwrap().unwrap().version, "0.6.0");
        assert!(pick(&release("nightly"), "0.1.0", ".deb").is_err());
    }

    #[test]
    fn verifies_and_replaces_without_leftovers() {
        let d = std::env::temp_dir().join(format!("s10-update-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(dir(&d)).unwrap();
        let (new, me) = (dir(&d).join("n.AppImage"), d.join("app.AppImage"));
        fs::write(&me, "old").unwrap();
        assert!(save_verified(&b"evil"[..], &new, "00", 4, |_| ()).is_err());
        assert!(!new.exists());
        let sum = crate::config::hex(&Sha256::digest(b"new"));
        save_verified(&b"new"[..], &new, &sum, 3, |_| ()).unwrap();
        replace_appimage(&new, &me).unwrap();
        assert_eq!(fs::read(&me).unwrap(), b"new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "nothing is left behind");
        fs::remove_dir_all(d).unwrap();
    }
}
