//! Soundboard. The audio device is only open while something plays.

use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink};
use std::{
    fs::File,
    io::BufReader,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::Duration,
};

#[derive(Debug)]
pub enum Cmd {
    Play { path: String, volume: f32, again: String },
    Stop,
}

pub fn run(rx: Receiver<Cmd>, fail: impl Fn(String)) {
    let mut out: Option<(OutputStream, OutputStreamHandle)> = None;
    let mut playing: Vec<(String, Sink)> = Vec::new();
    loop {
        let cmd = if out.is_some() {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(_) => return,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            }
        };
        playing.retain(|p| !p.1.empty());
        match cmd {
            Some(Cmd::Stop) => playing.clear(),
            Some(Cmd::Play { path, volume, again }) => {
                let was = playing.iter().any(|p| p.0 == path);
                if again != "overlap" {
                    playing.retain(|p| p.0 != path);
                }
                if was && again == "stop" {
                    continue;
                }
                if out.is_none() {
                    out = OutputStream::try_default().ok();
                }
                let r = (|| {
                    let h = &out.as_ref().ok_or("No speakers found")?.1;
                    let sink = Sink::try_new(h).map_err(|e| e.to_string())?;
                    let file = File::open(&path).map_err(|_| format!("Sound file not found: {path}"))?;
                    sink.set_volume(volume);
                    sink.append(Decoder::new(BufReader::new(file)).map_err(|e| e.to_string())?);
                    Ok::<_, String>(sink)
                })();
                match r {
                    Ok(s) => playing.push((path, s)),
                    Err(e) => fail(e),
                }
            }
            None => {}
        }
        if playing.is_empty() {
            out = None;
        }
    }
}
