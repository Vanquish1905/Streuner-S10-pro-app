//! Wire protocol of the Streonor S10 Pro (AKP05 / Mirabox N4 family).
//!
//! Pure functions only: nothing here touches USB, so everything is unit-tested.
//! Every output report is 1 report-id byte (0) + 1024 bytes.

pub const PACKET: usize = 1024;
pub const REPORT: usize = PACKET + 1;
pub const USAGE_PAGE: u16 = 0xffa0;
pub const USAGE: u16 = 1;

pub const KEYS: usize = 10;
pub const STRIP: usize = 4;
pub const TILES: usize = KEYS + STRIP;

pub const KEY_SIZE: (u32, u32) = (112, 112);
pub const STRIP_SIZE: (u32, u32) = (176, 112);
/// Full panel, also the only size the boot image may have.
pub const PANEL: (u32, u32) = (800, 480);
/// The firmware buffers header + payload in 512 KiB.
pub const MAX_BOOT_IMAGE: usize = 500 * 1024;

/// (vid, pid, name). The first entry is the device this app is made for; the others
/// are the same board sold under other names.
pub const DEVICES: &[(u16, u16, &str)] = &[
    (0x1500, 0x3007, "Streonor S10 Pro"),
    (0x1500, 0x3002, "Soomfon CN003"),
    (0x0300, 0x3004, "Ajazz AKP05E"),
    (0x0300, 0x3006, "Ajazz AKP05"),
    (0x0300, 0x3013, "Ajazz AKP05E Pro"),
    (0x0300, 0x3014, "Ajazz AKP05CN Pro"),
    (0x6602, 0x1001, "Mirabox N4"),
    (0x6603, 0x1007, "Mirabox N4E"),
    (0x5548, 0x1008, "Mirabox N4 Pro"),
    (0x5548, 0x1021, "Mirabox N4 Pro E"),
    (0x5548, 0x1004, "VSDinside N4"),
    (0x5548, 0x1023, "VSDinside N4 Pro"),
    (0x0b00, 0x1003, "Mars Gaming MSD-PRO"),
    (0x0200, 0x3001, "Redragon SS552"),
];

pub fn device_name(vid: u16, pid: u16) -> Option<&'static str> {
    DEVICES.iter().find(|d| d.0 == vid && d.1 == pid).map(|d| d.2)
}

/// Physical input, already translated to positions as the user sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Input {
    /// 0..=9, left to right, top to bottom.
    Key { i: usize, down: bool },
    /// Knob 0..=3, +1 clockwise.
    Turn { i: usize, dir: i8 },
    Push { i: usize, down: bool },
    /// Tap on touch strip segment 0..=3.
    Touch { i: usize },
    Swipe { right: bool },
}

pub fn decode(report: &[u8]) -> Option<Input> {
    // Some hidapi backends keep the leading report id.
    let r = if report.first() == Some(&0) { &report[1..] } else { report };
    if r.len() < 11 || &r[..3] != b"ACK" || &r[5..7] != b"OK" {
        return None;
    }
    let (code, state) = (r[9], r[10]);
    let down = state == 1;
    Some(match code {
        1..=10 if state <= 1 => Input::Key { i: code as usize - 1, down },
        0xa0 | 0xa1 => turn(0, code),
        0x50 | 0x51 => turn(1, code),
        0x90 | 0x91 => turn(2, code),
        0x70 | 0x71 => turn(3, code),
        0x37 => Input::Push { i: 0, down },
        0x35 => Input::Push { i: 1, down },
        0x33 => Input::Push { i: 2, down },
        0x36 => Input::Push { i: 3, down },
        // The strip reports a press/release pair; the release is the tap.
        0x40..=0x43 if !down => Input::Touch { i: code as usize - 0x40 },
        0x38 if !down => Input::Swipe { right: false },
        0x39 => Input::Swipe { right: true },
        _ => return None,
    })
}

fn turn(i: usize, code: u8) -> Input {
    Input::Turn { i, dir: if code & 1 == 1 { 1 } else { -1 } }
}

/// Image slot of a tile: 0..=9 are keys, 10..=13 the strip segments.
pub fn slot(tile: usize) -> u8 {
    match tile {
        0..=4 => 11 + tile as u8,
        5..=9 => 1 + tile as u8,
        _ => (tile - KEYS) as u8 + 1,
    }
}

pub fn tile_size(tile: usize) -> (u32, u32) {
    if tile < KEYS { KEY_SIZE } else { STRIP_SIZE }
}

/// Position of a tile on the 800x480 panel, used to slice full-device pictures.
pub fn tile_origin(tile: usize) -> (u32, u32) {
    if tile < KEYS {
        (7 + 169 * (tile as u32 % 5), 5 + 174 * (tile as u32 / 5))
    } else {
        (6 + 204 * (tile as u32 - KEYS as u32), 353)
    }
}

pub type Packet = Vec<u8>;

fn cmd(body: &[u8]) -> Packet {
    let mut p = Vec::with_capacity(REPORT);
    p.extend_from_slice(b"\0CRT\0\0");
    p.extend_from_slice(body);
    debug_assert!(p.len() <= REPORT);
    p.resize(REPORT, 0);
    p
}

fn payload(out: &mut Vec<Packet>, data: &[u8]) {
    for chunk in data.chunks(PACKET) {
        let mut p = Vec::with_capacity(REPORT);
        p.push(0);
        p.extend_from_slice(chunk);
        p.resize(REPORT, 0);
        out.push(p);
    }
}

pub fn wake() -> Packet { cmd(b"DIS") }
pub fn sleep() -> Packet { cmd(b"HAN") }
pub fn heartbeat() -> Packet { cmd(b"CONNECT") }
pub fn flush() -> Packet { cmd(b"STP") }
pub fn clear_all() -> Packet { cmd(b"CLE\0\0\0\xff") }
/// Ends the session: the device goes back to its own boot picture.
pub fn disconnect() -> Packet { cmd(b"CLE\0\0DC") }
pub fn brightness(pct: u8) -> Packet { cmd(&[b'L', b'I', b'G', 0, 0, pct.min(100)]) }
pub fn led_brightness(pct: u8) -> Packet {
    cmd(&[b'L', b'B', b'L', b'I', b'G', pct.min(100)])
}
pub fn led_color([r, g, b]: [u8; 3]) -> Packet {
    let mut body = b"SETLB".to_vec();
    for _ in 0..STRIP {
        body.extend_from_slice(&[r, g, b]);
    }
    cmd(&body)
}

pub fn image(tile: usize, jpeg: &[u8]) -> Vec<Packet> {
    let len = (jpeg.len().min(u16::MAX as usize) as u16).to_be_bytes();
    let mut out = vec![cmd(&[b'B', b'A', b'T', 0, 0, len[0], len[1], slot(tile)])];
    payload(&mut out, jpeg);
    out
}

/// Temporary full-panel picture (RAM only). Only "Pro" firmwares draw it.
pub fn background(jpeg: &[u8]) -> Vec<Packet> {
    let mut body = b"BGPIC".to_vec();
    body.extend_from_slice(&(jpeg.len() as u32).to_be_bytes());
    for v in [0u16, 0, PANEL.0 as u16, PANEL.1 as u16] {
        body.extend_from_slice(&v.to_be_bytes());
    }
    body.extend_from_slice(&[0, 0]);
    let mut out = vec![cmd(&body)];
    payload(&mut out, jpeg);
    out.push(flush());
    out
}
pub fn clear_background() -> Packet { cmd(b"BGCLE\x03\0") }

/// Permanent boot picture, stored in the device's flash. The device may stop working
/// if it is fed something it cannot decode, so this refuses everything that is not a
/// complete baseline JPEG of exactly the panel size.
pub fn boot_image(jpeg: &[u8]) -> Result<Vec<Packet>, String> {
    if jpeg.len() > MAX_BOOT_IMAGE {
        return Err(format!("boot picture is too large ({} KB)", jpeg.len() / 1024));
    }
    match jpeg_info(jpeg) {
        Some((true, w, h)) if (w, h) == PANEL => {}
        Some((false, ..)) => return Err("boot picture must be a baseline JPEG".into()),
        Some((_, w, h)) => return Err(format!("boot picture must be 800x480, got {w}x{h}")),
        None => return Err("boot picture is not a complete JPEG".into()),
    }
    let mut body = b"LOG".to_vec();
    body.extend_from_slice(&(jpeg.len() as u32).to_be_bytes());
    body.push(1);
    let mut out = vec![cmd(&body)];
    payload(&mut out, jpeg);
    out.push(flush());
    Ok(out)
}

/// (is baseline, width, height) of a JPEG that starts and ends properly.
fn jpeg_info(d: &[u8]) -> Option<(bool, u32, u32)> {
    if d.len() < 4 || d[..2] != [0xff, 0xd8] || d[d.len() - 2..] != [0xff, 0xd9] {
        return None;
    }
    let mut i = 2;
    while i + 9 < d.len() && d[i] == 0xff {
        let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        match d[i + 1] {
            m @ (0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) => {
                let h = u16::from_be_bytes([d[i + 5], d[i + 6]]) as u32;
                let w = u16::from_be_bytes([d[i + 7], d[i + 8]]) as u32;
                return Some((m == 0xc0, w, h));
            }
            _ => i += 2 + len,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(code: u8, state: u8) -> Vec<u8> {
        let mut r = b"ACK\0\0OK\0\0".to_vec();
        r.extend_from_slice(&[code, state]);
        r.resize(512, 0);
        r
    }

    #[test]
    fn decodes_every_control() {
        for i in 0..10 {
            assert_eq!(decode(&report(i as u8 + 1, 1)), Some(Input::Key { i, down: true }));
            assert_eq!(decode(&report(i as u8 + 1, 0)), Some(Input::Key { i, down: false }));
        }
        for (i, base) in [0xa0, 0x50, 0x90, 0x70].into_iter().enumerate() {
            assert_eq!(decode(&report(base, 0)), Some(Input::Turn { i, dir: -1 }));
            assert_eq!(decode(&report(base + 1, 0)), Some(Input::Turn { i, dir: 1 }));
        }
        for (i, c) in [0x37, 0x35, 0x33, 0x36].into_iter().enumerate() {
            assert_eq!(decode(&report(c, 1)), Some(Input::Push { i, down: true }));
        }
        assert_eq!(decode(&report(0x42, 0)), Some(Input::Touch { i: 2 }));
        assert_eq!(decode(&report(0x42, 1)), None, "press half of a tap must not fire");
        assert_eq!(decode(&report(0x38, 0)), Some(Input::Swipe { right: false }));
        assert_eq!(decode(&report(0x39, 0)), Some(Input::Swipe { right: true }));
        let mut with_id = vec![0];
        with_id.extend(report(1, 1));
        assert_eq!(decode(&with_id), Some(Input::Key { i: 0, down: true }));
    }

    #[test]
    fn ignores_garbage() {
        assert_eq!(decode(&[]), None);
        assert_eq!(decode(&[0; 512]), None);
        assert_eq!(decode(b"ACK"), None);
        assert_eq!(decode(&report(0xee, 1)), None);
    }

    #[test]
    fn slots_are_unique_and_valid() {
        let s: Vec<u8> = (0..TILES).map(slot).collect();
        assert_eq!(s, [11, 12, 13, 14, 15, 6, 7, 8, 9, 10, 1, 2, 3, 4]);
    }

    #[test]
    fn tiles_fit_the_panel_without_overlap() {
        let r = |t| {
            let (x, y) = tile_origin(t);
            let (w, h) = tile_size(t);
            (x, y, x + w, y + h)
        };
        for a in 0..TILES {
            let (ax, ay, ax2, ay2) = r(a);
            assert!(ax2 <= PANEL.0 && ay2 <= PANEL.1);
            for b in 0..a {
                let (bx, by, bx2, by2) = r(b);
                assert!(ax >= bx2 || bx >= ax2 || ay >= by2 || by >= ay2, "{a} overlaps {b}");
            }
        }
    }

    #[test]
    fn image_packets() {
        let p = image(0, &[7; 1500]);
        assert_eq!(p.len(), 3);
        assert!(p.iter().all(|p| p.len() == REPORT && p[0] == 0));
        assert_eq!(&p[0][..14], b"\0CRT\0\0BAT\0\0\x05\xdc\x0b");
        assert_eq!(p[2][476], 7);
        assert_eq!(p[2][477], 0);
        assert_eq!(&brightness(150)[..12], b"\0CRT\0\0LIG\0\0\x64");
    }

    #[test]
    fn boot_image_is_strictly_validated() {
        use image::{codecs::jpeg::JpegEncoder, RgbImage};
        let enc = |w, h| {
            let mut v = vec![];
            JpegEncoder::new_with_quality(&mut v, 90).encode_image(&RgbImage::new(w, h)).unwrap();
            v
        };
        let good = enc(800, 480);
        let p = boot_image(&good).unwrap();
        let mut head = b"\0CRT\0\0LOG".to_vec();
        head.extend((good.len() as u32).to_be_bytes());
        head.push(1);
        assert_eq!(&p[0][..14], &head[..]);
        assert_eq!(p.len(), 2 + good.len().div_ceil(PACKET));
        assert!(boot_image(&enc(480, 800)).is_err());
        assert!(boot_image(&good[..good.len() - 5]).is_err());
        assert!(boot_image(b"\x89PNG").is_err());
        assert!(boot_image(&vec![0; MAX_BOOT_IMAGE + 1]).is_err());
        let mut progressive = good.clone();
        let at = progressive.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        progressive[at + 1] = 0xc2;
        assert!(boot_image(&progressive).is_err());
    }
}
