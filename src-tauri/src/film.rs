//! Videos behind the keys. They are cut into ready 800x480 pictures once, so playing them costs very little and
//! needs no video decoder: every JPEG in a row, then an index (when it ends in ms, where it ends in the file),
//! the number of pictures and `MAGIC`.

use image::{codecs::jpeg::JpegEncoder, DynamicImage, RgbaImage};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

use crate::{
    config::Store,
    platform::{self as os, Res},
    protocol::PANEL,
};

const MAGIC: &[u8; 8] = b"S10FILM1";
/// Pictures a second that are kept. The user can choose fewer at any time.
pub const RATE: u32 = 30;
pub const SECONDS: u32 = 60;
const MAX: usize = (RATE * SECONDS) as usize + 60;
const MAX_JPEG: usize = 2 << 20;

pub fn is_film(name: &str) -> bool {
    name.ends_with(".film")
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// ---------------------------------------------------------------- reading

pub struct Reel {
    file: Mutex<Box<dyn ReadSeek>>,
    /// End of each picture: ms, place in the file.
    index: Vec<(u32, u32)>,
}

trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

impl Reel {
    pub fn open(path: &Path) -> Option<Self> {
        Self::read(Box::new(File::open(path).ok()?))
    }

    /// Checks everything, because a film may come from someone else's profile.
    pub fn check(data: &[u8]) -> bool {
        Self::read(Box::new(std::io::Cursor::new(data.to_vec()))).is_some_and(|r| r.picture(0).is_some())
    }

    fn read(mut f: Box<dyn ReadSeek>) -> Option<Self> {
        let len = f.seek(SeekFrom::End(0)).ok()?;
        f.seek(SeekFrom::Start(len.checked_sub(12)?)).ok()?;
        let mut tail = [0; 12];
        f.read_exact(&mut tail).ok()?;
        let n = u32::from_le_bytes(tail[..4].try_into().ok()?) as usize;
        if &tail[4..] != MAGIC || n == 0 || n > MAX {
            return None;
        }
        let start = len.checked_sub(12 + 8 * n as u64)?;
        f.seek(SeekFrom::Start(start)).ok()?;
        let mut raw = vec![0; 8 * n];
        f.read_exact(&mut raw).ok()?;
        let num = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let index: Vec<(u32, u32)> = raw.chunks(8).map(|c| (num(c), num(&c[4..]))).collect();
        let mut old = (0, 0);
        for i in &index {
            if i.0 <= old.0 || i.1 <= old.1 || (i.1 - old.1) as usize > MAX_JPEG {
                return None;
            }
            old = *i;
        }
        (old.1 as u64 == start).then(|| Self { file: Mutex::new(f), index })
    }

    /// Which picture belongs to this moment. Starts again at the end.
    pub fn at(&self, ms: u64) -> usize {
        let ms = (ms % self.index[self.index.len() - 1].0 as u64) as u32;
        self.index.partition_point(|i| i.0 <= ms)
    }

    pub fn picture(&self, i: usize) -> Option<RgbaImage> {
        let end = self.index.get(i)?.1;
        let from = i.checked_sub(1).map_or(0, |p| self.index[p].1);
        let mut data = vec![0; (end - from) as usize];
        {
            let mut f = self.file.lock().unwrap();
            f.seek(SeekFrom::Start(from as u64)).ok()?;
            f.read_exact(&mut data).ok()?;
        }
        let r = image::ImageReader::with_format(std::io::Cursor::new(&data), image::ImageFormat::Jpeg);
        let img = r.decode().ok()?;
        ((img.width(), img.height()) == PANEL).then(|| img.into_rgba8())
    }
}

// ---------------------------------------------------------------- making

pub struct Maker {
    out: BufWriter<File>,
    path: PathBuf,
    index: Vec<(u32, u32)>,
    last: Vec<u8>,
}

impl Maker {
    pub fn new(store: &Store) -> Res<Self> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = store.dir.join("assets").join(format!("new-{}-{n}.part", std::process::id()));
        let out = BufWriter::new(File::create(&path).map_err(text)?);
        Ok(Self { out, path, index: vec![], last: vec![] })
    }

    /// Adds a picture that is shown until `end` (in ms). Says whether there is room for more.
    pub fn add(&mut self, end: u32, jpeg: Vec<u8>) -> Res<bool> {
        let (ms, at) = self.index.last().copied().unwrap_or_default();
        if end <= ms {
            return Ok(true);
        }
        if jpeg == self.last {
            self.index.last_mut().unwrap().0 = end; // the same picture again takes no space
            return Ok(end < SECONDS * 1000);
        }
        if jpeg.len() > MAX_JPEG || !jpeg.starts_with(&[0xff, 0xd8]) {
            return Err("This video can't be read".into());
        }
        self.out.write_all(&jpeg).map_err(text)?;
        self.index.push((end, at + jpeg.len() as u32));
        self.last = jpeg;
        Ok(end < SECONDS * 1000 && self.index.len() < MAX)
    }

    pub fn finish(mut self, store: &Store) -> Res<String> {
        if self.index.is_empty() {
            return Err("This video can't be read".into());
        }
        for (ms, at) in &self.index {
            self.out.write_all(&ms.to_le_bytes()).and_then(|_| self.out.write_all(&at.to_le_bytes())).map_err(text)?;
        }
        self.out.write_all(&(self.index.len() as u32).to_le_bytes()).and_then(|_| self.out.write_all(MAGIC)).map_err(text)?;
        self.out.flush().map_err(text)?;
        let name = store.adopt(&self.path, "film").map_err(text)?;
        Ok(format!("file:{name}"))
    }
}

impl Drop for Maker {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path); // already moved away if it was finished
    }
}

/// A film from any video file, with FFmpeg. `None` if FFmpeg isn't installed.
pub fn from_video(store: &Store, path: &str, progress: impl Fn(u32)) -> Res<Option<String>> {
    let (w, h) = PANEL;
    let mut cmd: Command = os::tool("ffmpeg");
    cmd.args(["-nostdin", "-v", "error", "-protocol_whitelist", "file", "-t"]).arg(SECONDS.to_string()).arg("-i").arg(path)
        .args(["-map", "0:v:0", "-vf"])
        .arg(format!("fps={RATE},scale={w}:{h}:force_original_aspect_ratio=increase:flags=bilinear,crop={w}:{h}"))
        .args(["-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-q:v", "5", "-f", "image2pipe", "-"])
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(text(e)),
    };
    let r = (|| {
        let mut m = Maker::new(store)?;
        let mut n = 0u64;
        split(BufReader::with_capacity(1 << 18, child.stdout.take().unwrap()), |jpeg| {
            n += 1;
            if n % RATE as u64 == 0 {
                progress((n / RATE as u64) as u32);
            }
            m.add((n * 1000 / RATE as u64) as u32, jpeg)
        })?;
        m.finish(store)
    })();
    let _ = child.kill();
    let _ = child.wait();
    r.map(Some)
}

/// Finds the pictures in a stream of JPEGs. Inside a picture, FF is never followed by D9.
fn split(mut r: impl Read, mut f: impl FnMut(Vec<u8>) -> Res<bool>) -> Res {
    let (mut cur, mut buf) = (Vec::new(), [0u8; 1 << 16]);
    loop {
        let n = r.read(&mut buf).map_err(text)?;
        if n == 0 {
            return Ok(());
        }
        for b in &buf[..n] {
            cur.push(*b);
            if *b == 0xd9 && cur.len() > 2 && cur[cur.len() - 2] == 0xff && !f(std::mem::take(&mut cur))? {
                return Ok(());
            }
        }
        if cur.len() > MAX_JPEG {
            return Err("This video can't be read".into());
        }
    }
}

/// A film from a GIF that moves.
pub fn from_gif(store: &Store, data: &[u8]) -> Option<String> {
    use image::AnimationDecoder;
    let mut dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(data)).ok()?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(4000);
    lim.max_image_height = Some(4000);
    image::ImageDecoder::set_limits(&mut dec, lim).ok()?;
    let mut m = Maker::new(store).ok()?;
    let (mut end, mut n) = (0, 0);
    for f in dec.into_frames().map_while(Result::ok) {
        let (a, b) = f.delay().numer_denom_ms();
        end += match a / b.max(1) {
            0..=19 => 100, // like browsers do
            ms => ms,
        };
        n += 1;
        let img = crate::render::cover(&DynamicImage::ImageRgba8(f.into_buffer()), PANEL.0, PANEL.1);
        if !m.add(end, jpeg(&img)).ok()? {
            break;
        }
    }
    if n < 2 { None } else { m.finish(store).ok() }
}

fn jpeg(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    let rgb = DynamicImage::ImageRgba8(img.clone()).into_rgb8();
    JpegEncoder::new_with_quality(&mut out, 82).encode_image(&rgb).expect("encoding to memory");
    out
}

pub type Open = Option<Arc<Reel>>;

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn shade(v: u8) -> Vec<u8> {
        jpeg(&RgbaImage::from_pixel(PANEL.0, PANEL.1, image::Rgba([v, v, v, 255])))
    }

    pub fn store(name: &str) -> Store {
        let d = std::env::temp_dir().join(format!("s10-film-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Store::new(d).unwrap()
    }

    pub fn sample(s: &Store) -> String {
        let mut m = Maker::new(s).unwrap();
        for (end, v) in [(100, 0), (200, 120), (300, 120), (400, 250)] {
            assert!(m.add(end, shade(v)).unwrap());
        }
        m.finish(s).unwrap()
    }

    #[test]
    fn films_keep_time_and_pictures() {
        let s = store("time");
        let name = sample(&s);
        let path = s.asset(name.strip_prefix("file:").unwrap()).unwrap();
        let r = Reel::open(&path).unwrap();
        assert_eq!(r.index.len(), 3, "equal pictures are kept once");
        assert_eq!([0, 99, 100, 299, 300, 399, 400, 4100].map(|t| r.at(t)), [0, 0, 1, 1, 2, 2, 0, 1]);
        assert!(r.picture(0).unwrap().get_pixel(5, 5).0[0] < 10 && r.picture(2).unwrap().get_pixel(5, 5).0[0] > 240);
        assert!(r.picture(3).is_none());
        assert_eq!(std::fs::read_dir(s.dir.join("assets")).unwrap().count(), 1, "nothing is left over");

        let good = std::fs::read(&path).unwrap();
        assert!(Reel::check(&good));
        for cut in [0, 5, 11, 12, 20, good.len() - 1] {
            assert!(!Reel::check(&good[..cut]));
        }
        for at in [good.len() - 8, good.len() - 12, good.len() - 13, good.len() - 16] {
            let mut bad = good.clone();
            bad[at] ^= 0x7f;
            assert!(!Reel::check(&bad), "{at}");
        }
    }

    #[test]
    fn gifs_become_films() {
        let s = store("gif");
        let gif = |n: u8| {
            let mut v = Vec::new();
            let mut e = image::codecs::gif::GifEncoder::new(&mut v);
            for i in 0..n {
                let f = RgbaImage::from_pixel(50, 20, image::Rgba([i * 200, 0, 0, 255]));
                e.encode_frame(image::Frame::from_parts(f, 0, 0, image::Delay::from_numer_denom_ms(150, 1))).unwrap();
            }
            drop(e);
            v
        };
        let name = from_gif(&s, &gif(2)).unwrap();
        let r = Reel::open(&s.asset(&name[5..]).unwrap()).unwrap();
        assert_eq!([0, 149, 150, 299, 300].map(|t| r.at(t)), [0, 0, 1, 1, 0]);
        assert!(r.picture(1).unwrap().get_pixel(400, 240).0[0] > 180);
        assert!(from_gif(&s, &gif(1)).is_none(), "a still picture is no film");
    }

    #[test]
    fn broken_or_missing_videos_are_refused() {
        let s = store("bad");
        let p = s.dir.join("no.mp4");
        std::fs::write(&p, b"this is no video").unwrap();
        assert!(!matches!(from_video(&s, p.to_str().unwrap(), |_| ()), Ok(Some(_))));
        assert_eq!(std::fs::read_dir(s.dir.join("assets")).unwrap().count(), 0);
    }

    #[test]
    fn pictures_are_found_in_a_stream() {
        let (a, b) = (shade(10), shade(200));
        let all = [a.clone(), b.clone(), b.clone()].concat();
        let mut got = vec![];
        split(&all[..], |j| { got.push(j); Ok(true) }).unwrap();
        assert_eq!(got, [a, b.clone(), b]);
    }

    #[test]
    #[ignore = "measures time"]
    fn speed() {
        use crate::render::*;
        let s = store("speed");
        let path = std::env::var("FILM").unwrap();
        let r = Reel::open(Path::new(&path)).unwrap();
        let t = std::time::Instant::now();
        for i in 0..50 { r.picture(i).unwrap(); }
        eprintln!("decode {:?}", t.elapsed() / 50);
        let name = format!("file:{}", s.add_asset(&std::fs::read(&path).unwrap(), "film").unwrap());
        let rr = Renderer::new(s);
        let tile = crate::config::Tile { title: "Volume".into(), press: crate::config::act("info.cpu", serde_json::json!({})), ..Default::default() };
        for (what, live) in [("icon", Live::default()), ("text", Live { big: Some("25:00".into()), bar: Some(0.5), ..Default::default() }), ("ring", Live { big: Some("25:00".into()), bar: Some(0.5), ring: true, ..Default::default() })] {
            let n = format!("{name}#0~25");
            rr.tile(0, Some(&tile), &n, &live);
            let t = std::time::Instant::now();
            let mut img = None;
            for _ in 0..100 { img = Some(rr.tile(0, Some(&tile), &n, &live)); }
            eprintln!("{what} {:?}", t.elapsed() / 100);
            let img = img.unwrap();
            let t = std::time::Instant::now();
            for _ in 0..100 { encode_quick(&img, 12000); }
            eprintln!("  encode {:?} {}", t.elapsed() / 100, encode_quick(&img, 12000).len());
        }
    }
}
