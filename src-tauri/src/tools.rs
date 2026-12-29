//! Helper programs for videos: FFmpeg reads them, yt-dlp finds them on websites, Deno lets yt-dlp read YouTube.
//! Used from the system if installed, otherwise downloaded once the user agrees.

use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::Duration,
};

use crate::platform::{self as os, Res};

static DIR: OnceLock<PathBuf> = OnceLock::new();
const YT: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";

pub struct Tool {
    pub name: &'static str,
    /// About how much there is to download.
    pub mb: u32,
}

pub const FFMPEG: Tool = Tool { name: "ffmpeg", mb: if cfg!(windows) { 37 } else { 64 } };
const FINDER: Tool = Tool { name: "yt-dlp", mb: if cfg!(windows) { 18 } else { 40 } };
const DENO: Tool = Tool { name: "deno", mb: 41 };

pub fn init(base: &Path) {
    let _ = DIR.set(base.join("tools"));
}

fn own(name: &str) -> Option<PathBuf> {
    Some(DIR.get()?.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
}

/// Runs one of these programs, our own copy first.
pub fn command(name: &str) -> Command {
    let mut c = match own(name).filter(|p| p.exists()) {
        Some(p) => os::tool(&p.to_string_lossy()),
        None => os::tool(name),
    };
    if let Some(d) = DIR.get() {
        // They look for each other there.
        let old = std::env::var_os("PATH").unwrap_or_default();
        if let Ok(p) = std::env::join_paths(std::iter::once(d.clone()).chain(std::env::split_paths(&old))) {
            c.env("PATH", p);
        }
    }
    c
}

pub fn has(name: &str) -> bool {
    let ask = if name == "ffmpeg" { "-version" } else { "--version" };
    own(name).is_some_and(|p| p.exists())
        || command(name).arg(ask).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// What is still needed to play this address.
pub fn missing(url: &str) -> Vec<Tool> {
    let mut v = vec![FFMPEG];
    if !crate::stream::direct(url) {
        v.push(FINDER);
        let h = crate::web::host(url);
        if ["youtube.com", "youtu.be", "youtube-nocookie.com"].iter().any(|y| h == *y || h.ends_with(&format!(".{y}"))) {
            v.push(DENO);
        }
    }
    v.retain(|t| !has(t.name));
    v
}

/// Downloads these programs. `progress` gets the finished MB and all of them.
pub fn install(tools: &[Tool], progress: impl Fn(u32, u32)) -> Res {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    let all = tools.iter().map(|t| t.mb).sum();
    let mut before = 0;
    for t in tools {
        fetch(t.name, |mb| progress(before + mb.min(t.mb), all)).map_err(|e| format!("{} could not be downloaded: {e}", t.name))?;
        before += t.mb;
    }
    Ok(())
}

/// Gets the newest yt-dlp if ours is a few days old, because websites change all the time.
pub fn renew() -> bool {
    let old = own(FINDER.name).and_then(|p| p.metadata().ok()?.modified().ok()?.elapsed().ok());
    old.is_some_and(|t| t > Duration::from_secs(2 * 86400)) && install(&[FINDER], |_, _| ()).is_ok()
}

fn fetch(name: &str, progress: impl Fn(u32)) -> Res {
    let to = own(name).ok_or("no folder")?;
    let dir = to.parent().unwrap();
    fs::create_dir_all(dir).map_err(text)?;
    let part = dir.join(format!("{name}.part"));
    let r = (|| {
        if name == FINDER.name {
            let file = match (cfg!(windows), cfg!(target_arch = "aarch64")) {
                (true, _) => "yt-dlp.exe",
                (_, true) => "yt-dlp_linux_aarch64",
                _ => "yt-dlp_linux",
            };
            let sums = get(&format!("{YT}/SHA2-256SUMS"), 30)?.with_config().limit(1 << 20).read_to_string().map_err(text)?;
            download(&format!("{YT}/{file}"), sum_of(&sums, file).ok_or("no checksum")?, &part, progress)?;
        } else {
            let (package, inside) = if name == "ffmpeg" { ("imageio-ffmpeg", "/ffmpeg-") } else { (name, "/deno") };
            let v: serde_json::Value = get(&format!("https://pypi.org/pypi/{package}/json"), 30)?.read_json().map_err(text)?;
            let (url, sum) = wheel(&v).ok_or("not available for this system")?;
            let zip = dir.join(format!("{name}.zip.part"));
            let r = download(&url, &sum, &zip, progress).and_then(|_| unpack(&zip, inside, &part));
            let _ = fs::remove_file(&zip);
            r?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&part, fs::Permissions::from_mode(0o755)).map_err(text)?;
        }
        fs::rename(&part, &to).map_err(text)
    })();
    let _ = fs::remove_file(&part);
    r
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn get(url: &str, secs: u64) -> Res<ureq::Body> {
    crate::web::agent(secs).get(url).call().map(|r| r.into_body()).map_err(text)
}

fn sum_of<'a>(sums: &'a str, file: &str) -> Option<&'a str> {
    sums.lines().filter_map(|l| l.split_once(char::is_whitespace)).find(|l| l.1.trim().trim_start_matches('*') == file).map(|l| l.0)
}

/// Address and checksum of the package for this system.
fn wheel(v: &serde_json::Value) -> Option<(String, String)> {
    let arm = cfg!(target_arch = "aarch64");
    let end = match (cfg!(windows), arm) {
        (true, false) => "win_amd64.whl",
        (true, true) => "win_arm64.whl",
        (_, true) => "aarch64.whl",
        _ => "x86_64.whl",
    };
    let f = v["urls"].as_array()?.iter().find(|f| {
        f["filename"].as_str().is_some_and(|n| n.ends_with(end) && !n.contains("macosx") && !n.contains("musllinux"))
    })?;
    Some((f["url"].as_str()?.into(), f["digests"]["sha256"].as_str()?.into()))
}

fn download(url: &str, sha256: &str, to: &Path, progress: impl Fn(u32)) -> Res {
    let mut from = get(url, 1800)?.into_reader();
    let mut f = fs::File::create(to).map_err(text)?;
    let (mut hash, mut buf, mut done) = (Sha256::new(), vec![0; 1 << 16], 0u64);
    loop {
        let n = from.read(&mut buf).map_err(text)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        f.write_all(&buf[..n]).map_err(text)?;
        if (done + n as u64) >> 20 != done >> 20 {
            progress(((done + n as u64) >> 20) as u32);
        }
        done += n as u64;
    }
    f.sync_all().map_err(text)?;
    if crate::config::hex(&hash.finalize()) != sha256.to_lowercase() {
        return Err("the file was damaged on the way".into());
    }
    Ok(())
}

/// Takes the one program out of a package.
fn unpack(zip: &Path, inside: &str, to: &Path) -> Res {
    let mut z = zip::ZipArchive::new(fs::File::open(zip).map_err(text)?).map_err(text)?;
    let i = (0..z.len()).find(|i| {
        z.by_index_raw(*i).is_ok_and(|f| f.name().contains(inside) && f.size() > 1 << 20)
    }).ok_or("the program is not in the package")?;
    std::io::copy(&mut z.by_index(i).map_err(text)?, &mut fs::File::create(to).map_err(text)?).map_err(text)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_right_files() {
        assert_eq!(sum_of("aa  yt-dlp\nbb  yt-dlp.exe\ncc *yt-dlp_linux\n", "yt-dlp.exe"), Some("bb"));
        assert_eq!(sum_of("aa  yt-dlp\ncc *yt-dlp_linux", "yt-dlp_linux"), Some("cc"));
        let f = |n: &str| serde_json::json!({"filename": n, "url": n, "digests": {"sha256": "x"}});
        let v = serde_json::json!({"urls": [f("a-macosx_x86_64.whl"), f("a-manylinux_x86_64.whl"), f("a-win_amd64.whl"), f("a-manylinux_aarch64.whl"), f("a-win_arm64.whl")]});
        let (url, _) = wheel(&v).unwrap();
        assert!(url.contains(if cfg!(windows) { "win_" } else { "manylinux" }), "{url}");
    }

    #[test]
    #[ignore = "downloads 150 MB"]
    fn real_download() {
        init(&std::env::temp_dir().join("s10-tools-test"));
        let t = std::time::Instant::now();
        install(&[FFMPEG, FINDER, DENO], |_, _| ()).unwrap();
        for n in ["ffmpeg", "yt-dlp", "deno"] {
            let o = command(n).arg(if n == "ffmpeg" { "-version" } else { "--version" }).output().unwrap();
            eprintln!("{n}: {} {:?}", String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("?"), t.elapsed());
            assert!(o.status.success());
        }
        assert_eq!(fs::read_dir(DIR.get().unwrap()).unwrap().count(), 3, "nothing is left over");
    }
}
