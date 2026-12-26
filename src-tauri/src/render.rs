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
    config::{Store, Tile},
    protocol::{self, PANEL},
};

static FONT: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../assets/Inter-SemiBold.otf")).expect("bundled font")
});

pub static ICONS_GZ: &[u8] = include_bytes!("../assets/icons.json.gz");
static ICONS: LazyLock<HashMap<String, (String, String)>> = LazyLock::new(|| {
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
}

impl Renderer {
    pub fn new(store: Store) -> Self {
        Self { store, cache: Default::default(), panels: Default::default() }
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
        let file = name.strip_prefix("file:")?;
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
            .and_then(|p| load_image(&p, PANEL.0))
            .map(|i| Arc::new(cover(&i, PANEL.0, PANEL.1)));
        c.insert(name.into(), img.clone());
        img
    }

    pub fn forget_pictures(&self) {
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

        let title = t.title.trim();
        let title_h = if title.is_empty() { 0 } else { self.title_height(t, w) };
        let area_h = h as i64 - title_h as i64 - if live.bar.is_some() { 12 } else { 0 };
        let area_y = if t.title_pos == "top" { title_h as i64 } else { 0 };

        if let Some(big) = &live.big {
            let small = live.icon.as_ref().and_then(|n| self.icon(n, area_h.clamp(20, 90) as u32 * 2 / 5, tint));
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
            let max = max.min(area_h as f32 / lines.len().max(1) as f32 / 1.12);
            let size = lines.iter().map(|l| fit(l, w as f32 - 12.0, max)).fold(max, f32::min);
            let lh = size * 1.12;
            let mut y = area_y as f32 + (area_h as f32 - lh * lines.len() as f32) / 2.0;
            for l in lines {
                text(&mut img, l, size, y, if live.on { on_color } else { tint }, wall.is_some());
                y += lh;
            }
        } else if !name.is_empty() {
            let photo = name.starts_with("file:");
            let base = match (title_h > 0, photo) {
                _ if t.title_pos == "middle" => 100.0,
                (true, true) => 68.0,
                (true, false) => 54.0,
                (false, true) => 92.0,
                (false, false) => 68.0,
            };
            let size = (base * t.icon_scale.clamp(20, 250) as f32 / 100.0) as u32;
            if let Some(ic) = self.icon(&name, size, tint) {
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
        if let Some(v) = live.bar {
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
                text(&mut img, l, size, y, c, wall.is_some() || t.title_pos == "middle");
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
pub fn encode(img: &RgbaImage, max: usize) -> Vec<u8> {
    let rgb = DynamicImage::ImageRgba8(imageops::rotate180(img)).into_rgb8();
    let mut out = Vec::new();
    for q in [92, 85, 75, 60, 40, 20] {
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
