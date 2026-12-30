//! Videos behind the keys. They are cut into pictures that just fill the 800x480 panel once, so playing them costs very little and
//! needs no video decoder: every JPEG in a row, then an index (when it ends in ms, where it ends in the file),
//! the number of pictures and `MAGIC`.

use image::{codecs::jpeg::JpegEncoder, DynamicImage, RgbaImage};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc, Mutex},
};

use crate::{
    config::Store,
    platform::Res,
    protocol::PANEL,
    tools,
};

const MAGIC: &[u8; 8] = b"S10FILM1";
/// Pictures a second that are kept. The user can choose fewer at any time.
pub const RATE: u32 = 30;
/// Up to this many seconds, a video keeps all of them. Longer ones would need too much space.
const SHORT: u32 = 120;
const MAX: usize = 5_000_000;
/// The biggest film in bytes, because places in the file have 32 bits.
const ROOM: u32 = u32::MAX - (1 << 20);
const MAX_JPEG: usize = 2 << 20;

/// How many pictures a second are kept of a video that is this long.
fn rate(secs: u32, fps: u32) -> u32 {
    if secs <= SHORT { RATE } else { fps.clamp(15, RATE) }
}

pub fn is_film(name: &str) -> bool {
    name.ends_with(".film")
}

/// The longest side a picture may have, for very wide or tall videos.
const SIDE: u32 = 1600;

/// FFmpeg's filter for pictures that fill the panel. What sticks out is kept, so it can still be moved.
pub fn filter(fps: u32) -> String {
    let (w, h) = PANEL;
    format!("fps={fps},scale={w}:{h}:force_original_aspect_ratio=increase:force_divisible_by=2:flags=bilinear,crop='min(iw,{SIDE})':'min(ih,{SIDE})',setsar=1")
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

    /// How long it plays, in ms.
    pub fn length(&self) -> u64 {
        self.index[self.index.len() - 1].0 as u64
    }

    /// Which picture belongs to this moment. Starts again at the end.
    pub fn at(&self, ms: u64) -> usize {
        let ms = (ms % self.length()) as u32;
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
        decode(&data)
    }
}

pub fn decode(jpeg: &[u8]) -> Option<RgbaImage> {
    let mut r = image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(SIDE);
    lim.max_image_height = Some(SIDE);
    r.limits(lim);
    Some(r.decode().ok()?.into_rgba8())
}

// ---------------------------------------------------------------- making

pub struct Maker {
    out: BufWriter<File>,
    path: PathBuf,
    index: Vec<(u32, u32)>,
    last: Vec<u8>,
    room: u32,
    /// The video was longer than what fits.
    pub full: bool,
}

impl Maker {
    pub fn new(store: &Store) -> Res<Self> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = store.dir.join("assets").join(format!("new-{}-{n}.part", std::process::id()));
        let out = BufWriter::new(File::create(&path).map_err(text)?);
        Ok(Self { out, path, index: vec![], last: vec![], room: ROOM, full: false })
    }

    /// Adds a picture that is shown until `end` (in ms). Says whether there is room for more.
    pub fn add(&mut self, end: u32, jpeg: Vec<u8>) -> Res<bool> {
        let (ms, at) = self.index.last().copied().unwrap_or_default();
        if end <= ms {
            return Ok(true);
        }
        if jpeg == self.last {
            self.index.last_mut().unwrap().0 = end; // the same picture again takes no space
            return Ok(true);
        }
        if jpeg.len() > MAX_JPEG || !jpeg.starts_with(&[0xff, 0xd8]) {
            return Err("This video can't be read".into());
        }
        if jpeg.len() as u32 > self.room - at || self.index.len() >= MAX {
            self.full = true;
            return Ok(false);
        }
        self.out.write_all(&jpeg).map_err(text)?;
        self.index.push((end, at + jpeg.len() as u32));
        self.last = jpeg;
        Ok(true)
    }

    /// What to tell the user if not everything fit.
    pub fn note(&self) -> Option<String> {
        let min = self.index.last()?.0 / 60_000;
        self.full.then(|| format!("This video is too big, so only its first {min} minutes were kept. Choose fewer FPS and add it again to keep more."))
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

/// Set to stop `from_video`.
pub static STOP: AtomicBool = AtomicBool::new(false);

/// Length of a video in seconds, as FFmpeg tells it.
pub fn seconds(info: &str) -> Option<u32> {
    let t = info.split("Duration: ").nth(1)?.split([',', '.']).next()?;
    t.split(':').try_fold(0, |n, p| Some(n * 60 + p.parse::<u32>().ok()?))
}

/// All of a video file, cut with FFmpeg, ready to be finished. `None` if FFmpeg isn't installed.
/// `progress` gets how many seconds are done and how many there are (0 = unknown).
pub fn from_video(store: &Store, path: &str, fps: u32, progress: impl Fn(u32, u32)) -> Res<Option<Maker>> {
    let info = tools::command("ffmpeg").args(["-nostdin", "-hide_banner", "-protocol_whitelist", "file", "-i"]).arg(path)
        .stdin(Stdio::null()).stdout(Stdio::null()).output();
    let all = info.ok().and_then(|o| seconds(&String::from_utf8_lossy(&o.stderr)));
    let rate = rate(all.unwrap_or(u32::MAX), fps) as u64;
    let mut cmd: Command = tools::command("ffmpeg");
    cmd.args(["-nostdin", "-v", "error", "-protocol_whitelist", "file", "-i"]).arg(path)
        .args(["-map", "0:v:0", "-vf"])
        .arg(filter(rate as u32))
        .args(["-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-q:v", if rate == RATE as u64 && all.is_some_and(|a| a <= SHORT) { "5" } else { "7" }, "-f", "image2pipe", "-"])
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
            if n % rate == 0 {
                progress((n / rate) as u32, all.unwrap_or(0));
            }
            Ok(m.add((n * 1000 / rate) as u32, jpeg)? && !STOP.load(Relaxed))
        })?;
        if m.index.is_empty() { Err("This video can't be read".into()) } else { Ok(m) }
    })();
    let _ = child.kill();
    let _ = child.wait();
    r.map(Some)
}

/// Finds the pictures in a stream of JPEGs. Inside a picture, FF is never followed by D9.
pub fn split(mut r: impl Read, mut f: impl FnMut(Vec<u8>) -> Res<bool>) -> Res {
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
        let img = f.into_buffer();
        let k = (PANEL.0 as f32 / img.width() as f32).max(PANEL.1 as f32 / img.height() as f32);
        let to = |n: u32| ((n as f32 * k).round() as u32).min(SIDE);
        let (w, h) = (to(img.width()), to(img.height()));
        let img = crate::render::cover(&DynamicImage::ImageRgba8(img), w, h);
        if !m.add(end, jpeg(&img)).ok()? {
            break;
        }
    }
    if n < 2 { None } else { m.finish(store).ok() }
}

pub fn jpeg(img: &RgbaImage) -> Vec<u8> {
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
    fn long_videos_are_kept_whole_while_there_is_room() {
        assert_eq!([rate(60, 5), rate(120, 5), rate(121, 5), rate(9999, 24), rate(9999, 60)], [30, 30, 15, 24, 30]);
        assert_eq!(seconds("x\n  Duration: 01:02:03.45, start: 0"), Some(3723));
        assert_eq!(seconds("Duration: N/A, start"), None);
        let s = store("long");
        let mut m = Maker::new(&s).unwrap();
        assert!(m.add(3_600_000, shade(1)).unwrap() && m.add(7_200_000, shade(2)).unwrap() && m.note().is_none());
        m.room = m.index[1].1 + 10;
        assert!(!m.add(7_300_000, shade(3)).unwrap());
        assert!(m.note().unwrap().contains("first 120 minutes"));
        let r = Reel::open(&s.asset(&m.finish(&s).unwrap()[5..]).unwrap()).unwrap();
        assert_eq!((r.length(), r.at(7_199_999), r.at(7_200_000)), (7_200_000, 1, 0));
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
        assert!(!matches!(from_video(&s, p.to_str().unwrap(), 15, |_, _| ()), Ok(Some(_))));
        assert_eq!(std::fs::read_dir(s.dir.join("assets")).unwrap().count(), 0);
    }

    #[test]
    fn videos_keep_what_sticks_out() {
        let s = store("shape");
        for (size, want) in [("640x360", (854, 480)), ("300x600", (800, 1600)), ("1200x100", (1600, 480))] {
            let p = s.dir.join(format!("{size}.avi"));
            let made = tools::command("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", &format!("testsrc=s={size}:d=0.5:r=30"), "-c:v", "mjpeg"]).arg(&p).status();
            if !made.is_ok_and(|m| m.success()) {
                return; // no FFmpeg here
            }
            let name = from_video(&s, p.to_str().unwrap(), 15, |_, _| ()).unwrap().unwrap().finish(&s).unwrap();
            let r = Reel::open(&s.asset(&name[5..]).unwrap()).unwrap();
            assert_eq!(r.picture(0).unwrap().dimensions(), want, "{size}");
        }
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
