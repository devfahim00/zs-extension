//! MovieLinkBD provider port (ABI v1), reverse-engineered from the
//! `com.cncverse.MovieLinkBDProvider` CloudStream plugin.
//!
//! Pipeline:
//! 1. **Base resolution** — the site rotates mirrors; the hub at
//!    `movielinkbd.com` links to the live mirror (`<sub>.movielinkbd.<tld>`).
//!    The most frequently linked mirror wins, then the URL is canonicalized
//!    through redirects. Falls back to the last known / hard-coded mirror.
//! 2. **Catalog scraping** — `div.movie-card` grids on the home/search pages.
//! 3. **Watch data** — detail pages embed `script#mlbdInlinePlayerData`
//!    (base64 + XOR/LCG obfuscated manifest) and/or an `iframe#mlbdHdFrame`
//!    whose page carries `window.__PD2 = {...}` with per-episode HLS/MP4
//!    links and subtitles.
//! 4. **Anti-bot bootstrap** — short responses carry an `mlbd_hp` token
//!    (Set-Cookie or inline JS) which is replayed as a cookie. Legacy
//!    `fsldownload` CDN links get a `mg=` token fetched from `host/g`.

use scraper::{ElementRef, Html, Selector};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;
use ureq::{Agent, Response};

pub const HUB_URL: &str = "https://movielinkbd.com";
pub const FALLBACK_URL: &str = "https://2gsyne.movielinkbd.at";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36";

const NON_MIRROR_SUBDOMAINS: &[&str] = &["www", "fast", "watch", "cdn", "static"];

// ------------------------------------------------------------------ state

fn agent() -> &'static Agent {
    static AGENT: std::sync::OnceLock<Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(30))
            .redirects(8)
            .build()
    })
}

struct State {
    base: Option<String>,
    hp_token: Option<String>,
    mg_tokens: HashMap<String, (String, i64)>,
}

fn state() -> &'static Mutex<State> {
    static STATE: std::sync::OnceLock<Mutex<State>> = std::sync::OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(State {
            base: None,
            hp_token: None,
            mg_tokens: HashMap::new(),
        })
    })
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Browser-like request headers, mirroring the original provider.
fn base_headers() -> Vec<(&'static str, String)> {
    vec![
        ("User-Agent", UA.to_string()),
        (
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8"
                .to_string(),
        ),
        ("Accept-Language", "en-US,en;q=0.9".to_string()),
        // Must be set explicitly with canonical casing: ureq's implicit
        // lowercase `accept-encoding` trips Cloudflare's bot rules.
        ("Accept-Encoding", "gzip".to_string()),
        ("Sec-Fetch-Dest", "document".to_string()),
        ("Sec-Fetch-Mode", "navigate".to_string()),
        ("Sec-Fetch-Site", "none".to_string()),
        ("Sec-Fetch-User", "?1".to_string()),
        ("Upgrade-Insecure-Requests", "1".to_string()),
    ]
}

/// Headers + `Cookie: mlbd_hp=...` when a token has been learned.
fn request_headers() -> Vec<(&'static str, String)> {
    let mut h = base_headers();
    let hp = state().lock().ok().and_then(|s| s.hp_token.clone());
    if let Some(tok) = hp {
        h.push(("Cookie", format!("mlbd_hp={tok}")));
    }
    h
}

fn http_get(url: &str, extra: &[(&str, String)]) -> Result<Response, String> {
    let mut req = agent().get(url);
    for (k, v) in request_headers() {
        req = req.set(k, &v);
    }
    for (k, v) in extra {
        req = req.set(k, v);
    }
    req.call().map_err(|e| format!("Network error: {e}"))
}

// -------------------------------------------------------------- base URL

/// `^https?://([a-z0-9]+)\.movielinkbd\.([a-z]+)(/|$)` (case-insensitive),
/// excluding the well-known non-mirror subdomains.
fn mirror_base(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u
        .strip_prefix("https://")
        .or_else(|| u.strip_prefix("http://"))?;
    let (host, _) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    let mut it = host.split('.');
    let sub = it.next()?;
    let mid = it.next()?;
    let tld = it.next()?;
    if it.next().is_some() {
        return None; // extra labels (e.g. a.b.movielinkbd.cx)
    }
    if sub.is_empty() || !sub.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    if mid != "movielinkbd" || tld.is_empty() || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    if NON_MIRROR_SUBDOMAINS.contains(&sub) {
        return None;
    }
    Some(format!("https://{sub}.movielinkbd.{tld}"))
}

/// Follows redirects and keeps the final host when it is a movielinkbd mirror.
fn canonicalize(url: &str) -> Option<String> {
    let resp = http_get(&format!("{}/", url.trim_end_matches('/')), &[]).ok()?;
    let final_url = resp.get_url();
    let rest = final_url
        .strip_prefix("https://")
        .or_else(|| final_url.strip_prefix("http://"))?;
    let host = rest.split('/').next()?;
    if host.to_ascii_lowercase().contains("movielinkbd") {
        Some(format!("https://{host}"))
    } else {
        None
    }
}

/// Fetches the hub page and picks the most frequently linked mirror.
fn resolve_from_hub() -> Option<String> {
    let resp = http_get(HUB_URL, &[]).ok()?;
    let body = resp.into_string().ok()?;
    let doc = Html::parse_document(&body);
    let sel = Selector::parse("a[href]").ok()?;
    let mut counts: HashMap<String, usize> = HashMap::new();
    for el in doc.select(&sel) {
        if let Some(m) = mirror_base(el.value().attr("href").unwrap_or("")) {
            *counts.entry(m).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(m, _)| m)
}

/// Resolves and caches the live mirror base for this session.
fn get_base() -> Result<String, String> {
    if let Ok(s) = state().lock() {
        if let Some(b) = &s.base {
            return Ok(b.clone());
        }
    }
    let hub = resolve_from_hub().unwrap_or_else(|| FALLBACK_URL.to_string());
    let canonical = canonicalize(&hub).unwrap_or(hub);
    if let Ok(mut s) = state().lock() {
        s.base = Some(canonical.clone());
    }
    Ok(canonical)
}

fn invalidate_base() {
    if let Ok(mut s) = state().lock() {
        s.base = None;
    }
}

// ----------------------------------------------------------- page fetch

/// `mlbd_hp=(?:"\s*\+\s*")?([0-9]+\.[0-9a-fA-F]+)` — token appears either
/// plain (Set-Cookie) or split across a JS string concatenation.
fn find_hp_token(text: &str) -> Option<String> {
    let mut from = 0usize;
    while let Some(rel) = text[from..].find("mlbd_hp=") {
        let mut i = from + rel + "mlbd_hp=".len();
        let bytes = text.as_bytes();
        // optional `"` ... `+` ... `"` concatenation junk
        if bytes.get(i) == Some(&b'"') {
            i += 1;
            while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
                i += 1;
            }
            if bytes.get(i) == Some(&b'+') {
                i += 1;
                while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
                    i += 1;
                }
                if bytes.get(i) == Some(&b'"') {
                    i += 1;
                }
            }
        }
        let start = i;
        let rb = text.as_bytes();
        while i < rb.len() && rb[i].is_ascii_digit() {
            i += 1;
        }
        if i > start && rb.get(i) == Some(&b'.') {
            i += 1;
            let fs = i;
            while i < rb.len() && rb[i].is_ascii_hexdigit() {
                i += 1;
            }
            if i > fs {
                return Some(text[start..i].to_string());
            }
        }
        from += rel + 8;
    }
    None
}

fn is_turnstile_gate(body: &str) -> bool {
    body.len() < 20000 && body.contains("cf-turnstile")
}

/// Fetches a page as a parsed document. Bootstraps the `mlbd_hp` cookie when
/// the server hands out a token, and reports Cloudflare challenges clearly.
fn http_get_doc(url: &str) -> Result<Html, String> {
    let resp = http_get(url, &[])?;
    let body = resp.into_string().map_err(|e| format!("Read error: {e}"))?;

    if body.len() >= 20000 {
        return Ok(Html::parse_document(&body));
    }

    // Look for an hp token in Set-Cookie headers, then in the body itself.
    let mut token = None;
    {
        let resp = http_get(url, &[]); // re-HEAD is wasteful; instead we scan the first body below
        if let Ok(r) = resp {
            for c in r.all("Set-Cookie") {
                if let Some(t) = find_hp_token(c) {
                    token = Some(t);
                    break;
                }
            }
        }
    }
    let token = match token {
        Some(t) => Some(t),
        None => find_hp_token(&body),
    };

    if let Some(t) = token {
        if let Ok(mut s) = state().lock() {
            s.hp_token = Some(t);
        }
        let resp = http_get(url, &[])?;
        let body = resp.into_string().map_err(|e| format!("Read error: {e}"))?;
        if is_turnstile_gate(&body) {
            return Err(
                "MovieLinkBD is behind a Cloudflare human check right now. Please try again later."
                    .to_string(),
            );
        }
        return Ok(Html::parse_document(&body));
    }

    if is_turnstile_gate(&body) {
        return Err(
            "MovieLinkBD is behind a Cloudflare human check right now. Please try again later."
                .to_string(),
        );
    }
    Ok(Html::parse_document(&body))
}

// ------------------------------------------------------------ html utils

/// Joins all descendant text, whitespace-collapsed (close to Jsoup `text()`).
fn text_of(el: &ElementRef) -> String {
    let mut out = String::new();
    for t in el.text() {
        out.push_str(t);
        out.push(' ');
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Resolves href/src values against the current base.
fn absolute(raw: &str, base: &str) -> String {
    let r = raw.trim();
    if r.starts_with("http://") || r.starts_with("https://") || r.starts_with("data:") {
        return r.to_string();
    }
    if let Some(path) = r.strip_prefix('/') {
        return format!("{}/{}", base.trim_end_matches('/'), path);
    }
    format!("{}/{}", base.trim_end_matches('/'), r)
}

/// Rewrites stale mirror hosts in absolute URLs onto the live base
/// (Jsoup variant kept only the path + query, same here).
fn fix_url_domain(url: &str, base: &str) -> String {
    let lower = url.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        let host = rest.split('/').next().unwrap_or("");
        if host.contains("movielinkbd") {
            // Pull path + query from the *original* string.
            let after_scheme = url.splitn(4, '/').nth(3).unwrap_or("");
            let path = format!("/{after_scheme}");
            return format!("{}{}", base.trim_end_matches('/'), path);
        }
    }
    url.to_string()
}

fn type_from_url(url: &str) -> &'static str {
    if url.contains("/series/") || url.contains("/anime/") || url.contains("/drama/") {
        "tv"
    } else {
        "movie"
    }
}

fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn parse_year_text(text: &str) -> Option<i64> {
    let mut best: Option<i64> = None;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let w = &bytes[i..i + 4];
        if w.iter().all(u8::is_ascii_digit) {
            if let Ok(n) = std::str::from_utf8(w).unwrap().parse::<i64>() {
                if (1900..=2100).contains(&n) {
                    // prefer "(19xx)" / "(20xx)"
                    let wrapped = i > 0 && bytes[i - 1] == b'(' && bytes.get(i + 4) == Some(&b')');
                    if best.map(|b| wrapped || b <= 0).unwrap_or(true) {
                        best = Some(n);
                    }
                }
            }
        }
        i += 1;
    }
    best
}

// --------------------------------------------------------------- catalog

struct Card {
    id: String,
    name: String,
    poster: String,
    kind: &'static str,
}

/// `div.movie-card` → id (site-relative path), name, poster, type hint.
fn parse_movie_cards(doc: &Html, base: &str) -> Vec<Card> {
    let cards_sel = match Selector::parse("div.movie-card") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let link_sel = match Selector::parse("a[href]") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let img_sel = match Selector::parse("img") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let mut out: Vec<Card> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for card in doc.select(&cards_sel) {
        let Some(link) = card.select(&link_sel).next() else {
            continue;
        };
        let href = link.value().attr("href").unwrap_or("").trim().to_string();
        if href.is_empty() {
            continue;
        }
        // Normalize to a site-relative id so stale mirrors never leak in.
        let id = if href.starts_with("http://") || href.starts_with("https://") {
            let lower = href.to_ascii_lowercase();
            if lower.contains("movielinkbd") {
                match href.split_once("://") {
                    Some((scheme, rest)) => rest
                        .splitn(2, '/')
                        .nth(1)
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| format!("{scheme}://{rest}")),
                    None => href.clone(),
                }
            } else {
                href.clone()
            }
        } else {
            href.trim_start_matches('/').to_string()
        };
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }

        let img = card.select(&img_sel).next();
        let name = img
            .and_then(|i| {
                let t = i.value().attr("title").unwrap_or("").trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            })
            .or_else(|| {
                img.and_then(|i| {
                    let a = i.value().attr("alt").unwrap_or("").trim();
                    if a.is_empty() {
                        None
                    } else {
                        Some(a.to_string())
                    }
                })
            })
            .unwrap_or_else(|| text_of(&link));

        let poster = img
            .and_then(|i| {
                let s = i.value().attr("data-src").unwrap_or("").trim();
                if s.is_empty() || s.starts_with("data:") {
                    None
                } else {
                    Some(absolute(s, base))
                }
            })
            .unwrap_or_default();

        out.push(Card {
            id,
            name,
            poster,
            kind: type_from_url(&href),
        });
    }
    out
}

fn card_to_item(c: &Card) -> Value {
    json!({
        "id": c.id,
        "name": c.name,
        "poster": if c.poster.is_empty() { Value::Null } else { json!(c.poster) },
        "type": c.kind,
    })
}

// --------------------------------------------------------------- watch

#[derive(Clone)]
struct EpLinks {
    season: i64,
    number: i64,
    label: String,
    master: String,
    mp4: String,
    subs: Vec<Value>,
}

struct WatchData {
    episodes: Vec<EpLinks>,
}

fn opt_str(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn map_subs(v: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(arr) = v.get("subs").and_then(Value::as_array) {
        for s in arr {
            let url = opt_str(s, "url");
            if url.is_empty() || !url.starts_with("http") {
                continue;
            }
            let label = {
                let l = opt_str(s, "label");
                if l.is_empty() {
                    opt_str(s, "lang")
                } else {
                    l
                }
            };
            let lang = opt_str(s, "lang");
            let format = if url.contains(".srt") {
                "srt"
            } else if url.contains(".ass") {
                "ass"
            } else {
                "vtt"
            };
            out.push(json!({
                "url": url,
                "language": if lang.is_empty() { label.clone() } else { lang },
                "label": label,
                "format": format,
            }));
        }
    }
    out
}

/// Reads episode entries from a `window.__PD2` style object
/// (`{episodes:[{label,season,number,master,mp4}], master, mp4, subs}`).
fn pd2_episodes(root: &Value) -> Vec<EpLinks> {
    let mut out = Vec::new();
    let top_subs = map_subs(root);
    if let Some(eps) = root.get("episodes").and_then(Value::as_array) {
        for (idx, e) in eps.iter().enumerate() {
            let season = e.get("season").and_then(Value::as_i64).unwrap_or(1).max(1);
            let number = e
                .get("number")
                .and_then(Value::as_i64)
                .filter(|n| *n > 0)
                .unwrap_or(idx as i64 + 1);
            let mut master = opt_str(e, "master");
            if !master.starts_with("http") {
                master.clear();
            }
            let mut mp4 = opt_str(e, "mp4");
            if !mp4.starts_with("http") {
                mp4.clear();
            }
            let subs = map_subs(e);
            out.push(EpLinks {
                season,
                number,
                label: opt_str(e, "label"),
                master,
                mp4,
                subs: if subs.is_empty() { top_subs.clone() } else { subs },
            });
        }
    }
    if out.is_empty() {
        let mut master = opt_str(root, "master");
        if !master.starts_with("http") {
            master.clear();
        }
        let mut mp4 = opt_str(root, "mp4");
        if !mp4.starts_with("http") {
            mp4.clear();
        }
        if !master.is_empty() || !mp4.is_empty() {
            out.push(EpLinks {
                season: 1,
                number: 1,
                label: opt_str(root, "title"),
                master,
                mp4,
                subs: top_subs,
            });
        }
    }
    out
}

/// Reads episode entries from an inline manifest object
/// (`{episodes:[{sources:[{url,quality,quality_label,audio}],label,season,number}]}`).
fn inline_episodes(root: &Value) -> Vec<EpLinks> {
    let mut out = Vec::new();
    let Some(eps) = root.get("episodes").and_then(Value::as_array) else {
        return out;
    };
    for (idx, e) in eps.iter().enumerate() {
        let season = e.get("season").and_then(Value::as_i64).unwrap_or(1).max(1);
        let number = e
            .get("number")
            .and_then(Value::as_i64)
            .filter(|n| *n > 0)
            .unwrap_or(idx as i64 + 1);
        let mut master = String::new();
        let mut mp4 = String::new();
        if let Some(sources) = e.get("sources").and_then(Value::as_array) {
            for s in sources {
                let url = opt_str(s, "url");
                if !url.starts_with("http") {
                    continue;
                }
                if url.contains(".m3u8") && master.is_empty() {
                    master = url;
                } else if url.contains(".mp4") && mp4.is_empty() {
                    mp4 = url;
                } else if master.is_empty() {
                    master = url;
                }
            }
        }
        // __PD2-shaped inline manifests also exist.
        let m2 = opt_str(e, "master");
        if master.is_empty() && m2.starts_with("http") {
            master = m2;
        }
        let p2 = opt_str(e, "mp4");
        if mp4.is_empty() && p2.starts_with("http") {
            mp4 = p2;
        }
        if master.is_empty() && mp4.is_empty() {
            continue;
        }
        out.push(EpLinks {
            season,
            number,
            label: opt_str(e, "label"),
            master,
            mp4,
            subs: map_subs(e),
        });
    }
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4 + 3);
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a' + 26) as u32,
            b'0'..=b'9' => (c - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

/// Decodes `script#mlbdInlinePlayerData`: base64 payload XORed with an LCG
/// keystream seeded from `data-s` (hex) and advanced `data-r` times.
fn decode_manifest(el: &ElementRef) -> Option<String> {
    let node = el.value();
    let content = text_of(el).trim().to_string();
    let data_s = node.attr("data-s").unwrap_or("");
    if data_s.is_empty() {
        return Some(content);
    }
    let mut state = u64::from_str_radix(data_s, 16).ok()? & 0xFFFF_FFFF;
    let rounds = node
        .attr("data-r")
        .and_then(|r| r.trim().parse::<u32>().ok())
        .unwrap_or(0);
    for _ in 0..rounds {
        state = state.wrapping_mul(1103515245).wrapping_add(12345) & 0xFFFF_FFFF;
    }
    let bytes = base64_decode(&content)?;
    let mut out = Vec::with_capacity(bytes.len());
    for b in bytes {
        state = state.wrapping_mul(1103515245).wrapping_add(12345) & 0xFFFF_FFFF;
        out.push((((state >> 16) & 0xFF) as u8) ^ b);
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

fn parse_json_lenient(text: &str) -> Option<Value> {
    let i = text.find('{')?;
    let mut de =
        serde_json::Deserializer::from_str(&text[i..]).into_iter::<Value>();
    de.next()?.ok()
}

/// Extracts `window.__PD2 = {...};` from a watch-frame page.
fn extract_pd2(frame_html: &str) -> Option<Value> {
    let i = frame_html.find("window.__PD2")?;
    parse_json_lenient(&frame_html[i..])
}

/// Resolves watch data for a detail page: inline manifest first, then the
/// `iframe#mlbdHdFrame` (`window.__PD2`) fallback — same order as the
/// original provider.
fn resolve_watch(doc: &Html, _page_url: &str, base: &str) -> Result<WatchData, String> {
    // 1) inline manifest
    if let Some(sel) = Selector::parse("script#mlbdInlinePlayerData").ok() {
        if let Some(script) = doc.select(&sel).next() {
            if let Some(decoded) = decode_manifest(&script) {
                if let Some(v) = parse_json_lenient(&decoded) {
                    let eps = inline_episodes(&v);
                    if !eps.is_empty() {
                        return Ok(WatchData { episodes: eps });
                    }
                    // __PD2-shaped inline object
                    let eps = pd2_episodes(&v);
                    if !eps.is_empty() {
                        return Ok(WatchData { episodes: eps });
                    }
                    return Err("Player data has no playable entries".into());
                }
            }
        }
    }

    // 2) iframe#mlbdHdFrame / iframe[src*="/p/"]
    let frame_sel = Selector::parse(r#"iframe#mlbdHdFrame, iframe[src*="/p/"]"#)
        .map_err(|_| "selector error".to_string())?;
    let frame = doc
        .select(&frame_sel)
        .next()
        .ok_or_else(|| "No player frame found on this page".to_string())?;
    let src = frame
        .value()
        .attr("src")
        .ok_or_else(|| "Player frame has no source".to_string())?
        .trim()
        .to_string();
    let frame_url = if src.starts_with("http") {
        src
    } else {
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            src.trim_start_matches('/')
        )
    };

    let resp = http_get(&frame_url, &[
        ("Referer", format!("{}/", base.trim_end_matches('/'))),
        ("Sec-Fetch-Dest", "iframe".to_string()),
    ])
    .map_err(|e| format!("Could not load player frame: {e}"))?;
    let body = resp.into_string().map_err(|e| format!("Read error: {e}"))?;
    let pd2 = extract_pd2(&body)
        .ok_or_else(|| "Player data is missing from the watch page".to_string())?;
    let eps = pd2_episodes(&pd2);
    if eps.is_empty() {
        return Err("This title has no playable streams".into());
    }
    Ok(WatchData { episodes: eps })
}

// ------------------------------------------------------------- mg tokens

/// Parses `^(https?://([a-z0-9.-]+)/p/[A-Za-z0-9._%-]+)(\?.*)?$`.
struct CdnLink {
    /// `scheme://host/p/<token>` (query stripped)
    bare: String,
    host: String,
    query: String,
}

fn parse_cdn_link(url: &str) -> Option<CdnLink> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (host_and_path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = host_and_path.split_once('/')?;
    let path = format!("/{path}");
    let token = path.strip_prefix("/p/")?;
    if token.is_empty()
        || !token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.%".contains(c))
    {
        return None;
    }
    Some(CdnLink {
        bare: format!(
            "{}://{}/p/{}",
            if url.starts_with("http://") { "http" } else { "https" },
            host,
            token
        ),
        host: host.to_string(),
        query: query.to_string(),
    })
}

/// `mgToken(host, base)` — GET `https://host/g` → `{"ok":true,"g":"..."}`.
fn mg_token(host: &str, base: &str) -> Option<String> {
    let now = now_secs();
    if let Ok(s) = state().lock() {
        if let Some((tok, exp)) = s.mg_tokens.get(host) {
            if *exp > now {
                return Some(tok.clone());
            }
        }
    }

    let url = format!("https://{host}/g");
    let resp = agent()
        .get(&url)
        .set("User-Agent", UA)
        .set("Origin", base)
        .set("Referer", &format!("{}/", base.trim_end_matches('/')))
        .set("Accept", "application/json")
        .call()
        .ok()?;
    let body = resp.into_string().ok()?;
    let v: Value = serde_json::from_str(&body).ok()?;
    if !v.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    let g = opt_str(&v, "g");
    if g.is_empty() {
        return None;
    }
    let exp = g
        .split('.')
        .next()
        .and_then(|p| p.parse::<i64>().ok())
        .map(|secs| secs - 600)
        .unwrap_or_else(|| now + 1800);
    if let Ok(mut s) = state().lock() {
        s.mg_tokens.insert(host.to_string(), (g.clone(), exp));
    }
    Some(g)
}

/// Appends `?mg=<token>` to legacy `fsldownload` `/p/` links.
fn with_mg_token(link: &str, base: &str) -> String {
    if link.contains("mg=") {
        return link.to_string();
    }
    let Some(cdn) = parse_cdn_link(link) else {
        return link.to_string();
    };
    if !cdn.host.to_ascii_lowercase().contains("fsldownload") {
        return link.to_string();
    }
    match mg_token(&cdn.host, base) {
        Some(tok) => {
            if cdn.query.is_empty() {
                format!("{}?mg={}", cdn.bare, urlencode(&tok))
            } else {
                format!("{}?mg={}&{}", cdn.bare, urlencode(&tok), cdn.query)
            }
        }
        None => link.to_string(),
    }
}

// ------------------------------------------------------------- endpoints

/// Builds the absolute page URL for a media id (path or absolute URL).
fn page_url(id: &str, base: &str) -> String {
    if id.starts_with("http://") || id.starts_with("https://") {
        fix_url_domain(id, base)
    } else {
        format!("{}/{}", base.trim_end_matches('/'), id.trim_start_matches('/'))
    }
}

/// Fetches a page; on network failure the mirror cache is dropped and the
/// page is retried once against a freshly resolved base.
fn fetch_doc(id: &str) -> Result<(String, Html), String> {
    let base = get_base()?;
    match http_get_doc(&page_url(id, &base)) {
        Ok(doc) => Ok((base, doc)),
        Err(e) if e.starts_with("Network error") => {
            invalidate_base();
            let base2 = get_base()?;
            let doc = http_get_doc(&page_url(id, &base2))?;
            Ok((base2, doc))
        }
        Err(e) => Err(e),
    }
}

const HOME_SECTIONS: &[(&str, &str)] = &[
    ("Recently Updated", "/"),
    ("Movies", "/type/movies"),
    ("Web Series", "/type/series"),
    ("Hindi Movies", "/language/hindi"),
    ("Bangla Movies", "/language/bangla"),
    ("Anime Zone", "/anime"),
];

fn fetch_section(title: &'static str, path: &'static str, page: i32) -> Result<Value, String> {
    let base = get_base()?;
    let url = if path == "/" {
        if page <= 1 {
            format!("{}/", base.trim_end_matches('/'))
        } else {
            format!("{}/page/{page}", base.trim_end_matches('/'))
        }
    } else if page <= 1 {
        page_url(path, &base)
    } else {
        format!("{}{path}/page/{page}", base.trim_end_matches('/'))
    };
    let doc = http_get_doc(&url)?;
    let cards = parse_movie_cards(&doc, &base);
    let items: Vec<Value> = cards.iter().take(24).map(card_to_item).collect();
    Ok(json!({ "title": title, "items": items }))
}

pub fn home(page: i32) -> Result<Value, String> {
    if page <= 1 {
        let mut handles = Vec::new();
        for (title, path) in HOME_SECTIONS {
            handles.push(std::thread::spawn(move || {
                fetch_section(title, path, 1)
            }));
        }
        let mut sections = Vec::new();
        let mut last_err = String::new();
        let mut failures = 0usize;
        for h in handles {
            match h.join().unwrap_or_else(|_| Err("section panicked".into())) {
                Ok(sec) => {
                    let empty = sec
                        .get("items")
                        .and_then(Value::as_array)
                        .map(|a| a.is_empty())
                        .unwrap_or(true);
                    if !empty {
                        sections.push(sec);
                    }
                }
                Err(e) => {
                    failures += 1;
                    last_err = e;
                }
            }
        }
        if sections.is_empty() {
            if failures > 0 {
                return Err(last_err);
            }
            return Err("MovieLinkBD returned an empty catalog".into());
        }
        Ok(json!({ "sections": sections, "hasMore": true }))
    } else {
        let sec = fetch_section("Recently Updated", "/", page)?;
        let empty = sec
            .get("items")
            .and_then(Value::as_array)
            .map(|a| a.is_empty())
            .unwrap_or(true);
        Ok(json!({ "sections": [sec], "hasMore": !empty }))
    }
}

pub fn search(query: &str, page: i32) -> Result<Value, String> {
    let q = query.trim();
    if q.is_empty() || page != 1 {
        return Ok(json!({ "items": [], "hasMore": false }));
    }
    let (base, doc) = match (|| -> Result<(String, Html), String> {
        let base = get_base()?;
        let url = format!("{}/search?q={}", base.trim_end_matches('/'), urlencode(q));
        match http_get_doc(&url) {
            Ok(doc) => Ok((base, doc)),
            Err(e) if e.starts_with("Network error") => {
                invalidate_base();
                let base2 = get_base()?;
                let url2 = format!("{}/search?q={}", base2.trim_end_matches('/'), urlencode(q));
                Ok((base2, http_get_doc(&url2)?))
            }
            Err(e) => Err(e),
        }
    })() {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    let cards = parse_movie_cards(&doc, &base);
    let items: Vec<Value> = cards.iter().map(card_to_item).collect();
    Ok(json!({ "items": items, "hasMore": false }))
}

/// `.movie-extra-info p.info-line` map — e.g.
/// `<p class="info-line">🎬 <b>Genre:</b> Action, Crime, Drama</p>`.
/// Key = `<b>` label minus ':', value = everything after the label
/// (Jsoup `substringAfter` semantics, emoji sits before the label).
fn info_lines(doc: &Html) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(sel) = Selector::parse(".movie-extra-info p.info-line") else {
        return out;
    };
    let Ok(bsel) = Selector::parse("b") else {
        return out;
    };
    for p in doc.select(&sel) {
        let label_raw = p
            .select(&bsel)
            .next()
            .map(|b| text_of(&b))
            .unwrap_or_default();
        let label = label_raw.trim_end_matches(':').trim().to_string();
        if label.is_empty() {
            continue;
        }
        let full = text_of(&p);
        let value = match full.find(&label_raw) {
            Some(i) => full[i + label_raw.len()..].trim().to_string(),
            None => full.trim().to_string(),
        };
        out.insert(label, value);
    }
    out
}

pub fn details(id: &str) -> Result<Value, String> {
    if id.is_empty() {
        return Err("Missing media reference".into());
    }
    let (base, doc) = fetch_doc(id)?;
    let url = page_url(id, &base);

    // ---- inline manifest (may carry title/poster overrides + episodes)
    let mut inline: Option<Value> = None;
    if let Some(sel) = Selector::parse("script#mlbdInlinePlayerData").ok() {
        if let Some(script) = doc.select(&sel).next() {
            if let Some(decoded) = decode_manifest(&script) {
                inline = parse_json_lenient(&decoded);
            }
        }
    }

    // ---- title
    let mut name = String::new();
    if let Some(sel) = Selector::parse(".movie-info-view h1").ok() {
        if let Some(h1) = doc.select(&sel).next() {
            name = text_of(&h1);
        }
    }
    if name.is_empty() {
        if let Some(t) = inline.as_ref().map(|v| opt_str(v, "title")) {
            name = t;
        }
    }
    if name.is_empty() {
        if let Some(sel) = Selector::parse("title").ok() {
            if let Some(t) = doc.select(&sel).next() {
                let full = text_of(&t);
                name = full
                    .split(" Download")
                    .next()
                    .unwrap_or(&full)
                    .trim()
                    .to_string();
            }
        }
    }

    // ---- poster
    let mut poster = String::new();
    if let Some(sel) = Selector::parse(".image-container-view img").ok() {
        if let Some(img) = doc.select(&sel).next() {
            let src = img.value().attr("src").unwrap_or("").trim();
            if !src.is_empty() && !src.starts_with("data:") {
                poster = absolute(src, &base);
            }
        }
    }
    if poster.is_empty() {
        if let Some(p) = inline.as_ref().map(|v| opt_str(v, "poster")) {
            if p.starts_with("http") {
                poster = p;
            }
        }
    }
    if poster.is_empty() {
        if let Some(sel) = Selector::parse(r#"meta[property="og:image"]"#).ok() {
            if let Some(m) = doc.select(&sel).next() {
                let c = m.value().attr("content").unwrap_or("").trim();
                if c.starts_with("http") {
                    poster = c.to_string();
                }
            }
        }
    }

    // ---- plot: legacy `.story-text` block, else meta description
    let mut overview = String::new();
    if let Some(sel) = Selector::parse(".story-text").ok() {
        if let Some(st) = doc.select(&sel).next() {
            overview = text_of(&st);
        }
    }
    if overview.is_empty() {
        if let Some(sel) = Selector::parse(r#"meta[name="description"]"#).ok() {
            if let Some(m) = doc.select(&sel).next() {
                let c = m.value().attr("content").unwrap_or("").trim();
                if !c.is_empty() {
                    let stripped = c.strip_prefix("Download ").unwrap_or(c);
                    // The meta blurb trails with quality/audio details; keep
                    // the leading descriptive sentence.
                    let cut = stripped.find(". ").map(|i| i + 1).unwrap_or(stripped.len());
                    overview = stripped[..cut.min(stripped.len())].trim().to_string();
                }
            }
        }
    }

    // ---- tags
    let info = info_lines(&doc);
    let mut tags: Vec<String> = Vec::new();
    if let Some(genre) = info.get("Genre") {
        for g in genre.split(',') {
            let g = g.trim();
            if !g.is_empty() {
                tags.push(g.to_string());
            }
        }
    }
    for key in ["Language", "Quality"] {
        if let Some(v) = info.get(key) {
            let v = v.trim();
            if !v.is_empty() && !tags.iter().any(|t| t == v) {
                tags.push(v.to_string());
            }
        }
    }

    // ---- year
    let mut year = parse_year_text(&url);
    if year.is_none() {
        if let Some(rel) = info.get("Released") {
            year = parse_year_text(rel);
        }
    }
    if year.is_none() {
        year = parse_year_text(&name);
    }
    if year.is_none() {
        if let Some(y) = inline.as_ref().and_then(|v| {
            v.get("year").and_then(Value::as_i64)
        }) {
            year = Some(y);
        }
    }

    let kind = type_from_url(&url);

    // ---- episodes (only surfaced for TV types)
    let mut seasons: Vec<Value> = Vec::new();
    if kind == "tv" {
        let watch = resolve_watch(&doc, &url, &base);
        if let Ok(w) = watch {
            let mut by_season: HashMap<i64, Vec<Value>> = HashMap::new();
            for ep in &w.episodes {
                by_season.entry(ep.season).or_default().push(json!({
                    "id": format!("{id}~s{}e{}", ep.season, ep.number),
                    "number": ep.number,
                    "title": if ep.label.is_empty() {
                        format!("Episode {}", ep.number)
                    } else {
                        ep.label.clone()
                    },
                    "thumbnail": Value::Null,
                    "duration": Value::Null,
                }));
            }
            let mut nums: Vec<i64> = by_season.keys().copied().collect();
            nums.sort_unstable();
            for n in nums {
                seasons.push(json!({
                    "number": n,
                    "title": format!("Season {n}"),
                    "episodes": by_season.remove(&n).unwrap_or_default(),
                }));
            }
        }
    }

    Ok(json!({
        "id": id,
        "name": name,
        "overview": overview,
        "poster": if poster.is_empty() { Value::Null } else { json!(poster) },
        "backdrop": Value::Null,
        "type": kind,
        "year": year,
        "genres": tags,
        "seasons": seasons,
    }))
}

/// Splits `media-id~s<season>e<number>` into `(media-id, season, number)`.
fn split_episode_id(id: &str) -> (String, Option<(i64, i64)>) {
    if let Some(pos) = id.find("~s") {
        let (media, ep) = id.split_at(pos);
        let ep = &ep[2..];
        if let Some((s, n)) = ep.split_once('e') {
            if let (Ok(s), Ok(n)) = (s.parse::<i64>(), n.parse::<i64>()) {
                return (media.to_string(), Some((s, n)));
            }
        }
    }
    (id.to_string(), None)
}

pub fn sources(id: &str) -> Result<Value, String> {
    if id.is_empty() {
        return Err("Missing media reference".into());
    }
    let (media_id, ep_ref) = split_episode_id(id);
    let (base, doc) = fetch_doc(&media_id)?;
    let url = page_url(&media_id, &base);
    let watch = resolve_watch(&doc, &url, &base)?;
    let eps = watch.episodes;

    let chosen: Vec<&EpLinks> = match ep_ref {
        Some((s, n)) => {
            let hit = eps
                .iter()
                .find(|e| e.season == s && e.number == n)
                .or_else(|| {
                    eps.iter().find(|e| {
                        e.label
                            .eq_ignore_ascii_case(&format!("S{s:02}E{n:02}"))
                    })
                });
            match hit {
                Some(e) => vec![e],
                None => return Err(format!("Episode S{s:02}E{n:02} not found")),
            }
        }
        None => {
            if eps.len() == 1 {
                vec![&eps[0]]
            } else {
                // Movie ids resolve to the whole title; expose every episode
                // entry as its own source so nothing playable is hidden.
                eps.iter().collect()
            }
        }
    };

    let headers = json!({
        "Referer": format!("{}/", base.trim_end_matches('/')),
        "User-Agent": UA,
    });

    let mut out: Vec<Value> = Vec::new();
    for (i, ep) in chosen.iter().enumerate() {
        let suffix = if chosen.len() > 1 {
            format!(" — {}", if ep.label.is_empty() { format!("EP{}", ep.number) } else { ep.label.clone() })
        } else {
            String::new()
        };
        if !ep.master.is_empty() {
            out.push(json!({
                "id": format!("{}-hls{}", id.replace('/', "-"), if chosen.len() > 1 { i } else { 0 }),
                "name": format!("HLS Auto{suffix}"),
                "url": with_mg_token(&ep.master, &base),
                "type": "hls",
                "quality": "Auto",
                "headers": headers,
                "subtitles": ep.subs,
            }));
        }
        if !ep.mp4.is_empty() {
            out.push(json!({
                "id": format!("{}-mp4{}", id.replace('/', "-"), if chosen.len() > 1 { i } else { 0 }),
                "name": format!("MP4 Original{suffix}"),
                "url": with_mg_token(&ep.mp4, &base),
                "type": "mp4",
                "quality": "Original",
                "headers": headers,
                "subtitles": ep.subs,
            }));
        }
    }

    if out.is_empty() {
        return Err("No playable streams found for this title".into());
    }
    Ok(json!({ "sources": out }))
}
