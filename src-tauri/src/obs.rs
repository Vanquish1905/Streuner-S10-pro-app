//! OBS Studio through its built-in WebSocket server (OBS 28 and newer).

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    net::{TcpStream, ToSocketAddrs},
    sync::{
        mpsc::{Receiver, RecvTimeoutError},
        Arc,
    },
    time::{Duration, Instant},
};
use tungstenite::{Error, Message, WebSocket};

use crate::hub::Hub;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct State {
    pub connected: bool,
    pub error: String,
    pub scene: String,
    pub scenes: Vec<String>,
    /// Audio inputs and whether they are muted.
    pub inputs: BTreeMap<String, bool>,
    pub streaming: bool,
    pub recording: bool,
    pub paused: bool,
    pub replay: bool,
    pub vcam: bool,
    pub studio: bool,
}

#[derive(Debug)]
pub enum Cmd {
    Request(&'static str, Value),
    ToggleSource { scene: String, source: String },
    ToggleStudio,
    Reconnect,
}

type Ws = WebSocket<TcpStream>;

fn send(ws: &mut Ws, op: u8, d: Value) -> Result<(), String> {
    ws.send(Message::text(json!({"op": op, "d": d}).to_string())).map_err(|e| e.to_string())
}

fn request(ws: &mut Ws, kind: &str, id: &str, data: Value) -> Result<(), String> {
    send(ws, 6, json!({"requestType": kind, "requestId": id, "requestData": data}))
}

/// `Ok(None)` when nothing arrived in time.
fn read(ws: &mut Ws) -> Result<Option<Value>, String> {
    match ws.read() {
        Ok(Message::Text(t)) => serde_json::from_str(&t).map(Some).map_err(|e| e.to_string()),
        Ok(Message::Close(c)) => Err(match c {
            Some(c) if u16::from(c.code) == 4009 => "Wrong OBS password".into(),
            _ => "OBS closed the connection".into(),
        }),
        Ok(_) => Ok(None),
        Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub fn auth(password: &str, salt: &str, challenge: &str) -> String {
    let h = |s: String| B64.encode(Sha256::digest(s.as_bytes()));
    h(h(format!("{password}{salt}")) + challenge)
}

pub fn connect(host: &str, port: u16, password: &str) -> Result<Ws, String> {
    let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("Unknown OBS address")?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|_| "OBS is not running, or its WebSocket server is off")?;
    tcp.set_read_timeout(Some(Duration::from_secs(5))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(5))).ok();
    tcp.set_nodelay(true).ok();
    let (mut ws, _) = tungstenite::client(format!("ws://{host}:{port}"), tcp).map_err(|e| e.to_string())?;
    let hello = read(&mut ws)?.ok_or("OBS did not answer")?;
    let mut id = json!({"rpcVersion": 1});
    let a = &hello["d"]["authentication"];
    if let (Some(s), Some(c)) = (a["salt"].as_str(), a["challenge"].as_str()) {
        id["authentication"] = auth(password, s, c).into();
    }
    send(&mut ws, 1, id)?;
    let ok = read(&mut ws)?.ok_or("OBS did not answer")?;
    if ok["op"] != 2 {
        return Err("OBS refused the connection".into());
    }
    ws.get_ref().set_read_timeout(Some(Duration::from_millis(100))).ok();
    Ok(ws)
}

/// Applies a response or event. Returns follow-up requests as (type, id, data).
fn apply(s: &mut State, m: &Value) -> Vec<(&'static str, String, Value)> {
    let d = &m["d"];
    let mut next = Vec::new();
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    if m["op"] == 5 {
        let e = &d["eventData"];
        let on = e["outputActive"].as_bool().unwrap_or(false);
        match d["eventType"].as_str().unwrap_or("") {
            "CurrentProgramSceneChanged" => s.scene = text(&e["sceneName"]),
            "SceneListChanged" => next.push(("GetSceneList", String::new(), json!({}))),
            "StreamStateChanged" => s.streaming = on,
            "RecordStateChanged" => {
                // "Paused" reports the output as inactive although it still records.
                s.paused = e["outputState"] == "OBS_WEBSOCKET_OUTPUT_PAUSED";
                s.recording = on || s.paused;
            }
            "ReplayBufferStateChanged" => s.replay = on,
            "VirtualcamStateChanged" => s.vcam = on,
            "StudioModeStateChanged" => s.studio = e["studioModeEnabled"].as_bool().unwrap_or(false),
            "InputMuteStateChanged" => {
                s.inputs.insert(text(&e["inputName"]), e["inputMuted"].as_bool().unwrap_or(false));
            }
            "InputCreated" | "InputRemoved" | "InputNameChanged" => {
                s.inputs.clear();
                next.push(("GetInputList", String::new(), json!({})));
            }
            _ => {}
        }
    } else if m["op"] == 7 && d["requestStatus"]["result"] == true {
        let r = &d["responseData"];
        let on = r["outputActive"].as_bool().unwrap_or(false);
        let id = d["requestId"].as_str().unwrap_or("");
        match d["requestType"].as_str().unwrap_or("") {
            "GetSceneList" => {
                s.scene = text(&r["currentProgramSceneName"]);
                // OBS lists scenes bottom to top.
                s.scenes = r["scenes"].as_array().into_iter().flatten().rev().map(|x| text(&x["sceneName"])).collect();
            }
            "GetStreamStatus" => s.streaming = on,
            "GetRecordStatus" => {
                s.recording = on;
                s.paused = r["outputPaused"].as_bool().unwrap_or(false);
            }
            "GetReplayBufferStatus" => s.replay = on,
            "GetVirtualCamStatus" => s.vcam = on,
            "GetStudioModeEnabled" => s.studio = r["studioModeEnabled"].as_bool().unwrap_or(false),
            "GetInputList" => {
                for i in r["inputs"].as_array().into_iter().flatten() {
                    let n = text(&i["inputName"]);
                    next.push(("GetInputMute", n.clone(), json!({"inputName": n})));
                }
            }
            "GetInputMute" => {
                s.inputs.insert(id.into(), r["inputMuted"].as_bool().unwrap_or(false));
            }
            "GetSceneItemId" => {
                let a = json!({"sceneName": id, "sceneItemId": r["sceneItemId"]});
                next.push(("GetSceneItemEnabled", a.to_string(), a));
            }
            "GetSceneItemEnabled" => {
                if let Ok(mut a) = serde_json::from_str::<Value>(id) {
                    a["sceneItemEnabled"] = json!(!r["sceneItemEnabled"].as_bool().unwrap_or(false));
                    next.push(("SetSceneItemEnabled", String::new(), a));
                }
            }
            _ => {}
        }
    }
    next
}

fn serve(hub: &Hub, ws: &mut Ws, rx: &Receiver<Cmd>) -> Result<bool, String> {
    for r in ["GetSceneList", "GetStreamStatus", "GetRecordStatus", "GetReplayBufferStatus", "GetVirtualCamStatus",
              "GetStudioModeEnabled", "GetInputList"] {
        request(ws, r, "", json!({}))?;
    }
    loop {
        loop {
            match rx.try_recv() {
                Ok(Cmd::Reconnect) => return Ok(true),
                Ok(Cmd::Request(t, d)) => request(ws, t, "user", d)?,
                Ok(Cmd::ToggleStudio) => {
                    let on = hub.status.lock().unwrap().obs.studio;
                    request(ws, "SetStudioModeEnabled", "user", json!({"studioModeEnabled": !on}))?;
                }
                Ok(Cmd::ToggleSource { scene, source }) => {
                    let scene = if scene.is_empty() { hub.status.lock().unwrap().obs.scene.clone() } else { scene };
                    request(ws, "GetSceneItemId", &scene, json!({"sceneName": scene, "sourceName": source}))?;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => return Ok(false),
            }
        }
        // Waits up to 100 ms, so key presses are sent quickly without a busy loop.
        while let Some(m) = read(ws)? {
            if m["op"] == 7 && m["d"]["requestStatus"]["result"] == false && m["d"]["requestId"] != "" {
                hub.toast(&format!("OBS: {}", m["d"]["requestStatus"]["comment"].as_str().unwrap_or("request failed")));
            }
            let mut next = vec![];
            hub.update(|st| next = apply(&mut st.obs, &m));
            for (t, id, d) in next {
                request(ws, t, &id, d)?;
            }
        }
    }
}

pub fn run(hub: Arc<Hub>, rx: Receiver<Cmd>) {
    loop {
        let (enabled, host, port) = {
            let c = hub.cfg.read().unwrap();
            (c.settings.obs_enabled, c.settings.obs_host.clone(), c.settings.obs_port)
        };
        let mut error = String::new();
        if enabled {
            let pw = hub.secrets.lock().unwrap().obs_password.clone();
            let r = connect(&host, port, &pw).and_then(|mut ws| {
                hub.update(|s| s.obs = State { connected: true, ..Default::default() });
                serve(&hub, &mut ws, &rx)
            });
            match r {
                Ok(true) => continue,
                Ok(false) => return,
                Err(e) => error = e,
            }
        }
        hub.update(|s| s.obs = State { error, ..Default::default() });
        let end = Instant::now() + Duration::from_secs(if enabled { 8 } else { 3600 });
        loop {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(Cmd::Reconnect) | Err(RecvTimeoutError::Timeout) => break,
                Ok(_) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_matches_the_specification() {
        // Example from the obs-websocket documentation.
        assert_eq!(
            auth("supersecretpassword", "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=", "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY="),
            "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4="
        );
    }

    #[test]
    fn follows_events() {
        let mut s = State::default();
        let ev = |t: &str, d: Value| json!({"op": 5, "d": {"eventType": t, "eventData": d}});
        apply(&mut s, &ev("RecordStateChanged", json!({"outputActive": true, "outputState": "OBS_WEBSOCKET_OUTPUT_STARTED"})));
        assert!(s.recording && !s.paused);
        apply(&mut s, &ev("RecordStateChanged", json!({"outputActive": false, "outputState": "OBS_WEBSOCKET_OUTPUT_PAUSED"})));
        assert!(s.recording && s.paused);
        apply(&mut s, &ev("RecordStateChanged", json!({"outputActive": false, "outputState": "OBS_WEBSOCKET_OUTPUT_STOPPED"})));
        assert!(!s.recording && !s.paused);
        apply(&mut s, &ev("InputMuteStateChanged", json!({"inputName": "Mic", "inputMuted": true})));
        assert_eq!(s.inputs["Mic"], true);
    }

    #[test]
    fn talks_to_a_fake_obs() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut ws = tungstenite::accept(l.accept().unwrap().0).unwrap();
            ws.send(Message::text(json!({"op": 0, "d": {"authentication": {"salt": "s", "challenge": "c"}}}).to_string())).unwrap();
            let id: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(id["d"]["authentication"], auth("pw", "s", "c"));
            ws.send(Message::text(json!({"op": 2, "d": {}}).to_string())).unwrap();
            let r: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            ws.send(Message::text(json!({"op": 7, "d": {"requestType": r["d"]["requestType"], "requestId": "", "requestStatus": {"result": true},
                "responseData": {"currentProgramSceneName": "Game", "scenes": [{"sceneName": "Chat"}, {"sceneName": "Game"}]}}}).to_string())).unwrap();
        });
        let mut ws = connect("127.0.0.1", port, "pw").unwrap();
        request(&mut ws, "GetSceneList", "", json!({})).unwrap();
        let m = (0..50).find_map(|_| read(&mut ws).unwrap()).unwrap();
        let mut s = State::default();
        apply(&mut s, &m);
        assert_eq!((s.scene.as_str(), s.scenes), ("Game", vec!["Game".to_string(), "Chat".into()]));
        server.join().unwrap();
    }
}
