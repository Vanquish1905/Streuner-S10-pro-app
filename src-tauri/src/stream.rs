//! Videos straight from websites behind the keys. yt-dlp finds the video of a page, FFmpeg turns it into pictures.
//! Nothing is stored. Only one stream runs at a time, and only while it can be seen.

use std::{
    io::BufReader,
    process::{Child, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{
    film,
    hub::{Msg, Shared},
    platform::Res,
    tools,
};

/// Backgrounds from websites are kept as this and the address.
pub const PREFIX: &str = "url:";

pub fn is_stream(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// Whether the address is a video itself and not a page with one.
pub fn direct(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or("").to_lowercase();
    ["mp4", "m4v", "webm", "mkv", "mov", "m3u8", "mpd", "ts", "mp3", "m4a", "ogg", "oga", "opus", "wav", "flac", "aac"].iter().any(|e| path.ends_with(&format!(".{e}")))
}

#[derive(Default)]
struct Info {
    /// Counts the pictures; 0 = none yet.
    seq: u64,
    at: Duration,
    length: Option<Duration>,
    paused: bool,
    seek: Option<Duration>,
    stop: bool,
    child: Option<Child>,
}

impl Info {
    fn end_child(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

type Common = Arc<Mutex<Info>>;

struct Run {
    url: String,
    fps: u32,
    info: Common,
}

impl Drop for Run {
    fn drop(&mut self) {
        let mut i = self.info.lock().unwrap();
        i.stop = true;
        i.end_child();
    }
}

/// The stream that is running, if any.
#[derive(Default)]
pub struct Player {
    run: Option<Run>,
    unseen: Option<Instant>,
}

impl Player {
    /// Called for every drawing with the stream that can be seen.
    pub fn want(&mut self, hub: &Shared, name: Option<&str>, paused: bool) {
        let Some(url) = name.and_then(|n| n.strip_prefix(PREFIX)) else {
            // Going to another page for a moment shouldn't load it again.
            if self.run.is_some() && self.unseen.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(5) {
                self.run = None;
                hub.renderer.show_live(None);
            }
            return;
        };
        self.unseen = None;
        if self.run.as_ref().is_none_or(|r| r.url != url) {
            let fps = hub.cfg.read().unwrap().settings.video_fps;
            self.start(hub, url, fps, Duration::ZERO);
        }
        self.run.as_ref().unwrap().info.lock().unwrap().paused = paused;
    }

    fn start(&mut self, hub: &Shared, url: &str, fps: u32, at: Duration) {
        self.run = None;
        hub.renderer.show_live(None);
        let info = Common::default();
        self.run = Some(Run { url: url.into(), fps, info: info.clone() });
        let (hub, url) = (hub.clone(), url.to_string());
        std::thread::spawn(move || work(&hub, &url, fps.clamp(1, film::RATE), at, &info));
    }

    /// Once a second: another FPS setting needs a new start.
    pub fn check_fps(&mut self, hub: &Shared, fps: u32) {
        if let Some((url, at)) = self.run.as_ref().filter(|r| r.fps != fps).map(|r| (r.url.clone(), r.info.lock().unwrap().at)) {
            self.start(hub, &url, fps, at);
        }
    }

    fn info(&self, name: &str) -> Option<std::sync::MutexGuard<'_, Info>> {
        let r = self.run.as_ref().filter(|r| name.strip_prefix(PREFIX) == Some(&r.url))?;
        Some(r.info.lock().unwrap())
    }

    /// The number of the newest picture.
    pub fn picture(&self, name: &str) -> Option<u64> {
        self.info(name).map(|i| i.seq).filter(|s| *s > 0)
    }

    pub fn seq(&self) -> u64 {
        self.run.as_ref().map_or(0, |r| r.info.lock().unwrap().seq)
    }

    /// Where it is and how long it is. Live streams have no length.
    pub fn position(&self, name: &str) -> Option<(Duration, Option<Duration>)> {
        self.info(name).map(|i| (i.seek.unwrap_or(i.at), i.length))
    }

    pub fn seek(&self, name: &str, to: Duration) {
        if let Some(mut i) = self.info(name).filter(|i| i.length.is_some()) {
            i.seek = Some(to);
            i.end_child();
        }
    }
}

pub struct Media {
    pub url: String,
    pub headers: String,
    pub length: Option<Duration>,
    pub title: String,
    since: Instant,
}

/// The video of a page, or only its `sound`.
pub fn find(url: &str, sound: bool) -> Res<Media> {
    if direct(url) {
        return Ok(Media { url: url.into(), headers: String::new(), length: length(url, "")?, title: String::new(), since: Instant::now() });
    }
    // Only what FFmpeg can open by itself, and not bigger than the deck needs.
    let (kind, order) = match sound {
        true => ("ba[protocol^=http][protocol!*=dash]/b[protocol^=http][protocol!*=dash]/ba[protocol^=m3u8]/b[protocol^=m3u8]/ba/b", "+res:360"),
        false => ("bv*[protocol^=http][protocol!*=dash]/b[protocol^=http][protocol!*=dash]/bv*[protocol^=m3u8]/b[protocol^=m3u8]/bv*/b", "res:480,vcodec:h264"),
    };
    let o = tools::command("yt-dlp")
        .args(["--ignore-config", "--no-warnings", "--no-playlist", "-I", "1", "--socket-timeout", "15", "--no-cache-dir"])
        .args(["-f", kind, "-S", order, "--print", "%(.{title,url,http_headers,cookies,duration,is_live})j", "--", url])
        .stdin(Stdio::null()).output().map_err(|_| "yt-dlp is missing. Choose the link again to download it.")?;
    let line = String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
    let Some(video) = v["url"].as_str().filter(|u| u.starts_with("http")) else {
        return Err(reason(&String::from_utf8_lossy(&o.stderr)));
    };
    let headers = headers(&v);
    let length = match v["duration"].as_f64().filter(|d| *d > 0.0) {
        _ if v["is_live"] == true => None,
        Some(d) => Some(Duration::from_secs_f64(d)),
        None => length(video, &headers)?,
    };
    Ok(Media { url: video.into(), headers, length, title: v["title"].as_str().unwrap_or("").trim_end_matches(" (1)").into(), since: Instant::now() })
}

/// How long a video is, if it has an end.
fn length(url: &str, headers: &str) -> Res<Option<Duration>> {
    let o = input(url, headers).stdin(Stdio::null()).stdout(Stdio::null()).output();
    let o = o.map_err(|_| "FFmpeg is missing. Choose the link again to download it.")?;
    Ok(film::seconds(&String::from_utf8_lossy(&o.stderr)).filter(|s| *s > 0).map(|s| Duration::from_secs(s as u64)))
}

/// What went wrong, in words the user can do something with.
fn reason(err: &str) -> String {
    let low = err.to_lowercase();
    let why = err.lines().find_map(|l| l.strip_prefix("ERROR: ")).unwrap_or("no video was found");
    if low.contains("drm") {
        "This website protects its videos against other players (DRM), so they can't be shown".into()
    } else if low.contains("unsupported url") || low.contains("no video") {
        "No video was found on this page".into()
    } else if low.contains("sign in") || low.contains("log in") || low.contains("login") {
        "This website only shows this video after signing in".into()
    } else {
        // "[site] id: reason; please report ..."
        let short = why.split("; please report").next().unwrap_or(why).split(". ").next().unwrap_or(why);
        format!("This video can't be played: {}", short.chars().take(140).collect::<String>())
    }
}

/// What the website wants to see before it hands out the video.
fn headers(v: &serde_json::Value) -> String {
    let clean = |s: &str| s.replace(['\r', '\n'], "");
    let mut out = String::new();
    for (k, x) in v["http_headers"].as_object().into_iter().flatten() {
        out += &format!("{}: {}\r\n", clean(k), clean(x.as_str().unwrap_or("")));
    }
    // "name=value; Domain=x; Path=/; Secure; other=..." - only the cookies themselves belong in a request.
    let about = ["domain", "path", "expires", "max-age", "version", "samesite"];
    let cookies: Vec<&str> = v["cookies"].as_str().unwrap_or("").split("; ")
        .filter(|c| c.split_once('=').is_some_and(|(k, _)| !about.contains(&k.to_lowercase().as_str()))).collect();
    if !cookies.is_empty() {
        out += &format!("Cookie: {}\r\n", clean(&cookies.join("; ")));
    }
    out
}

pub fn input(url: &str, headers: &str) -> std::process::Command {
    let mut c = tools::command("ffmpeg");
    // A list of parts from a website must not be able to open files on this PC.
    c.args(["-nostdin", "-protocol_whitelist", "http,https,tls,tcp,crypto,data,httpproxy", "-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "5"]);
    if !headers.is_empty() {
        c.args(["-headers", headers]);
    }
    c.arg("-i").arg(url);
    c
}

/// One picture of a video that isn't playing.
pub fn snapshot(url: &str) -> Res<image::RgbaImage> {
    let m = find(url, false)?;
    let given: Vec<_> = input(&m.url, &m.headers).get_args().map(|a| a.to_os_string()).collect();
    let (before, i) = given.split_at(given.len() - 2);
    let at = m.length.map_or(0.0, |l| (l.as_secs_f64() / 4.0).min(10.0)); // the start is often black
    let o = tools::command("ffmpeg").args(["-v", "error"]).args(before).arg("-ss").arg(format!("{at:.3}")).args(i)
        .args(["-map", "0:v:0", "-vf"]).arg(film::filter(1)).args(["-frames:v", "1", "-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-q:v", "4", "-f", "image2pipe", "-"])
        .stdin(Stdio::null()).output().map_err(|_| "FFmpeg is missing. Choose the link again to download it.")?;
    film::decode(&o.stdout).ok_or("This video can't be played right now".into())
}

fn work(hub: &Shared, url: &str, fps: u32, mut from: Duration, info: &Common) {
    let mut media: Option<Media> = None;
    let mut fails = 0u32;
    let tell = |what: &str| hub.event("stream", serde_json::json!({"url": url, "text": what}));
    // Waits, and says whether to go on.
    let rest = |secs: u64| {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if info.lock().unwrap().stop {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        !info.lock().unwrap().stop
    };
    loop {
        // Addresses of videos stop working after a while.
        if media.as_ref().is_none_or(|m| m.since.elapsed() > Duration::from_secs(3 * 3600)) {
            tell("Loading the video…");
            let r = find(url, false).or_else(|e| if !direct(url) && tools::renew() { find(url, false) } else { Err(e) });
            if info.lock().unwrap().stop {
                return;
            }
            match r {
                Ok(m) => {
                    info.lock().unwrap().length = m.length;
                    media = Some(m);
                }
                Err(e) => {
                    tell(&e);
                    if fails == 0 {
                        hub.toast(&e);
                    }
                    fails += 1;
                    if !rest(30 * fails.min(10) as u64) {
                        return;
                    }
                    continue;
                }
            }
        }
        let m = media.as_ref().unwrap();
        if let Some(s) = info.lock().unwrap().seek.take() {
            from = s;
        }
        if m.length.is_some_and(|l| from + Duration::from_secs(1) > l) {
            from = Duration::ZERO;
        }
        match play(hub, url, m, fps, from, info) {
            End::Stop => return,
            End::Seek => {}
            End::Idle(at) => {
                while { let i = info.lock().unwrap(); i.paused && i.seek.is_none() && !i.stop } {
                    std::thread::sleep(Duration::from_millis(100));
                }
                from = if m.length.is_some() { at } else { Duration::ZERO };
            }
            End::Over(0) => {
                fails += 1;
                media = None;
                if fails == 2 {
                    tell("This video can't be played");
                    hub.toast("The video from this website can't be played right now");
                }
                if !rest(if fails == 1 { 1 } else { 30 * fails.min(10) as u64 }) {
                    return;
                }
            }
            End::Over(n) => {
                let at = from + Duration::from_secs(n) / fps;
                fails = 0;
                // Close to the end it starts over, otherwise the connection broke.
                let done = m.length.is_none_or(|l| at + Duration::from_secs(5) > l);
                from = if done { Duration::ZERO } else { at };
                if !done || m.length.is_none() {
                    media = None;
                    if !rest(2) {
                        return;
                    }
                }
            }
        }
        if info.lock().unwrap().stop {
            return;
        }
    }
}

enum End {
    Stop,
    Seek,
    /// Paused for so long that keeping the connection makes no sense.
    Idle(Duration),
    /// After so many pictures.
    Over(u64),
}

fn play(hub: &Shared, url: &str, m: &Media, fps: u32, from: Duration, info: &Common) -> End {
    let mut c = tools::command("ffmpeg");
    // `-ss` has to come before the input to jump instead of reading everything up to there.
    let given: Vec<_> = input(&m.url, &m.headers).get_args().map(|a| a.to_os_string()).collect();
    let (before, i) = given.split_at(given.len() - 2);
    c.args(["-v", "error"]).args(before);
    if !from.is_zero() {
        c.arg("-ss").arg(format!("{:.3}", from.as_secs_f64()));
    }
    c.args(i).args(["-map", "0:v:0", "-vf"])
        .arg(film::filter(fps))
        .args(["-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-q:v", "4", "-f", "image2pipe", "-"])
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let out = {
        let mut i = info.lock().unwrap();
        if i.stop {
            return End::Stop;
        }
        let Ok(mut child) = c.spawn() else { return End::Over(0) };
        let out = child.stdout.take().unwrap();
        i.child = Some(child);
        out
    };
    let step = Duration::from_secs(1) / fps;
    let (mut n, mut due, mut idle) = (0u64, Instant::now(), false);
    let _ = film::split(BufReader::with_capacity(1 << 17, out), |jpeg| {
        let mut held: Option<Instant> = None;
        loop {
            let i = info.lock().unwrap();
            if i.stop || i.seek.is_some() {
                return Ok(false);
            }
            let paused = i.paused && n > 0; // the first picture is also shown while paused
            drop(i);
            let now = Instant::now();
            if paused {
                if held.get_or_insert(now).elapsed() > Duration::from_secs(60) {
                    idle = true;
                    return Ok(false);
                }
                due = now;
                std::thread::sleep(Duration::from_millis(30));
            } else if n > 0 && now < due {
                std::thread::sleep((due - now).min(Duration::from_millis(50)));
            } else {
                break;
            }
        }
        let now = Instant::now();
        // After a gap it goes on from here instead of rushing.
        due = if n == 0 || now > due + Duration::from_millis(500) { now + step } else { due + step };
        if let Some(img) = film::decode(&jpeg) {
            hub.renderer.show_live(Some((url.into(), Arc::new(img))));
            let mut i = info.lock().unwrap();
            i.seq += 1;
            i.at = from + step * n as u32;
        }
        n += 1;
        if n == 1 {
            hub.event("stream", serde_json::json!({"text": ""}));
            hub.send(Msg::Jump);
        }
        Ok(true)
    });
    let mut i = info.lock().unwrap();
    i.end_child();
    match () {
        _ if i.stop => End::Stop,
        _ if i.seek.is_some() => End::Seek,
        _ if idle => End::Idle(i.at),
        _ => End::Over(n),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn knows_videos_and_pages() {
        assert!(direct("https://a.b/c/Movie.MP4?x=1") && direct("https://a.b/live.m3u8"));
        assert!(!direct("https://a.b/watch?v=x.mp4") && !direct("https://youtube.com/watch?v=abc"));
        assert!(is_stream("url:https://a.b") && !is_stream("file:abc.film"));
    }

    #[test]
    fn headers_can_not_be_smuggled_in() {
        let v = serde_json::json!({"http_headers": {"Referer": "https://a.b\r\nEvil: 1"}, "cookies": "sid=abc; Domain=.a.b; Path=/; Secure; Expires=1; t=2; Domain=.a.b"});
        assert_eq!(headers(&v), "Referer: https://a.bEvil: 1\r\nCookie: sid=abc; t=2\r\n");
        assert_eq!(headers(&serde_json::json!({})), "");
    }

    #[test]
    fn says_what_is_wrong() {
        assert!(reason("ERROR: [X] The requested site is known to use DRM protection.").contains("DRM"));
        assert!(reason("ERROR: Unsupported URL: https://x").contains("No video was found"));
        assert_eq!(reason("ERROR: [Y] 1: Gone; please report this"), "This video can't be played: [Y] 1: Gone");
        assert!(reason("").contains("no video"));
    }
}
