//! Draws keys. The GUI shows exactly these pictures, so what you see is what the deck shows.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use image::{imageops, DynamicImage, Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};
use serde::Deserialize;
use std::{
    collections::HashMap,
    io::Read,
    path::Path,
    sync::{Arc, LazyLock, Mutex},
};

use crate::{
    config::{cut_view, Store, Tile, View},
    protocol::{self, PANEL},
};

static FONT: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../assets/Inter-SemiBold.otf")).expect("bundled font")
});

pub static ICONS_GZ: &[u8] = include_bytes!("../assets/icons.json.gz");
pub static ICONS: LazyLock<HashMap<String, (String, String)>> = LazyLock::new(|| {
    serde_json::from_str(&icons_json()).expect("bundled icons")
});

pub fn icons_json() -> String {
    let mut s = String::new();
    flate2::read::GzDecoder::new(ICONS_GZ).read_to_string(&mut s).expect("bundled icons");
    s
}

/// Ready-made knob functions and profiles.
pub static PRESETS: &str = include_str!("../../shared/presets.json");
pub static CATALOG: &str = include_str!("../../shared/actions.json");

#[derive(Deserialize)]
pub struct Category {
    pub actions: Vec<Kind>,
}
#[derive(Deserialize)]
pub struct Kind {
    pub kind: String,
    pub name: String,
    pub icon: String,
    #[serde(default)]
    pub icon_on: String,
    /// The keys a Discord function uses unless the user has other ones.
    #[serde(default)]
    pub key: String,
}
pub static KINDS: LazyLock<HashMap<String, Kind>> = LazyLock::new(|| {
    let cats: Vec<Category> = serde_json::from_str(CATALOG).expect("catalog");
    cats.into_iter().flat_map(|c| c.actions).map(|k| (k.kind.clone(), k)).collect()
});

fn full_name(icon: &str) -> String {
    if icon.contains(':') || icon.is_empty() { icon.into() } else { format!("lucide:{icon}") }
}

/// What the current state of the PC adds to a key.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Live {
    /// Small symbol above the large text.
    pub icon: Option<String>,
    pub on: bool,
    /// Large text in place of the icon, e.g. the time.
    pub big: Option<String>,
    pub bar: Option<f32>,
    /// Shows `bar` as a ring around the text.
    pub ring: bool,
    /// How loud it is right now, inside the bar.
    pub loud: Option<u8>,
    /// The icon of a program, small above the large text.
    pub logo: Option<Pic>,
    /// Fills the whole tile, e.g. an album cover.
    pub pic: Option<Pic>,
    pub art: Option<Art>,
    /// Which picture of a moving one.
    pub frame: Option<usize>,
}

/// A picture that is cheap to copy and compare.
#[derive(Clone)]
pub struct Pic(u64, Arc<RgbaImage>);

impl Pic {
    pub fn new(img: &DynamicImage) -> Self {
        use std::hash::{Hash, Hasher};
        let img = img.to_rgba8();
        let mut h = std::hash::DefaultHasher::new();
        img.as_raw().hash(&mut h);
        Self(h.finish(), Arc::new(img))
    }
}
impl PartialEq for Pic {
    fn eq(&self, o: &Self) -> bool {
        self.0 == o.0
    }
}
impl std::fmt::Debug for Pic {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Pic({})", self.0)
    }
}

/// Things that are drawn instead of written.
#[derive(Debug, Clone, PartialEq)]
pub enum Art {
    /// Values from 0 to 100, the newest last.
    Graph(Vec<u8>),
    /// Hour, minute and second of a clock with hands.
    Hands(u32, u32, Option<u32>),
    /// 0.0 is new moon, 0.5 is full moon.
    Moon(f32),
    /// Loudness from 0 to `meters::STEPS`.
    Level(u8),
}

/// How many values a graph keeps.
pub const GRAPH: usize = 40;

fn draw_art(a: &Art, w: f32, h: f32, tint: Rgba<u8>) -> String {
    let [r, g, b, _] = tint.0;
    let c = format!("#{r:02x}{g:02x}{b:02x}");
    let (cx, cy, rad) = (w / 2.0, h / 2.0, w.min(h) / 2.0 - 6.0);
    let mut s = String::new();
    match a {
        Art::Graph(v) => {
            // Text sits on top, so the graph uses the lower part.
            let (top, low) = (h * 0.42, h - 2.0);
            let step = w / (GRAPH - 1) as f32;
            let from = w - step * v.len().saturating_sub(1) as f32;
            let at = |i: usize, v: u8| format!("{:.1},{:.1}", from + step * i as f32, low - (low - top) * v.min(100) as f32 / 100.0);
            let line: Vec<String> = v.iter().enumerate().map(|(i, v)| at(i, *v)).collect();
            if line.len() > 1 {
                let l = line.join(" ");
                s += &format!("<polygon points='{from:.1},{h} {l} {w},{h}' fill='#5b8cff' fill-opacity='.35'/>\
                    <polyline points='{l}' fill='none' stroke='#5b8cff' stroke-width='2.5' stroke-linejoin='round'/>");
            }
        }
        Art::Hands(hour, min, sec) => {
            for i in 0..12 {
                let (sn, cs) = (i as f32 * std::f32::consts::TAU / 12.0).sin_cos();
                let inner = rad - if i % 3 == 0 { 9.0 } else { 5.0 };
                s += &format!("<line x1='{:.1}' y1='{:.1}' x2='{:.1}' y2='{:.1}' stroke='{c}' stroke-opacity='.6' stroke-width='{}' stroke-linecap='round'/>",
                    cx + sn * inner, cy - cs * inner, cx + sn * rad, cy - cs * rad, if i % 3 == 0 { 3.5 } else { 2 as f32 });
            }
            let mut hand = |turn: f32, len: f32, width: f32, color: &str| {
                let (sn, cs) = (turn * std::f32::consts::TAU).sin_cos();
                s += &format!("<line x1='{:.1}' y1='{:.1}' x2='{:.1}' y2='{:.1}' stroke='{color}' stroke-width='{width}' stroke-linecap='round'/>",
                    cx - sn * rad * 0.1, cy + cs * rad * 0.1, cx + sn * rad * len, cy - cs * rad * len);
            };
            hand((*hour as f32 + *min as f32 / 60.0) / 12.0, 0.5, 6.0, &c);
            hand(*min as f32 / 60.0, 0.78, 4.0, &c);
            if let Some(x) = sec {
                hand(*x as f32 / 60.0, 0.85, 2.0, "#ff5464");
            }
            s += &format!("<circle cx='{cx}' cy='{cy}' r='4' fill='#ff5464'/>");
        }
        Art::Moon(phase) => {
            s += &format!("<circle cx='{cx}' cy='{cy}' r='{rad}' fill='#2c313d'/>");
            // The lit side is one half circle plus or minus half an ellipse.
            let k = (phase * std::f32::consts::TAU).cos();
            let rx = (k.abs() * rad).max(0.01);
            let (top, bottom) = (cy - rad, cy + rad);
            let waxing = *phase < 0.5;
            let outer = if waxing { 1 } else { 0 };
            let inner = if (k > 0.0) == waxing { 0 } else { 1 };
            s += &format!("<path d='M{cx} {top} A{rad} {rad} 0 0 {outer} {cx} {bottom} A{rx} {rad} 0 0 {inner} {cx} {top}Z' fill='#f4f0dc'/>");
        }
        Art::Level(n) => {
            let all = crate::meters::STEPS;
            let step = (w - 16.0) / all as f32;
            for i in 0..all {
                let color = if i >= *n { "#2c313d" } else if i >= all - 2 { "#ff5464" } else if i >= all - 5 { "#ffc857" } else { "#3ddc84" };
                let high = (h - 16.0) * (0.25 + 0.75 * i as f32 / (all - 1) as f32);
                s += &format!("<rect x='{:.1}' y='{:.1}' width='{:.1}' height='{high:.1}' rx='1.5' fill='{color}'/>",
                    8.0 + step * i as f32, h - 8.0 - high, step - 2.0);
            }
        }
    }
    format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {w} {h}'>{s}</svg>")
}

pub const RED: Rgba<u8> = Rgba([255, 84, 100, 255]);
pub const GREEN: Rgba<u8> = Rgba([61, 220, 132, 255]);

pub fn color(s: &str) -> Option<Rgba<u8>> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some(Rgba([(n >> 16) as u8, (n >> 8) as u8, n as u8, 255]))
}

type IconKey = (String, u32, [u8; 4]);

pub struct Renderer {
    store: Store,
    cache: Mutex<HashMap<IconKey, Option<Arc<RgbaImage>>>>,
    panels: Mutex<HashMap<String, Option<Arc<RgbaImage>>>>,
    /// Moving pictures: when each frame ends (in ms) and what it looks like. Empty while loading or if it doesn't move.
    films: Mutex<HashMap<String, Film>>,
    /// Rings, graphs and the like, which stay the same for many pictures of a video.
    drawn: Mutex<HashMap<String, Option<Arc<RgbaImage>>>>,
    /// What a video from a website shows right now.
    live: Mutex<Live1>,
    reels: Mutex<HashMap<String, crate::film::Open>>,
    /// The last pictures of videos, as they are on the panel, because all tiles need the same one.
    shots: Mutex<Vec<(String, Arc<RgbaImage>)>>,
}

/// The address of a video and its picture.
type Live1 = Option<(String, Arc<RgbaImage>)>;
type Film = Arc<Vec<(u64, RgbaImage)>>;

/// The deck gets at most ten pictures a second.
pub const FRAME: u64 = 100;

impl Renderer {
    pub fn new(store: Store) -> Self {
        Self { store, cache: Default::default(), panels: Default::default(), films: Default::default(), drawn: Default::default(), live: Default::default(), reels: Default::default(), shots: Default::default() }
    }

    /// `size` is the box the icon has to fit in.
    pub fn icon(&self, name: &str, size: u32, tint: Rgba<u8>) -> Option<Arc<RgbaImage>> {
        let key = (name.to_string(), size, tint.0);
        let mut cache = self.cache.lock().unwrap();
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
        if cache.len() > 200 {
            cache.clear();
        }
        let img = if let Some(file) = name.strip_prefix("file:") {
            self.store.asset(file).and_then(|p| load_image(&p, size)).map(|i| {
                i.resize(size, size, imageops::FilterType::CatmullRom).into_rgba8()
            })
        } else {
            ICONS.get(name).and_then(|(body, _)| {
                let [r, g, b, _] = tint.0;
                let attrs = if name.starts_with("lucide:") {
                    format!(
                        "fill=\"none\" stroke=\"#{r:02x}{g:02x}{b:02x}\" stroke-width=\"2\" \
                         stroke-linecap=\"round\" stroke-linejoin=\"round\""
                    )
                } else {
                    String::new()
                };
                svg(
                    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" {attrs}>{body}</svg>")
                        .as_bytes(),
                    size,
                )
            })
        };
        let img = img.map(Arc::new);
        cache.insert(key, img.clone());
        img
    }

    /// A picture cropped to fill the whole 800x480 panel.
    pub fn panel(&self, name: &str) -> Option<Arc<RgbaImage>> {
        let name = name.split('~').next()?;
        let (view, base) = (View::of(name), cut_view(name).1);
        if base.starts_with("live#") {
            return self.shot(name, view, || self.live.lock().unwrap().as_ref().map(|l| l.1.clone()));
        }
        let file = base.strip_prefix("file:")?;
        let (film, n) = file.split_once('#').unwrap_or((file, "0"));
        if crate::film::is_film(film) {
            return self.shot(name, view, || Some(Arc::new(self.reel(film)?.picture(n.parse().ok()?)?)));
        }
        let mut c = self.panels.lock().unwrap();
        if let Some(hit) = c.get(name) {
            return hit.clone();
        }
        if c.len() >= 3 {
            c.clear(); // 1.5 MB each
        }
        let img = self
            .store
            .asset(file)
            .and_then(|p| load_image(&p, (PANEL.0 as f64 * view.zoom.clamp(1.0, 4.0)) as u32))
            .map(|i| Arc::new(if view == View::default() { cover(&i, PANEL.0, PANEL.1) } else { place(&i.into_rgba8(), view, true) }));
        c.insert(name.into(), img.clone());
        img
    }

    fn drawing(&self, s: String, size: u32) -> Option<Arc<RgbaImage>> {
        let mut d = self.drawn.lock().unwrap();
        if d.len() > 40 {
            d.clear();
        }
        d.entry(s).or_insert_with_key(|s| svg(s.as_bytes(), size).map(Arc::new)).clone()
    }

    fn reel(&self, file: &str) -> crate::film::Open {
        let mut r = self.reels.lock().unwrap();
        if r.len() > 8 {
            r.clear();
        }
        r.entry(file.into()).or_insert_with(|| self.store.asset(file).and_then(|p| crate::film::Reel::open(&p)).map(Arc::new)).clone()
    }

    fn shot(&self, name: &str, view: View, load: impl FnOnce() -> Option<Arc<RgbaImage>>) -> Option<Arc<RgbaImage>> {
        let mut s = self.shots.lock().unwrap();
        if let Some(hit) = s.iter().find(|x| x.0 == name) {
            return Some(hit.1.clone());
        }
        let raw = load()?;
        let img = if view == View::default() && raw.dimensions() == PANEL { raw } else { Arc::new(place(&raw, view, false)) };
        if s.len() >= 2 {
            s.remove(0);
        }
        s.push((name.into(), img.clone()));
        Some(img)
    }

    /// The name of the picture a video shows after `ms`, for `panel`.
    pub fn moment(&self, name: &str, ms: u64) -> Option<String> {
        let r = self.reel(name.strip_prefix("file:")?)?;
        Some(format!("{name}#{}", r.at(ms)))
    }

    /// All of a picture, without its view. `ms` is the moment of a video.
    pub fn whole(&self, name: &str, ms: u64) -> Option<RgbaImage> {
        let name = cut_view(name).1;
        if let Some(url) = name.strip_prefix(crate::stream::PREFIX) {
            return self.live.lock().unwrap().as_ref().filter(|l| l.0 == url).map(|l| (*l.1).clone());
        }
        let file = name.strip_prefix("file:")?;
        if crate::film::is_film(file) {
            let r = self.reel(file)?;
            return r.picture(r.at(ms));
        }
        let i = load_image(&self.store.asset(file)?, 1600)?;
        Some(if i.width().max(i.height()) > 1600 { i.thumbnail(1600, 1600) } else { i }.into_rgba8())
    }

    pub fn show_live(&self, img: Live1) {
        if img.is_none() {
            self.shots.lock().unwrap().clear(); // the next one counts from the start again
        }
        *self.live.lock().unwrap() = img;
    }

    /// How long a video plays, in ms.
    pub fn length(&self, name: &str) -> Option<u64> {
        Some(self.reel(name.strip_prefix("file:")?)?.length())
    }

    /// Whether this picture still has to be loaded with `load_film`.
    pub fn new_film(&self, name: &str) -> bool {
        let mut f = self.films.lock().unwrap();
        if f.contains_key(name) {
            return false;
        }
        if f.len() >= 8 {
            f.clear(); // up to 6 MB each
        }
        f.insert(name.into(), Default::default());
        true
    }

    pub fn load_film(&self, name: &str) {
        use image::AnimationDecoder;
        let data = name.strip_prefix("file:").and_then(|f| self.store.asset(f)).and_then(|p| std::fs::read(p).ok());
        let Some(mut dec) = data.and_then(|d| image::codecs::gif::GifDecoder::new(std::io::Cursor::new(d)).ok()) else { return };
        let mut lim = image::Limits::default();
        lim.max_image_width = Some(4000);
        lim.max_image_height = Some(4000);
        if image::ImageDecoder::set_limits(&mut dec, lim).is_err() {
            return;
        }
        let (mut out, mut end, mut shown) = (Vec::new(), 0u64, 0u64);
        for f in dec.into_frames().map_while(Result::ok) {
            let (n, d) = f.delay().numer_denom_ms();
            let ms = (n / d.max(1)) as u64;
            end += if ms < 20 { 100 } else { ms }; // like browsers do
            // Frames that would be too short to be sent are left out.
            if end >= shown + FRAME {
                let i = DynamicImage::ImageRgba8(f.into_buffer());
                out.push((end, if i.width().max(i.height()) > 112 { i.thumbnail(112, 112) } else { i }.into_rgba8()));
                shown = end;
            }
            if out.len() >= 120 {
                break;
            }
        }
        if out.len() > 1 {
            self.films.lock().unwrap().insert(name.into(), Arc::new(out));
        }
    }

    /// The frame to show after `ms`, if this picture moves.
    pub fn frame(&self, name: &str, ms: u64) -> Option<usize> {
        let f = self.films.lock().unwrap().get(name)?.clone();
        let at = ms % f.last()?.0;
        f.iter().position(|x| at < x.0)
    }

    fn film_icon(&self, name: &str, i: usize, size: u32) -> Option<Arc<RgbaImage>> {
        let f = self.films.lock().unwrap().get(name)?.clone();
        let img = &f.get(i)?.1;
        let k = size as f32 / img.width().max(img.height()) as f32;
        let to = |n: u32| ((n as f32 * k).round() as u32).max(1);
        Some(Arc::new(imageops::resize(img, to(img.width()), to(img.height()), imageops::FilterType::Triangle)))
    }

    pub fn forget_pictures(&self) {
        self.films.lock().unwrap().clear();
        self.reels.lock().unwrap().clear();
        self.shots.lock().unwrap().clear();
        self.cache.lock().unwrap().clear();
        self.panels.lock().unwrap().clear();
    }

    pub fn tile(&self, index: usize, tile: Option<&Tile>, wallpaper: &str, live: &Live) -> RgbaImage {
        let (w, h) = protocol::tile_size(index);
        let mut img = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]));
        let wall = self.panel(wallpaper);
        if let Some(p) = &wall {
            let (x, y) = protocol::tile_origin(index);
            imageops::replace(&mut img, &*imageops::crop_imm(&**p, x, y, w, h), 0, 0);
        }
        let Some(t) = tile else { return img };
        if let Some(dim) = wallpaper.split_once('~').and_then(|x| x.1.parse::<u32>().ok()).filter(|d| (1..=100).contains(d)) {
            img.pixels_mut().for_each(|p| (0..3).for_each(|i| p.0[i] = (p.0[i] as u32 * (100 - dim) / 100) as u8));
        }
        // With a wallpaper the key color would hide the picture, so it only shows without one.
        match color(&t.bg) {
            Some(bg) if wall.is_none() => img.pixels_mut().for_each(|p| *p = bg),
            _ => {}
        }

        let kind = KINDS.get(&t.press.kind);
        let default = kind.map(|k| full_name(&k.icon)).unwrap_or_default();
        let default_on = kind.map(|k| full_name(&k.icon_on)).unwrap_or_default();
        let custom = !t.icon.is_empty();
        let (name, show_badge) = if live.on && !t.icon_on.is_empty() {
            (t.icon_on.clone(), false)
        } else if custom {
            (t.icon.clone(), live.on)
        } else if live.on && !default_on.is_empty() {
            (default_on.clone(), false)
        } else {
            (default, false)
        };
        let bad = ["off", "-x"].iter().any(|s| default_on.ends_with(s));
        let on_color = if bad { RED } else { GREEN };
        let tint = match color(&t.icon_color) {
            _ if live.on => on_color,
            Some(c) => c,
            None => Rgba([255, 255, 255, 255]),
        };

        // A moving picture is drawn from its current frame.
        let find = |size: u32| match live.frame.and_then(|f| self.film_icon(&name, f, size)) {
            Some(i) => Some(i),
            None => self.icon(&name, size, tint),
        };

        let title = t.title.trim();
        let title_h = if title.is_empty() { 0 } else { self.title_height(t, w) };
        let area_h = h as i64 - title_h as i64 - match live.bar {
            Some(_) if live.ring => 0,
            Some(_) if live.loud.is_some() => 18,
            Some(_) => 12,
            None => 0,
        };
        let area_y = if t.title_pos == "top" { title_h as i64 } else { 0 };

        if let Some(p) = &live.pic {
            let full = DynamicImage::ImageRgba8((*p.1).clone()).resize_to_fill(w, h, imageops::FilterType::Triangle).into_rgba8();
            imageops::overlay(&mut img, &full, 0, 0);
            if live.big.is_some() {
                img.pixels_mut().for_each(|p| (0..3).for_each(|i| p.0[i] = (p.0[i] as u16 * 2 / 5) as u8)); // readable text
            }
        }
        if let Some(a) = &live.art {
            let s = draw_art(a, w as f32, area_h.max(20) as f32, tint);
            if let Some(i) = self.drawing(s, w.max(area_h.max(20) as u32)) {
                imageops::overlay(&mut img, &*i, 0, area_y);
            }
        }
        let ring = live.bar.filter(|_| live.ring);
        if let Some(v) = ring {
            let (aw, ah) = (w as f32, area_h.max(20) as f32);
            let r = aw.min(ah) / 2.0 - 7.0;
            let all = r * std::f32::consts::TAU;
            let Rgba([cr, cg, cb, _]) = if live.on { on_color } else { Rgba([91, 140, 255, 255]) };
            let arc = |c: String, o: f32, len: f32| format!(
                "<circle cx='{x}' cy='{y}' r='{r}' fill='none' stroke='{c}' stroke-opacity='{o}' stroke-width='8' \
                 stroke-dasharray='{len:.1} {all:.1}' transform='rotate(-90 {x} {y})'/>", x = aw / 2.0, y = ah / 2.0);
            let s = format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {aw} {ah}'>{}{}</svg>",
                arc("#fff".into(), 0.18, all), arc(format!("#{cr:02x}{cg:02x}{cb:02x}"), 1.0, all * v.clamp(0.0, 1.0)));
            if let Some(i) = self.drawing(s, aw.max(ah) as u32) {
                imageops::overlay(&mut img, &*i, 0, area_y);
            }
        }

        if let Some(big) = &live.big {
            // An icon the user chose, the program's icon, or one that belongs to the value.
            let room = area_h.clamp(20, 90) as u32 * 2 / 5;
            let small = match (&live.logo, &live.icon) {
                _ if ring.is_some() || live.pic.is_some() || live.art.is_some() => None,
                _ if custom => find(room),
                (Some(p), _) => Some(Arc::new(DynamicImage::ImageRgba8((*p.1).clone()).thumbnail(room, room).into_rgba8())),
                (_, Some(n)) => self.icon(n, room, tint),
                _ => None,
            };
            let (area_y, area_h) = match &small {
                Some(ic) => {
                    let at = area_y + (area_h * 6 / 100).max(2);
                    imageops::overlay(&mut img, &**ic, (w as i64 - ic.width() as i64) / 2, at);
                    let used = at - area_y + ic.height() as i64;
                    (area_y + used, area_h - used)
                }
                None => (area_y, area_h),
            };
            let lines: Vec<&str> = big.lines().collect();
            let max: f32 = match lines.len() {
                0 | 1 if small.is_some() => 32.0,
                0 | 1 => 40.0,
                2 => 30.0,
                _ => 24.0,
            };
            let max = match (&live.art, ring) {
                (_, Some(_)) => max.min(24.0),
                (Some(Art::Graph(_)), _) => max.min(26.0),
                _ => max,
            };
            // Above a graph there is less room.
            let (area_y, area_h) = if matches!(live.art, Some(Art::Graph(_))) { (area_y + 4, area_h * 42 / 100) } else { (area_y, area_h) };
            let wide = if ring.is_some() { area_h as f32 - 34.0 } else { w as f32 - 12.0 };
            let max = max.min(area_h as f32 / lines.len().max(1) as f32 / 1.12);
            let size = lines.iter().map(|l| fit(l, wide, max)).fold(max, f32::min);
            let lh = size * 1.12;
            let mut y = area_y as f32 + (area_h as f32 - lh * lines.len() as f32) / 2.0;
            for l in lines {
                text(&mut img, l, size, y, if live.on { on_color } else { tint }, wall.is_some() || live.pic.is_some());
                y += lh;
            }
        } else if !name.is_empty() && live.pic.is_none() && live.art.is_none() {
            let photo = name.starts_with("file:");
            let base = match (title_h > 0, photo) {
                _ if t.title_pos == "middle" => 100.0,
                (true, true) => 68.0,
                (true, false) => 54.0,
                (false, true) => 92.0,
                (false, false) => 68.0,
            };
            let size = (base * t.icon_scale.clamp(20, 250) as f32 / 100.0) as u32;
            if let Some(ic) = find(size) {
                let (iw, ih) = (ic.width() as i64, ic.height() as i64);
                let y = if t.title_pos == "middle" { 0 } else { area_y };
                let ah = if t.title_pos == "middle" { h as i64 } else { area_h };
                imageops::overlay(&mut img, &*ic, (w as i64 - iw) / 2, y + (ah - ih) / 2);
            }
        }
        if show_badge {
            disc(&mut img, w as f32 - 18.0, 18.0, 14.0, on_color);
            if let Some(ic) = self.icon(&default_on, 17, Rgba([255, 255, 255, 255])) {
                imageops::overlay(&mut img, &*ic, w as i64 - 26, 10);
            }
        }
        if let (Some(v), Some(loud), None) = (live.bar, live.loud, ring) {
            // The set volume as a track, and inside it how loud it is right now.
            let (y, all) = ((area_y + area_h) as f32 + 3.0, w as f32 - 24.0);
            rounded(&mut img, 12.0, y, all, 11.0, Rgba([255, 255, 255, 45]));
            let full = all * v.clamp(0.0, 1.0);
            if full >= 1.0 {
                rounded(&mut img, 12.0, y, full.max(11.0), 11.0, if live.on { RED } else { Rgba([64, 92, 160, 255]) });
                let now = (full - 6.0) * loud as f32 / crate::meters::STEPS as f32;
                if now >= 1.0 {
                    rounded(&mut img, 15.0, y + 3.0, now.max(5.0), 5.0, GREEN);
                }
            }
        } else if let (Some(v), None) = (live.bar, ring) {
            let y = area_y + area_h;
            rounded(&mut img, 14.0, y as f32 + 2.0, w as f32 - 28.0, 6.0, Rgba([255, 255, 255, 50]));
            let full = (w as f32 - 28.0) * v.clamp(0.0, 1.0);
            if full >= 1.0 {
                let c = if live.on { on_color } else { Rgba([91, 140, 255, 255]) };
                rounded(&mut img, 14.0, y as f32 + 2.0, full.max(6.0), 6.0, c);
            }
        }
        if title_h > 0 {
            let lines = wrap(title, t.title_size.clamp(8, 48) as f32, w as f32 - 10.0);
            let size = t.title_size.clamp(8, 48) as f32;
            let size = lines.iter().map(|l| fit(l, w as f32 - 8.0, size)).fold(size, f32::min);
            let lh = t.title_size.clamp(8, 48) as f32 * 1.15;
            let block = lh * lines.len() as f32;
            let mut y = match t.title_pos.as_str() {
                "top" => 5.0,
                "middle" => (h as f32 - block) / 2.0,
                _ => h as f32 - block - 6.0,
            };
            let c = color(&t.title_color).unwrap_or(Rgba([255; 4]));
            for l in &lines {
                text(&mut img, l, size, y, c, wall.is_some() || live.pic.is_some() || t.title_pos == "middle");
                y += lh;
            }
        }
        img
    }

    fn title_height(&self, t: &Tile, w: u32) -> u32 {
        if t.title_pos == "middle" {
            return 1;
        }
        let s = t.title_size.clamp(8, 48) as f32;
        (wrap(t.title.trim(), s, w as f32 - 10.0).len() as f32 * s * 1.15) as u32 + 8
    }
}

/// JPEG the way the deck wants it: upside down, and small enough for one transfer.
/// Pictures of a video are gone in a moment, so speed matters more than the last bit of quality.
pub fn encode_quick(img: &RgbaImage, max: usize) -> Vec<u8> {
    encode_with(img, max, &[78, 50, 25])
}

pub fn encode(img: &RgbaImage, max: usize) -> Vec<u8> {
    encode_with(img, max, &[92, 85, 75, 60, 40, 20])
}

fn encode_with(img: &RgbaImage, max: usize, qualities: &[u8]) -> Vec<u8> {
    let rgb = DynamicImage::ImageRgba8(imageops::rotate180(img)).into_rgb8();
    let mut out = Vec::new();
    for &q in qualities {
        out.clear();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q)
            .encode_image(&rgb)
            .expect("encoding to memory");
        if out.len() <= max {
            break;
        }
    }
    out
}

pub fn png(img: &RgbaImage) -> Vec<u8> {
    let mut v = std::io::Cursor::new(Vec::new());
    img.write_to(&mut v, image::ImageFormat::Png).expect("encoding to memory");
    v.into_inner()
}

/// Decodes any supported picture. Anything absurdly large is refused instead of eating the RAM.
pub fn decode(data: &[u8], size: u32) -> Option<DynamicImage> {
    let head = &data[..data.len().min(1024)];
    if find(head, b"<svg") || (find(head, b"<?xml") && find(data, b"<svg")) {
        return svg(data, size).map(DynamicImage::ImageRgba8);
    }
    let mut r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(12000);
    lim.max_image_height = Some(12000);
    lim.max_alloc = Some(256 << 20);
    r.limits(lim);
    r.decode().ok()
}

/// Only as large as needed to fill `w` x `h`.
pub fn shrink(i: DynamicImage, w: u32, h: u32) -> DynamicImage {
    if i.width() > w && i.height() > h { i.resize_to_fill(w, h, imageops::FilterType::Triangle) } else { i }
}

fn find(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn load_image(p: &Path, size: u32) -> Option<DynamicImage> {
    decode(&std::fs::read(p).ok()?, size)
}

pub fn svg(data: &[u8], size: u32) -> Option<RgbaImage> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default()).ok()?;
    let s = tree.size();
    let k = size as f32 / s.width().max(s.height());
    let (w, h) = ((s.width() * k).round().max(1.0) as u32, (s.height() * k).round().max(1.0) as u32);
    let mut pm = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    let px = pm.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    RgbaImage::from_raw(w, h, px.collect())
}

pub fn cover(img: &DynamicImage, w: u32, h: u32) -> RgbaImage {
    let mut base = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]));
    let fitted = img.resize_to_fill(w, h, imageops::FilterType::CatmullRom).into_rgba8();
    imageops::overlay(&mut base, &fitted, 0, 0);
    base
}

/// Puts a picture on the panel the way its view says. `fine` takes more time for smaller pictures.
pub fn place(img: &RgbaImage, view: View, fine: bool) -> RgbaImage {
    let (pw, ph) = PANEL;
    let mut out = RgbaImage::from_pixel(pw, ph, Rgba([0, 0, 0, 255]));
    let (w, h) = (img.width() as f64, img.height() as f64);
    let k = view.zoom * (pw as f64 / w).max(ph as f64 / h);
    let (left, top) = (pw as f64 / 2.0 - view.x * w * k, ph as f64 / 2.0 - view.y * h * k);
    if k == 1.0 || (fine && k < 1.0) {
        let small = (k < 1.0).then(|| imageops::resize(img, (w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32, imageops::FilterType::CatmullRom));
        imageops::overlay(&mut out, small.as_ref().unwrap_or(img), left.round() as i64, top.round() as i64);
        return out;
    }
    // For every column: the pixels left and right of its place and how much the right one counts, of 256.
    let spots = |n: u32, start: f64, size: u32| -> Vec<Option<(usize, usize, u32)>> {
        (0..n).map(|i| {
            let at = (i as f64 + 0.5 - start) / k;
            (at >= 0.0 && at < size as f64).then(|| {
                let p = (at - 0.5).clamp(0.0, size as f64 - 1.0);
                (p as usize, (p as usize + 1).min(size as usize - 1), (p.fract() * 256.0) as u32)
            })
        }).collect()
    };
    let (xs, ys) = (spots(pw, left, img.width()), spots(ph, top, img.height()));
    let row = img.width() as usize * 4;
    for (line, y) in out.chunks_exact_mut(pw as usize * 4).zip(&ys) {
        let Some((y0, y1, fy)) = *y else { continue };
        let (a, b) = (&img.as_raw()[y0 * row..][..row], &img.as_raw()[y1 * row..][..row]);
        for (px, x) in line.chunks_exact_mut(4).zip(&xs) {
            let Some((x0, x1, fx)) = *x else { continue };
            let (a0, a1, b0, b1) = (&a[x0 * 4..][..4], &a[x1 * 4..][..4], &b[x0 * 4..][..4], &b[x1 * 4..][..4]);
            let mix = |c: usize| ((a0[c] as u32 * (256 - fx) + a1[c] as u32 * fx) * (256 - fy) + (b0[c] as u32 * (256 - fx) + b1[c] as u32 * fx) * fy) >> 16;
            let alpha = mix(3);
            for (c, p) in px.iter_mut().take(3).enumerate() {
                *p = if alpha == 255 { mix(c) } else { mix(c) * alpha / 255 } as u8;
            }
        }
    }
    out
}

fn width(s: &str, size: f32) -> f32 {
    let f = FONT.as_scaled(PxScale::from(size));
    let mut prev = None;
    s.chars().map(|c| {
        let g = f.glyph_id(c);
        let k = prev.map_or(0.0, |p| f.kern(p, g));
        prev = Some(g);
        k + f.h_advance(g)
    }).sum()
}

fn fit(s: &str, max: f32, size: f32) -> f32 {
    let w = width(s, size);
    if w > max { (size * max / w).max(7.0) } else { size }
}

/// At most two lines, broken at a space (or where the user put a line break).
fn wrap(s: &str, size: f32, max: f32) -> Vec<String> {
    if let Some((a, b)) = s.split_once('\n') {
        return vec![a.trim().into(), b.replace('\n', " ").trim().into()];
    }
    if width(s, size) <= max || !s.contains(' ') {
        return vec![s.into()];
    }
    s.match_indices(' ')
        .map(|(i, _)| (s[..i].to_string(), s[i + 1..].to_string()))
        .min_by(|a, b| {
            let m = |p: &(String, String)| width(&p.0, size).max(width(&p.1, size));
            m(a).total_cmp(&m(b))
        })
        .map(|(a, b)| vec![a, b])
        .unwrap_or_default()
}

fn text(img: &mut RgbaImage, s: &str, size: f32, y: f32, c: Rgba<u8>, shadow: bool) {
    let x = (img.width() as f32 - width(s, size)) / 2.0;
    if shadow {
        for (dx, dy) in [(1.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (0.0, 2.0)] {
            glyphs(img, s, size, x + dx, y + dy, Rgba([0, 0, 0, 170]));
        }
    }
    glyphs(img, s, size, x, y, c);
}

fn glyphs(img: &mut RgbaImage, s: &str, size: f32, mut x: f32, y: f32, c: Rgba<u8>) {
    let f = FONT.as_scaled(PxScale::from(size));
    let base = y + f.ascent();
    let mut prev = None;
    for ch in s.chars() {
        let id = f.glyph_id(ch);
        x += prev.map_or(0.0, |p| f.kern(p, id));
        prev = Some(id);
        if let Some(o) = FONT.outline_glyph(id.with_scale_and_position(size, ab_glyph::point(x, base))) {
            let b = o.px_bounds();
            o.draw(|gx, gy, a| blend(img, b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32, c, a));
        }
        x += f.h_advance(id);
    }
}

fn blend(img: &mut RgbaImage, x: i32, y: i32, c: Rgba<u8>, cover: f32) {
    if x < 0 || y < 0 || x as u32 >= img.width() || y as u32 >= img.height() {
        return;
    }
    let a = cover.clamp(0.0, 1.0) * c.0[3] as f32 / 255.0;
    let p = img.get_pixel_mut(x as u32, y as u32);
    for i in 0..3 {
        p.0[i] = (p.0[i] as f32 * (1.0 - a) + c.0[i] as f32 * a).round() as u8;
    }
}

fn disc(img: &mut RgbaImage, cx: f32, cy: f32, r: f32, c: Rgba<u8>) {
    rounded(img, cx - r, cy - r, r * 2.0, r * 2.0, c);
}

/// A pill-shaped box.
fn rounded(img: &mut RgbaImage, x: f32, y: f32, w: f32, h: f32, c: Rgba<u8>) {
    let r = w.min(h) / 2.0;
    for py in y.floor() as i32..=(y + h).ceil() as i32 {
        for px in x.floor() as i32..=(x + w).ceil() as i32 {
            let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
            let dx = fx - fx.clamp(x + r, x + w - r);
            let dy = fy - fy.clamp(y + r, y + h - r);
            blend(img, px, py, c, r - (dx * dx + dy * dy).sqrt() + 0.5);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::act;

    fn renderer(n: &str) -> Renderer {
        let d = std::env::temp_dir().join(format!("s10-render-{n}-{}", std::process::id()));
        Renderer::new(Store::new(d).unwrap())
    }

    #[test]
    fn every_catalog_icon_exists() {
        for k in KINDS.values() {
            assert!(ICONS.contains_key(&full_name(&k.icon)), "{}", k.kind);
            assert!(k.icon_on.is_empty() || ICONS.contains_key(&full_name(&k.icon_on)), "{}", k.kind);
        }
    }

    #[test]
    fn tiles_have_device_size_and_fit_one_transfer() {
        let r = renderer("size");
        let t = Tile { title: "A long title here".into(), press: act("mic.mute", serde_json::json!({})), ..Default::default() };
        for i in 0..protocol::TILES {
            let img = r.tile(i, Some(&t), "", &Live { on: true, bar: Some(0.5), ..Default::default() });
            assert_eq!(img.dimensions(), protocol::tile_size(i));
            let j = encode(&img, 9000);
            assert!(j.len() <= 9000 && image::load_from_memory(&j).is_ok());
        }
    }

    #[test]
    fn everything_drawn_fits_every_tile() {
        let r = renderer("art");
        let pic = Pic::new(&DynamicImage::ImageRgba8(RgbaImage::from_pixel(300, 50, Rgba([200, 0, 0, 255]))));
        let mut all: Vec<Live> = (0..=crate::meters::STEPS).map(|i| Live { art: Some(Art::Level(i)), ..Default::default() }).collect();
        all.extend((0..=20).map(|i| Live { art: Some(Art::Moon(i as f32 / 20.0)), ..Default::default() }));
        for n in [0, 1, 2, GRAPH] {
            all.push(Live { art: Some(Art::Graph(vec![100; n])), big: Some("5%".into()), ..Default::default() });
        }
        all.push(Live { art: Some(Art::Hands(11, 59, Some(59))), ..Default::default() });
        for v in [0.0, 0.01, 1.0, 3.0] {
            let l = Live { bar: Some(v), big: Some("Name\n5%".into()), logo: Some(pic.clone()), pic: Some(pic.clone()), ..Default::default() };
            all.extend([Live { ring: true, ..l.clone() }, Live { loud: Some(crate::meters::STEPS), ..l.clone() }, l]);
        }
        for title in ["", "Two\nlines"] {
            for size in [16, 48] {
                let t = Tile { title: title.into(), title_size: size, ..Default::default() };
                for l in &all {
                    for i in [0, protocol::KEYS] {
                        assert_eq!(r.tile(i, Some(&t), "", l).dimensions(), protocol::tile_size(i));
                    }
                }
            }
        }
        // The full moon is bright in the middle, the new moon is dark.
        let mid = |p: f32| r.tile(0, Some(&Tile::default()), "", &Live { art: Some(Art::Moon(p)), ..Default::default() }).get_pixel(56, 56).0[0];
        assert!(mid(0.5) > 200 && mid(0.0) < 100);
        let side = |p: f32, x| r.tile(0, Some(&Tile::default()), "", &Live { art: Some(Art::Moon(p)), ..Default::default() }).get_pixel(x, 56).0[0];
        assert!(side(0.25, 80) > 200 && side(0.25, 30) < 100 && side(0.75, 80) < 100 && side(0.75, 30) > 200);
        assert!(side(0.1, 30) < 100 && side(0.4, 40) > 200 && side(0.6, 70) > 200 && side(0.9, 70) < 100);
    }

    #[test]
    fn moving_pictures_run() {
        let r = renderer("film");
        let mut gif = Vec::new();
        {
            let mut e = image::codecs::gif::GifEncoder::new(&mut gif);
            for c in [10u8, 250] {
                let f = RgbaImage::from_pixel(200, 100, Rgba([c, c, c, 255]));
                e.encode_frame(image::Frame::from_parts(f, 0, 0, image::Delay::from_numer_denom_ms(200, 1))).unwrap();
            }
        }
        let name = format!("file:{}", r.store.add_asset(&gif, "gif").unwrap());
        assert!(r.new_film(&name) && !r.new_film(&name));
        assert_eq!(r.frame(&name, 0), None);
        r.load_film(&name);
        assert_eq!([0, 199, 200, 399, 400].map(|t| r.frame(&name, t)), [Some(0), Some(0), Some(1), Some(1), Some(0)]);
        let t = Tile { icon: name, ..Default::default() };
        let at = |f| r.tile(0, Some(&t), "", &Live { frame: Some(f), ..Default::default() }).get_pixel(56, 56).0[0];
        assert!(at(0) < 60 && at(1) > 200);
    }

    #[test]
    fn state_changes_the_picture() {
        let r = renderer("state");
        let t = Tile { press: act("mic.mute", serde_json::json!({})), ..Default::default() };
        let off = r.tile(0, Some(&t), "", &Live::default());
        let on = r.tile(0, Some(&t), "", &Live { on: true, ..Default::default() });
        assert!(off != on);
    }

    #[test]
    fn wallpaper_is_sliced_across_tiles() {
        let r = renderer("wall");
        // Left half red, right half blue.
        let img = RgbaImage::from_fn(800, 480, |x, _| if x < 400 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 0, 255, 255]) });
        let name = format!("file:{}", r.store.add_asset(&png(&img), "png").unwrap());
        assert_eq!(r.tile(0, None, &name, &Live::default()).get_pixel(5, 5).0, [255, 0, 0, 255]);
        assert_eq!(r.tile(4, None, &name, &Live::default()).get_pixel(5, 5).0, [0, 0, 255, 255]);
        assert_eq!(r.tile(13, None, &name, &Live::default()).get_pixel(5, 5).0, [0, 0, 255, 255]);
    }

    #[test]
    fn views_move_and_zoom() {
        assert_eq!(cut_view("view:0,1,2|file:a.png"), ("view:0,1,2|", "file:a.png"));
        assert_eq!(cut_view("url:https://a.b/x|y"), ("", "url:https://a.b/x|y"));
        assert_eq!(View::of("view:0.25,7,99|url:x"), View { x: 0.25, y: 1.0, zoom: 20.0 });
        assert_eq!([View::of("view:NaN,1,1|x"), View::of("view:1|x"), View::of("file:x")], [View::default(); 3]);
        // Each pixel tells where it is.
        let img = RgbaImage::from_fn(1600, 480, |x, y| Rgba([(x / 8) as u8, (y / 2) as u8, 0, 255]));
        let at = |i: &RgbaImage, x, y| { let p = i.get_pixel(x, y).0; (p[0] as i32, p[1] as i32) };
        let near = |a: (i32, i32), b: (i32, i32)| assert!((a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1, "{a:?} {b:?}");
        for fine in [false, true] {
            let left = place(&img, View { x: 0.25, y: 0.5, zoom: 1.0 }, fine);
            near(at(&left, 0, 0), (0, 0));
            near(at(&left, 799, 479), (99, 239));
            let close = place(&img, View { x: 0.75, y: 0.5, zoom: 2.0 }, fine);
            near(at(&close, 400, 240), (150, 120));
            near(at(&close, 0, 0), (125, 60));
            // All of it, with black above and below.
            let all = place(&img, View { x: 0.5, y: 0.5, zoom: 0.5 }, fine);
            near(at(&all, 799, 240), (199, 120));
            assert_eq!(all.get_pixel(400, 118).0, [0, 0, 0, 255]);
            assert!(all.get_pixel(400, 130).0[0] > 90 && all.get_pixel(400, 362).0[0] == 0);
        }
        let r = renderer("view");
        let name = r.store.add_asset(&png(&img), "png").unwrap();
        let p = r.panel(&format!("view:0.25,0.5,1|file:{name}")).unwrap();
        near(at(&p, 0, 0), (0, 0));
        near(at(&r.panel(&format!("file:{name}")).unwrap(), 0, 0), (50, 0));
        assert_eq!(r.whole(&format!("view:0.25,0.5,1|file:{name}"), 0).unwrap().dimensions(), (1600, 480));
    }

    #[test]
    #[ignore = "measures time"]
    fn view_speed() {
        let img = RgbaImage::from_pixel(854, 480, Rgba([9, 99, 200, 255]));
        for zoom in [1.0, 1.7, 0.8] {
            let t = std::time::Instant::now();
            for _ in 0..50 { place(&img, View { x: 0.4, y: 0.5, zoom }, false); }
            eprintln!("{zoom}: {:?}", t.elapsed() / 50);
        }
    }

    #[test]
    fn boot_pictures_from_any_source_pass_validation() {
        for (w, h) in [(100, 900), (1920, 1080), (1, 1)] {
            let noisy = RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 7) as u8, (y * 13) as u8, (x * y) as u8, 255]));
            let j = encode(&cover(&DynamicImage::ImageRgba8(noisy), 800, 480), protocol::MAX_BOOT_IMAGE);
            protocol::boot_image(&j).unwrap();
        }
    }

    #[test]
    fn rejects_broken_pictures() {
        assert!(decode(b"", 64).is_none());
        assert!(decode(b"<svg", 64).is_none());
        assert!(decode(&[0x89, b'P', b'N', b'G'], 64).is_none());
    }
}
