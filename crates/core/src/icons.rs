//! Item images from EVE's image server (and website icons for the hub's links), loaded on
//! background threads and cached on disk. Cache file names match the Python version, so an
//! existing icon cache is reused.

use crate::gamedata::{Entry, USER_AGENT};
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Condvar, Mutex};

/// Newest requests first, so what's on screen now loads before cards you scrolled past.
type JobStack = Arc<(Mutex<Vec<Job>>, Condvar)>;

const WORKERS: usize = 6;

enum Slot {
    Loading,
    Ready(TextureHandle),
    Failed,
}

struct Job {
    key: String,
    url: String,
    path: PathBuf,
    /// `url` is a website's origin: find its icon (favicon.ico, or the page's `<link rel="icon">`).
    favicon: bool,
}

/// A site that had no usable icon isn't asked again for a week.
const NO_ICON_RETRY: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

pub struct Icons {
    slots: HashMap<String, Slot>,
    jobs: JobStack,
    results: Receiver<(String, Option<ColorImage>)>,
    dir: PathBuf,
}

pub fn key_and_url(e: &Entry) -> (String, String) {
    if e.tab == "Ships" {
        (format!("r{}", e.product_id), format!("https://images.evetech.net/types/{}/render?size=128", e.product_id))
    } else if e.kind == "reaction" {
        (format!("b{}", e.id), format!("https://images.evetech.net/types/{}/bp?size=64", e.id))
    } else {
        (format!("i{}", e.product_id), format!("https://images.evetech.net/types/{}/icon?size=64", e.product_id))
    }
}

fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

fn download(url: &str, limit: u64) -> Option<Vec<u8>> {
    let mut resp = ureq::get(url).header("User-Agent", USER_AGENT).call().ok()?;
    let mut bytes = Vec::new();
    resp.body_mut().as_reader().take(limit).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn fetch(job: &Job) -> Option<ColorImage> {
    if let Ok(bytes) = std::fs::read(&job.path)
        && let Some(img) = decode(&bytes) {
            return Some(img);
        }
    if job.favicon {
        return fetch_favicon(job);
    }
    let bytes = download(&job.url, 4 * 1024 * 1024)?;
    let img = decode(&bytes)?;
    let _ = std::fs::write(&job.path, &bytes);
    Some(img)
}

/// A website's icon: `/favicon.ico`, else the icons its front page links to. Formats we can't
/// draw (e.g. SVG) count as none; a site that answered but had none is skipped for a week (one we
/// couldn't reach at all, e.g. offline, is tried again next launch).
fn fetch_favicon(job: &Job) -> Option<ColorImage> {
    let none = job.path.with_extension("none");
    if std::fs::metadata(&none).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < NO_ICON_RETRY)) {
        return None;
    }
    let origin = &job.url;
    let mut reached = false;
    let found = (|| {
        if let Some(bytes) = download(&format!("{origin}/favicon.ico"), 1024 * 1024) {
            reached = true;
            if let Some(img) = decode(&bytes) {
                return Some((bytes, img));
            }
        }
        let page = download(origin, 512 * 1024)?;
        reached = true;
        icon_links(&String::from_utf8_lossy(&page), origin).iter().take(4).find_map(|u| {
            let bytes = download(u, 1024 * 1024)?;
            let img = decode(&bytes)?;
            Some((bytes, img))
        })
    })();
    match found {
        Some((bytes, img)) => {
            let _ = std::fs::write(&job.path, &bytes);
            let _ = std::fs::remove_file(&none);
            Some(img)
        }
        None => {
            if reached {
                let _ = std::fs::write(&none, b"");
            }
            None
        }
    }
}

/// The scheme and host of a web address ("https://janice.e-351.com"), if it has one.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    (!host.is_empty()).then(|| format!("{}://{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase()))
}

/// Icon addresses linked from a page's `<link rel="… icon …" href="…">` tags, absolute, in order
/// (bitmap formats before SVG, which we can't draw anyway).
pub fn icon_links(html: &str, origin: &str) -> Vec<String> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let lower = tag.to_ascii_lowercase();
        let mut from = 0;
        while let Some(i) = lower[from..].find(name) {
            let at = from + i;
            from = at + name.len();
            // a whole attribute name followed by =
            if at > 0 && !lower.as_bytes()[at - 1].is_ascii_whitespace() {
                continue;
            }
            let rest = lower[at + name.len()..].trim_start();
            let Some(rest) = rest.strip_prefix('=') else { continue };
            let rest_orig = &tag[tag.len() - rest.len()..];
            let rest_orig = rest_orig.trim_start();
            let (q, body) = match rest_orig.chars().next()? {
                c @ ('"' | '\'') => (Some(c), &rest_orig[1..]),
                _ => (None, rest_orig),
            };
            let end = match q {
                Some(c) => body.find(c)?,
                None => body.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(body.len()),
            };
            return Some(body[..end].trim().to_string());
        }
        None
    };
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find("<link") {
        let start = from + i;
        let end = lower[start..].find('>').map_or(lower.len(), |e| start + e);
        from = end;
        let tag = &html[start..end];
        let Some(rel) = attr(tag, "rel") else { continue };
        let rel = rel.to_ascii_lowercase();
        if !rel.split_whitespace().any(|w| w == "icon" || w == "apple-touch-icon") {
            continue;
        }
        let Some(href) = attr(tag, "href").filter(|h| !h.is_empty() && !h.starts_with("data:")) else { continue };
        let abs = if href.starts_with("http://") || href.starts_with("https://") {
            href
        } else if let Some(rest) = href.strip_prefix("//") {
            format!("https://{rest}")
        } else if href.starts_with('/') {
            format!("{origin}{href}")
        } else {
            format!("{origin}/{href}")
        };
        out.push(abs);
    }
    out.sort_by_key(|u| u.to_ascii_lowercase().ends_with(".svg"));
    out
}

impl Icons {
    pub fn new(dir: PathBuf, ctx: egui::Context) -> Self {
        let jobs: JobStack = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let (res_tx, res_rx) = channel();
        for _ in 0..WORKERS {
            let jobs = jobs.clone();
            let tx = res_tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                loop {
                    let job = {
                        let (lock, cvar) = &*jobs;
                        let Ok(mut stack) = lock.lock() else { return };
                        loop {
                            if let Some(j) = stack.pop() {
                                break j;
                            }
                            stack = match cvar.wait(stack) {
                                Ok(s) => s,
                                Err(_) => return,
                            };
                        }
                    };
                    let img = fetch(&job);
                    if tx.send((job.key, img)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Self { slots: HashMap::new(), jobs, results: res_rx, dir }
    }

    /// Turn finished downloads into textures. Call once per frame.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((key, img)) = self.results.try_recv() {
            let slot = match img {
                Some(img) => Slot::Ready(ctx.load_texture(&key, img, TextureOptions::LINEAR)),
                None => Slot::Failed, // don't retry this session
            };
            self.slots.insert(key, slot);
        }
    }

    /// Texture for an entry, queuing a load the first time it's asked for.
    pub fn get(&mut self, e: &Entry) -> Option<&TextureHandle> {
        let (key, url) = key_and_url(e);
        self.get_keyed(key, url)
    }

    /// An item's icon by type ID (materials, components, products).
    pub fn item(&mut self, type_id: u32) -> Option<&TextureHandle> {
        self.get_keyed(format!("i{type_id}"), format!("https://images.evetech.net/types/{type_id}/icon?size=64"))
    }

    /// A blueprint's or reaction formula's own image by type ID.
    pub fn blueprint(&mut self, type_id: u32) -> Option<&TextureHandle> {
        self.get_keyed(format!("b{type_id}"), format!("https://images.evetech.net/types/{type_id}/bp?size=64"))
    }

    /// A website's icon (cached as `site_<host>`), for the hub's links. None while loading or if
    /// the site has none we can draw.
    pub fn site(&mut self, url: &str) -> Option<&TextureHandle> {
        let origin = origin(url)?;
        let host = origin.split_once("://").map_or(origin.as_str(), |(_, h)| h).replace([':', '/', '\\'], "_");
        self.queue(format!("site_{host}"), origin, true)
    }

    fn get_keyed(&mut self, key: String, url: String) -> Option<&TextureHandle> {
        self.queue(key, url, false)
    }

    fn queue(&mut self, key: String, url: String, favicon: bool) -> Option<&TextureHandle> {
        if !self.slots.contains_key(&key) {
            let path = self.dir.join(format!("{key}.png"));
            self.slots.insert(key.clone(), Slot::Loading);
            let (lock, cvar) = &*self.jobs;
            if let Ok(mut stack) = lock.lock() {
                stack.push(Job { key: key.clone(), url, path, favicon });
                cvar.notify_one();
            }
        }
        match self.slots.get(&key) {
            Some(Slot::Ready(t)) => Some(t),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        assert_eq!(origin("https://janice.e-351.com/a/b?c").as_deref(), Some("https://janice.e-351.com"));
        assert_eq!(origin("HTTP://Example.COM:8080").as_deref(), Some("http://example.com:8080"));
        assert_eq!(origin("ftp://x.y"), None);
        assert_eq!(origin("janice.e-351.com"), None);
    }

    #[test]
    fn finds_icon_links() {
        let html = r#"<head><link rel="stylesheet" href="/a.css">
            <link rel="icon" type="image/svg+xml" href="/icon.svg">
            <LINK HREF='favicon-32.png' REL='shortcut icon'>
            <link rel=apple-touch-icon href=//cdn.example.com/apple.png>
            <link rel="mask-icon" href="/mask.svg"></head>"#;
        assert_eq!(
            icon_links(html, "https://example.com"),
            vec!["https://example.com/favicon-32.png", "https://cdn.example.com/apple.png", "https://example.com/icon.svg"]
        );
    }

    #[test]
    fn decodes_ico() {
        // a 1×1 ICO holding a 32-bit BMP
        let mut ico: Vec<u8> = vec![0, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 32, 0];
        let bmp: Vec<u8> = [
            &40u32.to_le_bytes()[..], &1i32.to_le_bytes(), &2i32.to_le_bytes(), &1u16.to_le_bytes(), &32u16.to_le_bytes(),
            &0u32.to_le_bytes(), &0u32.to_le_bytes(), &0i32.to_le_bytes(), &0i32.to_le_bytes(), &0u32.to_le_bytes(), &0u32.to_le_bytes(),
            &[0x00, 0xAE, 0xFF, 0xFF], &[0, 0, 0, 0],
        ]
        .concat();
        ico.extend_from_slice(&(bmp.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(&bmp);
        let img = decode(&ico).expect("ico decodes");
        assert_eq!(img.size, [1, 1]);
    }
}
