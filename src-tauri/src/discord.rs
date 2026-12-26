//! Talks to the Discord app on this PC through its local connection (RPC).
//! Gives real mute/deafen state, which shortcuts alone can never do.

use serde_json::{json, Value};
use std::{
    io::{self, Read, Write},
    sync::{
        mpsc::{Receiver, RecvTimeoutError},
        Arc,
    },
    time::{Duration, Instant},
};

use crate::{hub::Hub, platform::Change};

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct State {
    pub connected: bool,
    pub user: String,
    pub error: String,
    pub mute: bool,
    pub deaf: bool,
    pub noise: bool,
    pub push_to_talk: bool,
    pub input: f32,
    pub output: f32,
}

#[derive(Debug)]
pub enum Cmd {
    Mute(Option<bool>),
    Deaf(Option<bool>),
    Noise,
    Mode,
    Volume { input: bool, change: Change },
    Voice(Option<String>),
    Text(String),
    /// Settings changed or the user clicked "Connect".
    Reconnect { authorize: bool },
}

const API: &str = "https://discord.com/api/oauth2/token";
/// Must be registered in the user's Discord application.
pub const REDIRECT: &str = "http://localhost";
const SCOPES: [&str; 3] = ["rpc", "rpc.voice.read", "rpc.voice.write"];
const MAX_FRAME: usize = 16 << 20;

// ---------------------------------------------------------------- transport

pub trait Pipe: Read + Write + Send {
    /// Bytes are waiting, or the other side is gone (then reading reports the error).
    fn ready(&mut self) -> io::Result<bool>;
}

#[cfg(unix)]
impl Pipe for std::os::unix::net::UnixStream {
    fn ready(&mut self) -> io::Result<bool> {
        use std::os::fd::AsRawFd;
        let mut p = libc::pollfd { fd: self.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        Ok(unsafe { libc::poll(&mut p, 1, 0) } > 0)
    }
}

#[cfg(windows)]
impl Pipe for std::fs::File {
    fn ready(&mut self) -> io::Result<bool> {
        use std::os::windows::io::AsRawHandle;
        let mut n = 0;
        unsafe {
            windows::Win32::System::Pipes::PeekNamedPipe(
                windows::Win32::Foundation::HANDLE(self.as_raw_handle()), None, 0, None, Some(&mut n), None,
            )
        }
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(n > 0)
    }
}

fn open_pipe() -> Option<Box<dyn Pipe>> {
    #[cfg(windows)]
    return (0..10).find_map(|i| {
        let f = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok()?;
        Some(Box::new(f) as Box<dyn Pipe>)
    });
    #[cfg(unix)]
    {
        let uid = unsafe { libc::getuid() };
        let run = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{uid}"));
        let mut dirs = vec![run.clone()];
        for sub in ["app/com.discordapp.Discord", "app/dev.vencord.Vesktop", "app/com.discordapp.DiscordCanary",
                    "snap.discord", ".flatpak/com.discordapp.Discord/xdg-run", ".flatpak/dev.vencord.Vesktop/xdg-run"] {
            dirs.push(format!("{run}/{sub}"));
        }
        dirs.push("/tmp".into());
        dirs.iter().flat_map(|d| (0..10).map(move |i| format!("{d}/discord-ipc-{i}"))).find_map(|p| {
            let s = std::os::unix::net::UnixStream::connect(p).ok()?;
            s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
            s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
            Some(Box::new(s) as Box<dyn Pipe>)
        })
    }
}

fn write_frame(p: &mut dyn Pipe, op: u32, v: &Value) -> io::Result<()> {
    let body = v.to_string();
    let mut b = Vec::with_capacity(body.len() + 8);
    b.extend_from_slice(&op.to_le_bytes());
    b.extend_from_slice(&(body.len() as u32).to_le_bytes());
    b.extend_from_slice(body.as_bytes());
    p.write_all(&b) // one write: Discord on Windows reads per message
}

fn read_frame(p: &mut dyn Pipe) -> io::Result<(u32, Value)> {
    let mut h = [0; 8];
    p.read_exact(&mut h)?;
    let op = u32::from_le_bytes(h[..4].try_into().unwrap());
    let len = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
    if len > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut b = vec![0; len];
    p.read_exact(&mut b)?;
    Ok((op, serde_json::from_slice(&b)?))
}

// ---------------------------------------------------------------- session

struct Session {
    pipe: Box<dyn Pipe>,
    nonce: u64,
}

impl Session {
    fn send(&mut self, cmd: &str, args: Value, evt: Option<&str>) -> io::Result<String> {
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        let mut v = json!({"cmd": cmd, "args": args, "nonce": nonce});
        if let Some(e) = evt {
            v["evt"] = e.into();
        }
        write_frame(&mut *self.pipe, 1, &v)?;
        Ok(nonce)
    }

    /// Next message, `None` when nothing is waiting.
    fn poll(&mut self) -> io::Result<Option<Value>> {
        while self.pipe.ready()? {
            match read_frame(&mut *self.pipe)? {
                (1, v) => return Ok(Some(v)),
                (2, v) => return Err(io::Error::other(v["message"].as_str().unwrap_or("Discord closed the connection").to_string())),
                (3, v) => write_frame(&mut *self.pipe, 4, &v)?,
                _ => {}
            }
        }
        Ok(None)
    }

    fn wait(&mut self, nonce: Option<&str>, limit: Duration) -> Result<Value, String> {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            match self.poll().map_err(|e| e.to_string())? {
                Some(v) if nonce.is_none() && v["evt"] == "READY" => return Ok(v),
                Some(v) if nonce.is_some_and(|n| v["nonce"] == n) => {
                    if v["evt"] == "ERROR" {
                        return Err(v["data"]["message"].as_str().unwrap_or("Discord refused").into());
                    }
                    return Ok(v);
                }
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(30)),
            }
        }
        Err("Discord did not answer".into())
    }

    fn call(&mut self, cmd: &str, args: Value, limit: u64) -> Result<Value, String> {
        let n = self.send(cmd, args, None).map_err(|e| e.to_string())?;
        self.wait(Some(&n), Duration::from_secs(limit))
    }
}

fn token(hub: &Hub, id: &str, form: &[(&str, &str)]) -> Result<String, String> {
    let secret = hub.secrets.lock().unwrap().discord_client_secret.clone();
    let mut all = vec![("client_id", id), ("client_secret", secret.as_str())];
    all.extend_from_slice(form);
    let v: Value = crate::web::agent(15)
        .post(API)
        .send_form(all)
        .map_err(|e| match e {
            ureq::Error::StatusCode(c) if c < 500 => {
                "Discord rejected the login. Check the client secret and the redirect address.".to_string()
            }
            e => e.to_string(),
        })?
        .body_mut()
        .read_json()
        .map_err(|e| e.to_string())?;
    let access = v["access_token"].as_str().ok_or("Discord sent no token")?.to_string();
    let mut s = hub.secrets.lock().unwrap();
    s.discord_access_token = access.clone();
    s.discord_refresh_token = v["refresh_token"].as_str().unwrap_or("").into();
    hub.store.save_secrets(&s).map_err(|e| e.to_string())?;
    Ok(access)
}

fn connect(hub: &Hub, id: &str, authorize: bool) -> Result<Session, String> {
    let pipe = open_pipe().ok_or("Discord is not running")?;
    let mut s = Session { pipe, nonce: 0 };
    write_frame(&mut *s.pipe, 0, &json!({"v": 1, "client_id": id})).map_err(|e| e.to_string())?;
    s.wait(None, Duration::from_secs(8))?;

    let (access, refresh) = {
        let k = hub.secrets.lock().unwrap();
        (k.discord_access_token.clone(), k.discord_refresh_token.clone())
    };
    let mut login = |t: &str| s.call("AUTHENTICATE", json!({"access_token": t}), 10);
    let mut result = if access.is_empty() { Err(String::new()) } else { login(&access) };
    if result.is_err() && !refresh.is_empty() {
        result = token(hub, id, &[("grant_type", "refresh_token"), ("refresh_token", &refresh)]).and_then(|t| login(&t));
    }
    if result.is_err() {
        if !authorize {
            return Err("Click Connect to allow access in Discord".into());
        }
        // Discord now shows a window; the user may need a while.
        let v = s.call("AUTHORIZE", json!({"client_id": id, "scopes": SCOPES}), 120)?;
        let code = v["data"]["code"].as_str().ok_or("Discord sent no code")?.to_string();
        let t = token(hub, id, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", REDIRECT)])?;
        result = s.call("AUTHENTICATE", json!({"access_token": t}), 10);
    }
    let me = result?;
    let user = &me["data"]["user"];
    let name = user["global_name"].as_str().or(user["username"].as_str()).unwrap_or("Discord").to_string();
    let voice = s.call("GET_VOICE_SETTINGS", json!({}), 10)?;
    s.send("SUBSCRIBE", json!({}), Some("VOICE_SETTINGS_UPDATE")).map_err(|e| e.to_string())?;
    hub.update(|st| {
        st.discord = State { connected: true, user: name, ..Default::default() };
        apply(&mut st.discord, &voice["data"]);
    });
    Ok(s)
}

fn apply(s: &mut State, d: &Value) {
    if let Some(v) = d["mute"].as_bool() { s.mute = v }
    if let Some(v) = d["deaf"].as_bool() { s.deaf = v }
    if let Some(v) = d["noise_suppression"].as_bool() { s.noise = v }
    if let Some(v) = d["mode"]["type"].as_str() { s.push_to_talk = v == "PUSH_TO_TALK" }
    if let Some(v) = d["input"]["volume"].as_f64() { s.input = v as f32 }
    if let Some(v) = d["output"]["volume"].as_f64() { s.output = v as f32 }
}

fn execute(s: &mut Session, now: &State, c: Cmd) -> io::Result<()> {
    let (cmd, args) = match c {
        Cmd::Mute(v) => ("SET_VOICE_SETTINGS", json!({"mute": v.unwrap_or(!now.mute)})),
        Cmd::Deaf(v) => ("SET_VOICE_SETTINGS", json!({"deaf": v.unwrap_or(!now.deaf)})),
        Cmd::Noise => ("SET_VOICE_SETTINGS", json!({"noise_suppression": !now.noise})),
        Cmd::Mode => {
            let t = if now.push_to_talk { "VOICE_ACTIVITY" } else { "PUSH_TO_TALK" };
            ("SET_VOICE_SETTINGS", json!({"mode": {"type": t}}))
        }
        Cmd::Volume { input, change } => {
            let (key, cur, max) = if input { ("input", now.input, 100.0) } else { ("output", now.output, 200.0) };
            let v = match change {
                Change::Add(d) => cur + d * 100.0,
                Change::Set(v) => v * 100.0,
                Change::Mute(_) => cur,
            };
            ("SET_VOICE_SETTINGS", json!({key: {"volume": v.clamp(0.0, max)}}))
        }
        Cmd::Voice(ch) => ("SELECT_VOICE_CHANNEL", json!({"channel_id": ch, "force": true})),
        Cmd::Text(ch) => ("SELECT_TEXT_CHANNEL", json!({"channel_id": ch})),
        Cmd::Reconnect { .. } => return Ok(()),
    };
    s.send(cmd, args, None).map(|_| ())
}

pub fn run(hub: Arc<Hub>, rx: Receiver<Cmd>) {
    let mut authorize = false;
    loop {
        let (enabled, id) = {
            let c = hub.cfg.read().unwrap();
            (c.settings.discord_enabled, c.settings.discord_client_id.trim().to_string())
        };
        let ready = enabled && !id.is_empty();
        let mut error = String::new();
        if ready {
            match connect(&hub, &id, std::mem::take(&mut authorize)) {
                Ok(mut s) => match serve(&hub, &mut s, &rx) {
                    Ok(Some(auth)) => {
                        authorize = auth;
                        hub.update(|st| st.discord = State::default());
                        continue;
                    }
                    Ok(None) => return,
                    Err(e) => error = e.to_string(),
                },
                Err(e) => error = e,
            }
        }
        hub.update(|st| st.discord = State { error, ..Default::default() });
        // Nothing to do without settings; otherwise look for Discord now and then.
        let wait = Duration::from_secs(if ready { 10 } else { 3600 });
        let end = Instant::now() + wait;
        loop {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(Cmd::Reconnect { authorize: a }) => {
                    authorize = a;
                    break;
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// `Ok(Some(authorize))` asks for a reconnect.
fn serve(hub: &Hub, s: &mut Session, rx: &Receiver<Cmd>) -> io::Result<Option<bool>> {
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Cmd::Reconnect { authorize }) => return Ok(Some(authorize)),
            Ok(c) => {
                let now = hub.status.lock().unwrap().discord.clone();
                execute(s, &now, c)?;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
        while let Some(v) = s.poll()? {
            if v["evt"] == "VOICE_SETTINGS_UPDATE" || v["cmd"] == "SET_VOICE_SETTINGS" && v["evt"] != "ERROR" {
                hub.update(|st| apply(&mut st.discord, &v["data"]));
            } else if v["evt"] == "ERROR" {
                hub.toast(&format!("Discord: {}", v["data"]["message"].as_str().unwrap_or("error")));
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[test]
    fn full_session_against_a_fake_discord() {
        let (a, mut b) = UnixStream::pair().unwrap();
        a.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let server = std::thread::spawn(move || {
            let (op, v) = read_frame(&mut b).unwrap();
            assert_eq!((op, &v["cmd"]), (1, &json!("SET_VOICE_SETTINGS")));
            assert_eq!(v["args"], json!({"mute": true}));
            write_frame(&mut b, 3, &json!({"ping": 1})).unwrap();
            write_frame(&mut b, 1, &json!({"cmd": "DISPATCH", "evt": "OTHER"})).unwrap();
            write_frame(&mut b, 1, &json!({"cmd": "SET_VOICE_SETTINGS", "nonce": v["nonce"], "data": {"mute": true, "input": {"volume": 40}}})).unwrap();
            assert_eq!(read_frame(&mut b).unwrap().0, 4, "answers pings");
            write_frame(&mut b, 2, &json!({"message": "bye"})).unwrap();
        });
        let mut s = Session { pipe: Box::new(a), nonce: 0 };
        let mut st = State::default();
        execute(&mut s, &st, Cmd::Mute(None)).unwrap();
        let v = s.wait(Some("1"), Duration::from_secs(3)).unwrap();
        apply(&mut st, &v["data"]);
        assert!(st.mute && st.input == 40.0);
        assert_eq!(s.wait(Some("9"), Duration::from_secs(3)).unwrap_err(), "bye");
        server.join().unwrap();
    }
}
