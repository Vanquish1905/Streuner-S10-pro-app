//! Website logos.

use std::time::Duration;
use ureq::Agent;

pub fn agent(secs: u64) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .user_agent("Mozilla/5.0 (compatible; S10Studio)")
        .build()
        .into()
}

/// Adds https:// when the user typed only "youtube.com". Refuses everything that is not a website.
pub fn normalize(url: &str) -> Result<String, String> {
    let u = url.trim();
    if u.is_empty() || u.contains(char::is_whitespace) {
        return Err("Please enter a website address".into());
    }
    let low = u.to_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        return Ok(u.into());
    }
    if low.contains("://") {
        return Err("Only http and https addresses can be opened here".into());
    }
    let local = low.starts_with("localhost") || low.split([':', '/']).next().is_some_and(|h| h.parse::<std::net::IpAddr>().is_ok());
    Ok(format!("{}://{u}", if local { "http" } else { "https" }))
}

fn origin(url: &str) -> &str {
    let start = url.find("://").map_or(0, |i| i + 3);
    url[start..].find(['/', '?', '#']).map_or(url, |i| &url[..start + i])
}

fn absolute(base: &str, href: &str) -> String {
    let org = origin(base);
    if href.contains("://") {
        href.into()
    } else if let Some(r) = href.strip_prefix("//") {
        format!("{}://{r}", base.split("://").next().unwrap_or("https"))
    } else if href.starts_with('/') {
        format!("{org}{href}")
    } else {
        let path = base[org.len()..].split(['?', '#']).next().unwrap_or("");
        let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
        format!("{org}{dir}{href}")
    }
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = low[at..].find(name) {
        let s = at + i;
        at = s + name.len();
        let before = low.as_bytes().get(s.wrapping_sub(1)).copied().unwrap_or(b' ');
        let rest = tag[at..].trim_start();
        if !(before.is_ascii_whitespace() || before == b'"' || before == b'\'') || !rest.starts_with('=') {
            continue;
        }
        let v = rest[1..].trim_start();
        let v = match v.chars().next()? {
            q @ ('"' | '\'') => v[1..].split(q).next()?,
            _ => v.split(|c: char| c.is_whitespace() || c == '>').next()?,
        };
        return Some(v.replace("&amp;", "&"));
    }
    None
}

/// Icon addresses of a page, best first.
fn icons(html: &str, base: &str) -> Vec<String> {
    let low = html.to_ascii_lowercase();
    let mut found = Vec::new();
    for (i, _) in low.match_indices("<link") {
        let tag = &html[i..i + low[i..].find('>').unwrap_or(low.len() - i)];
        let rel = attr(tag, "rel").unwrap_or_default().to_lowercase();
        if !rel.contains("icon") || rel.contains("mask-icon") {
            continue;
        }
        let Some(href) = attr(tag, "href").filter(|h| !h.is_empty() && !h.starts_with("data:")) else { continue };
        let size = attr(tag, "sizes")
            .and_then(|s| s.to_lowercase().split(['x', ' ']).next()?.parse::<i32>().ok())
            .unwrap_or(if rel.contains("apple") { 180 } else if href.contains(".svg") { 160 } else { 32 });
        // Around 200 pixels is ideal; huge ones only take longer.
        found.push((if size > 512 { 100 } else { size }, absolute(base, &href)));
    }
    found.sort_by_key(|f| -f.0);
    let mut v: Vec<String> = found.into_iter().map(|f| f.1).collect();
    let org = origin(base);
    v.push(format!("{org}/apple-touch-icon.png"));
    v.push(format!("{org}/favicon.ico"));
    v
}

/// The website's logo as PNG.
pub fn favicon(url: &str) -> Result<Vec<u8>, String> {
    let url = normalize(url)?;
    let a = agent(8);
    let mut base = url.clone();
    let mut html = String::new();
    if let Ok(mut r) = a.get(&url).call() {
        use ureq::ResponseExt;
        base = r.get_uri().to_string();
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(r.body_mut().as_reader(), 1 << 20), &mut buf);
        html = String::from_utf8_lossy(&buf).into_owned();
    }
    let mut best: Option<image::DynamicImage> = None;
    for u in icons(&html, &base).into_iter().take(6) {
        let Ok(mut r) = a.get(&u).call() else { continue };
        let Ok(data) = r.body_mut().with_config().limit(4 << 20).read_to_vec() else { continue };
        let Some(img) = crate::render::decode(&data, 192) else { continue };
        let good = img.width() >= 96;
        if best.as_ref().is_none_or(|b| img.width() > b.width()) {
            best = Some(img);
        }
        if good {
            break;
        }
    }
    let img = best.ok_or("This website has no logo that can be used")?;
    let img = if img.width().max(img.height()) > 256 { img.thumbnail(256, 256) } else { img };
    Ok(crate::render::png(&img.into_rgba8()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(normalize(" youtube.com/x ").unwrap(), "https://youtube.com/x");
        assert_eq!(normalize("localhost:8123").unwrap(), "http://localhost:8123");
        assert_eq!(normalize("192.168.1.5:80/a").unwrap(), "http://192.168.1.5:80/a");
        assert!(normalize("file:///etc/passwd").is_err());
        assert!(normalize("").is_err());
        assert_eq!(absolute("https://a.b/c/d?x", "i.png"), "https://a.b/c/i.png");
        assert_eq!(absolute("https://a.b", "/i.png"), "https://a.b/i.png");
        assert_eq!(absolute("https://a.b/c", "//cdn.x/i.png"), "https://cdn.x/i.png");
    }

    #[test]
    fn picks_the_best_icon() {
        let html = r#"<LINK rel="shortcut icon" href=/small.ico><link rel='icon' sizes="192x192" href='/big.png?a=1&amp;b=2'>
            <link rel="mask-icon" href="/mask.svg"><link rel="stylesheet" href="/x.css"><link rel="icon" href="data:abc">"#;
        let v = icons(html, "https://site.org/page");
        assert_eq!(v[0], "https://site.org/big.png?a=1&b=2");
        assert_eq!(v[1], "https://site.org/small.ico");
        assert_eq!(v.len(), 4);
        icons("<link rel=icon", "https://ü.de/"); // must not panic on broken pages
    }

    #[test]
    fn downloads_a_logo() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut b = [0; 2048];
                let n = s.read(&mut b).unwrap();
                let body = if b[..n].starts_with(b"GET /i.png") {
                    crate::render::png(&image::RgbaImage::from_pixel(600, 600, image::Rgba([9, 8, 7, 255])))
                } else {
                    b"<link rel=icon sizes=128x128 href=i.png>".to_vec()
                };
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        let png = favicon(&format!("http://{addr}/")).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().width(), 256);
    }
}
