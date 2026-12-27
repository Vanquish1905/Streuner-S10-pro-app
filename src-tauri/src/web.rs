//! Website logos.

use base64::Engine as _;
use std::time::{Duration, Instant};
use ureq::Agent;

pub fn agent(secs: u64) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .user_agent("Mozilla/5.0 (compatible; S10Studio)")
        // Trust what the system trusts: virus scanners and companies often add a certificate of their own.
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// Many sites answer only to something that looks like a normal browser.
const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";

fn load(a: &Agent, url: &str, accept: &str, limit: u64) -> Option<(String, Vec<u8>)> {
    use ureq::ResponseExt;
    let ask = || a.get(url).header("User-Agent", BROWSER).header("Accept", accept).header("Accept-Language", "en,*;q=0.5").call();
    // Some sites stumble now and then.
    let mut r = ask().or_else(|e| if matches!(e, ureq::Error::StatusCode(401 | 403 | 404 | 410)) { Err(e) } else { ask() }).ok()?;
    let from = r.get_uri().to_string();
    let mut buf = Vec::new();
    let _ = std::io::Read::read_to_end(&mut std::io::Read::take(r.body_mut().as_reader(), limit), &mut buf);
    Some((from, buf))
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
    if href.contains("://") || href.starts_with("data:") {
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
        let Some(href) = attr(tag, "href").filter(|h| !h.trim().is_empty()) else { continue };
        let size = attr(tag, "sizes")
            .and_then(|s| s.to_lowercase().split(['x', ' ']).next()?.parse::<i32>().ok())
            .unwrap_or(if rel.contains("apple") { 180 } else if href.contains(".svg") { 160 } else { 32 });
        // Around 200 pixels is ideal; huge ones only take longer.
        found.push((if size > 512 { 100 } else { size }, absolute(base, href.trim())));
    }
    found.sort_by_key(|f| -f.0);
    let mut v: Vec<String> = found.into_iter().map(|f| f.1).collect();
    let org = origin(base);
    for name in ["apple-touch-icon.png", "favicon.ico", "apple-touch-icon-precomposed.png", "favicon.svg", "favicon.png"] {
        v.push(format!("{org}/{name}"));
    }
    v
}

/// Where the page's app description is; it often lists the best logos.
fn manifest(html: &str, base: &str) -> Option<String> {
    let low = html.to_ascii_lowercase();
    low.match_indices("<link").find_map(|(i, _)| {
        let tag = &html[i..i + low[i..].find('>').unwrap_or(low.len() - i)];
        attr(tag, "rel").filter(|r| r.eq_ignore_ascii_case("manifest"))?;
        Some(absolute(base, attr(tag, "href")?.trim()))
    })
}

fn manifest_icons(json: &[u8], base: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_slice(json).unwrap_or_default();
    let mut found: Vec<(i32, String)> = v["icons"].as_array().into_iter().flatten().filter_map(|i| {
        if i["purpose"].as_str().is_some_and(|p| p.contains("monochrome")) {
            return None;
        }
        let size = i["sizes"].as_str().and_then(|s| s.split(['x', ' ']).next()?.parse().ok()).unwrap_or(150);
        Some((if size > 512 { 100 } else { size }, absolute(base, i["src"].as_str()?)))
    }).collect();
    found.sort_by_key(|f| -f.0);
    found.into_iter().map(|f| f.1).take(2).collect()
}

fn inline(data: &str) -> Option<Vec<u8>> {
    let (head, body) = data.strip_prefix("data:")?.split_once(',')?;
    let mut out = Vec::new();
    let mut b = body.bytes();
    while let Some(c) = b.next() {
        match c {
            b'%' => {
                let hex = [b.next()?, b.next()?];
                out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
            }
            c => out.push(c),
        }
    }
    if head.ends_with(";base64") {
        out.retain(|c| !c.is_ascii_whitespace());
        return base64::engine::general_purpose::STANDARD.decode(out).ok();
    }
    Some(out)
}

pub fn host(url: &str) -> &str {
    let h = origin(url).split("://").nth(1).unwrap_or("");
    let h = h.rsplit('@').next().unwrap_or(h);
    if h.starts_with('[') { h } else { h.split(':').next().unwrap_or(h) }
}

/// Whether a host is on the internet and not at home.
fn public(host: &str) -> bool {
    let end = host.rsplit('.').next().unwrap_or("").to_lowercase();
    host.contains('.') && !host.starts_with('[') && host.parse::<std::net::IpAddr>().is_err()
        && !["local", "lan", "home", "internal", "localhost", "box", "test", "arpa", "intranet", "corp", "onion"].contains(&end.as_str())
}

/// The symbol of a known brand, for sites that can't be reached.
pub fn brand(url: &str) -> Option<String> {
    let url = normalize(url).ok()?;
    let h = host(&url).to_lowercase();
    let mut parts: Vec<&str> = h.split('.').collect();
    parts.pop()?;
    // The "co" of "amazon.co.uk" is no name.
    if parts.len() > 1 && parts.last().is_some_and(|p| ["co", "com", "org", "net", "ac", "gov"].contains(p)) {
        parts.pop();
    }
    let name = format!("brand:{}", parts.last()?.replace('-', ""));
    crate::render::ICONS.contains_key(&name).then_some(name)
}

/// The best logo out of several places. Stops at the first one that is big enough.
fn best_of(a: &Agent, urls: impl IntoIterator<Item = String>, best: &mut Option<image::DynamicImage>, end: Instant) -> bool {
    for u in urls {
        if Instant::now() > end {
            return false;
        }
        let data = if u.starts_with("data:") { inline(&u) } else { load(a, &u, "image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5", 4 << 20).map(|r| r.1) };
        // Nothing to see in a picture without any visible point, as some sites use to have no logo.
        let Some(img) = data.and_then(|d| crate::render::decode(&d, 192)).filter(|i| i.width() > 1 && i.to_rgba8().pixels().any(|p| p.0[3] > 20)) else { continue };
        let good = img.width() >= 96;
        if best.as_ref().is_none_or(|b| img.width() > b.width()) {
            *best = Some(img);
        }
        if good {
            return true;
        }
    }
    false
}

/// The website's logo as PNG.
pub fn favicon(url: &str) -> Result<Vec<u8>, String> {
    let url = normalize(url)?;
    let a = agent(8);
    let end = Instant::now() + Duration::from_secs(25);
    let mut best = None;
    let mut done = false;
    // Some pages need a login or don't exist any more, but the start page still has the logo.
    let start = format!("{}/", origin(&url));
    let mut pages = vec![url.clone(), start];
    pages.dedup_by(|b, a| a.trim_end_matches('/') == b.trim_end_matches('/'));
    for page in pages {
        if done || best.is_some() {
            break;
        }
        let (base, html) = load(&a, &page, "text/html,application/xhtml+xml,*/*;q=0.8", 2 << 20).unwrap_or((page, vec![]));
        let html = String::from_utf8_lossy(&html);
        let mut list = icons(&html, &base);
        if let Some((from, json)) = manifest(&html, &base).and_then(|m| load(&a, &m, "*/*", 1 << 20)) {
            let more = manifest_icons(&json, &from);
            // After the page's own first choice, before its small ones.
            let at = list.len().min(1);
            list.splice(at..at, more);
        }
        let mut seen = std::collections::HashSet::new();
        list.retain(|u| seen.insert(u.clone()));
        done = best_of(&a, list.into_iter().take(9), &mut best, end);
    }
    let h = host(&url);
    if best.as_ref().is_none_or(|b| b.width() < 48) && public(h) {
        // Sites that block programs: these services know the logos of nearly all of them.
        let end = Instant::now() + Duration::from_secs(10);
        best_of(&a, [
            format!("https://icons.duckduckgo.com/ip3/{h}.ico"),
            format!("https://www.google.com/s2/favicons?domain={h}&sz=128"),
        ], &mut best, end);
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
        assert_eq!(v[1..3], ["https://site.org/small.ico", "data:abc"]);
        assert_eq!(v.len(), 8);
        icons("<link rel=icon", "https://ü.de/"); // must not panic on broken pages
    }

    #[test]
    fn logos_in_unusual_places() {
        assert_eq!(manifest("<link rel=\"manifest\" href=\"/m.json\">", "https://a.b/c").unwrap(), "https://a.b/m.json");
        let m = br#"{"icons":[{"src":"s.png","sizes":"48x48"},{"src":"b.png","sizes":"192x192"},{"src":"m.png","sizes":"512x512","purpose":"monochrome"}]}"#;
        assert_eq!(manifest_icons(m, "https://a.b/x/m.json"), ["https://a.b/x/b.png", "https://a.b/x/s.png"]);
        assert_eq!(inline("data:image/png;base64,aGk=").unwrap(), b"hi");
        assert_eq!(inline("data:image/svg+xml,%3Csvg a='b'/>").unwrap(), b"<svg a='b'/>");
        assert!(inline("data:image/png;base64,%%").is_none());
        assert_eq!(host("https://me@a.b:80/x"), "a.b");
        assert!(public("a.example.com") && !public("192.168.1.2") && !public("nas.local") && !public("router") && !public("[::1]"));
        assert_eq!(brand("https://www.youtube.com/x").as_deref(), Some("brand:youtube"));
        assert_eq!(brand("github.com").as_deref(), Some("brand:github"));
        assert_eq!(brand("nothing-like-this.co.uk"), None);
    }

    #[test]
    #[ignore = "needs the internet"]
    fn real_logos() {
        for u in std::env::var("SITES").unwrap().split(' ') {
            let t = Instant::now();
            match favicon(u) {
                Ok(p) => eprintln!("{u}: {}px {:?}", image::load_from_memory(&p).unwrap().width(), t.elapsed()),
                Err(e) => eprintln!("{u}: {e} {:?} brand {:?}", t.elapsed(), brand(u)),
            }
        }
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
