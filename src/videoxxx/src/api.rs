//! VideoXXX provider port (ABI v1), reverse-engineered from the
//! `com.videoxxx.VideoXxxProvider` CloudStream plugin.
//!
//! Pipeline:
//! 1. **Catalog** — KVS grids (`div.item`) on home / category / search pages.
//!    Card links are `/z/o.php?l=video&u=<video-url>` redirect wrappers that
//!    get unwrapped (with percent-decoding and `pqr=` tracker stripping).
//! 2. **Details** — OpenGraph meta tags with `h1` / `.player-holder img`
//!    fallbacks.
//! 3. **Streams** — inline player JS (`video_url` 1080p, `video_alt_url`
//!    480p), `get_file`/`download` anchors carrying `.mp4`, and a
//!    `remote_control.php` last-resort fallback.

use scraper::{ElementRef, Html, Selector};
use serde_json::{json, Value};
use std::time::Duration;
use ureq::{Agent, Response};

pub const BASE_URL: &str = "https://videoxxx.sex";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// Telegram promo injected into every overview, mirroring the original
/// provider's `withTelegram` plot line.
pub const TELEGRAM_URL: &str = "https://t.me/projectredfox";

/// Home sections, mirroring the original provider's `mainPage` list
/// (`$mainUrl` = https://videoxxx.sex).
const HOME_SECTIONS: &[(&str, &str)] = &[
    ("Home", "/"),
    ("Latest Updates", "/latest-updates/"),
    ("Top Rated", "/top-rated/"),
    ("Most Viewed", "/most-popular/"),
    ("Desi", "/categories/desi/"),
    ("Amateur", "/categories/amateur/"),
    ("Indian", "/categories/indian/"),
    ("Asian", "/categories/asian/"),
    ("Blowjob", "/categories/blowjob/"),
    ("Brunette", "/categories/brunette/"),
    ("Threesome", "/categories/threesome/"),
    ("Cum In Mouth", "/categories/cum-in-mouth/"),
    ("Small Tits", "/categories/small-tits/"),
    ("Interracial", "/categories/interracial/"),
];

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

/// Browser-like request headers, mirroring the original provider's
/// `getHeaders()`.
fn base_headers() -> Vec<(&'static str, String)> {
    vec![
        ("User-Agent", UA.to_string()),
        (
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8"
                .to_string(),
        ),
        ("Accept-Language", "en-US,en;q=0.5".to_string()),
        ("Referer", format!("{BASE_URL}/")),
        ("DNT", "1".to_string()),
        // Must be set explicitly with canonical casing (see movielinkbd):
        // ureq's implicit lowercase `accept-encoding` can trip bot rules.
        ("Accept-Encoding", "gzip".to_string()),
        ("Upgrade-Insecure-Requests", "1".to_string()),
    ]
}

fn http_get(url: &str) -> Result<Response, String> {
    let mut req = agent().get(url);
    for (k, v) in base_headers() {
        req = req.set(k, &v);
    }
    req.call().map_err(|e| format!("Network error: {e}"))
}

fn http_get_doc(url: &str) -> Result<Html, String> {
    let body = http_get(url)?
        .into_string()
        .map_err(|e| format!("Read error: {e}"))?;
    Ok(Html::parse_document(&body))
}

// ------------------------------------------------------------- html utils

/// Joins all descendant text, whitespace-collapsed (close to Jsoup `text()`).
fn text_of(el: &ElementRef) -> String {
    let mut out = String::new();
    for t in el.text() {
        out.push_str(t);
        out.push(' ');
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `fixUrl` from the original provider: resolves `//host/...`, `/path` and
/// bare relative values against the site base.
fn fix_url(url: &str) -> String {
    let u = url.trim();
    if u.is_empty() {
        return String::new();
    }
    if let Some(rest) = u.strip_prefix("//") {
        return format!("https://{rest}");
    }
    if u.starts_with('/') {
        return format!("{BASE_URL}{u}");
    }
    if !u.starts_with("http") {
        return format!("{BASE_URL}/{u}");
    }
    u.to_string()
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

/// Decodes the handful of entities KVS emits inside `u=` wrapper values.
fn percent_decode(s: &str) -> String {
    s.replace("%3A", ":")
        .replace("%2F", "/")
        .replace("%3F", "?")
        .replace("%3D", "=")
        .replace("%26", "&")
        .replace("%25", "%")
}

/// Unwraps KVS out links — `/z/o.php?l=video&u=<url>&pqr=...` — back to the
/// real video URL. The wrapped value may be percent-encoded or plain; the
/// `?pqr=` tracker suffix is dropped either way (Kotlin `extractActualUrl`).
fn extract_actual_url(href: &str) -> String {
    let mut from = 0usize;
    while let Some(rel) = href[from..].find("u=") {
        let start = from + rel + 2;
        let raw = href[start..].split('&').next().unwrap_or("");
        let decoded = percent_decode(raw);
        if decoded.starts_with("http") {
            return decoded
                .split("?pqr=")
                .next()
                .unwrap_or(&decoded)
                .to_string();
        }
        from = start;
    }
    href.to_string()
}

/// Extracts the `'value'` / `"value"` that follows `key:` in inline player
/// JavaScript (`video_url: '...'`). No regex dependency — manual scan, like
/// the other crates in this repo.
fn js_quoted_value<'a>(hay: &'a str, key: &str) -> Option<&'a str> {
    let bytes = hay.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = hay[from..].find(key) {
        let mut i = from + rel + key.len();
        while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
            i += 1;
        }
        if bytes.get(i) == Some(&b':') {
            i += 1;
            while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
                i += 1;
            }
            if let Some(&quote) = bytes.get(i) {
                if quote == b'\'' || quote == b'"' {
                    let start = i + 1;
                    if let Some(end) = hay[start..].find(quote as char) {
                        let end = start + end;
                        let val = &hay[start..end];
                        if !val.contains('\n') {
                            return Some(val);
                        }
                    }
                }
            }
        }
        from += rel + key.len();
    }
    None
}

// ---------------------------------------------------------------- catalog

struct Card {
    id: String,
    name: String,
    poster: String,
}

/// `div.item` → id (unwrapped absolute video URL), name, poster.
fn parse_cards(doc: &Html) -> Vec<Card> {
    let Ok(items_sel) = Selector::parse("div.item") else {
        return Vec::new();
    };
    let Ok(link_sel) = Selector::parse("a[href]") else {
        return Vec::new();
    };
    let Ok(title_sel) = Selector::parse("strong.title") else {
        return Vec::new();
    };
    let Ok(img_sel) = Selector::parse("img.thumb") else {
        return Vec::new();
    };

    let mut out: Vec<Card> = Vec::new();
    for item in doc.select(&items_sel) {
        let Some(link) = item.select(&link_sel).next() else {
            continue;
        };
        let href = link.value().attr("href").unwrap_or("").trim().to_string();
        if href.is_empty() {
            continue;
        }
        // Skip non-video links (login, signup, support, feedback).
        let lower = href.to_ascii_lowercase();
        if ["login", "signup", "support", "feedback"]
            .iter()
            .any(|k| lower.contains(k))
        {
            continue;
        }

        let mut name = item
            .select(&title_sel)
            .next()
            .map(|t| text_of(&t))
            .unwrap_or_default();
        if name.is_empty() {
            name = link.value().attr("title").unwrap_or("").trim().to_string();
        }
        if name.is_empty() {
            continue;
        }

        let poster = item
            .select(&img_sel)
            .next()
            .and_then(|i| {
                i.value()
                    .attr("src")
                    .or_else(|| i.value().attr("data-src"))
                    .or_else(|| i.value().attr("data-webp"))
            })
            .map(fix_url)
            .unwrap_or_default();

        out.push(Card {
            id: extract_actual_url(&href),
            name,
            poster,
        });
    }
    out
}

fn card_to_item(c: &Card) -> Value {
    json!({
        "id": c.id,
        "name": c.name,
        "poster": if c.poster.is_empty() { Value::Null } else { json!(c.poster) },
        "type": "movie",
    })
}

/// `.pagination .next a` presence — the original provider's `hasNextPage`.
fn has_next_page(doc: &Html) -> bool {
    Selector::parse(".pagination .next a")
        .ok()
        .map(|s| doc.select(&s).next().is_some())
        .unwrap_or(false)
}

// ------------------------------------------------------------- endpoints

/// Builds the page-N URL for a section path. The root listing paginates
/// through `/latest-updates/N/` (what the site's own Next link uses); every
/// other section appends `/N/` to its canonical path.
fn section_url(path: &str, page: i32) -> String {
    if page <= 1 {
        return format!("{BASE_URL}{path}");
    }
    if path == "/" {
        return format!("{BASE_URL}/latest-updates/{page}/");
    }
    format!("{}/{}{page}/", BASE_URL, path.trim_end_matches('/'))
}

fn fetch_section(title: &str, path: &str, page: i32) -> Result<(Value, bool), String> {
    let doc = http_get_doc(&section_url(path, page))?;
    let cards = parse_cards(&doc);
    let more = has_next_page(&doc);
    let items: Vec<Value> = cards.iter().map(card_to_item).collect();
    Ok((json!({ "title": title, "items": items }), more))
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
                Ok((sec, _)) => {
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
            return Err("VideoXXX returned an empty catalog".into());
        }
        Ok(json!({ "sections": sections, "hasMore": true }))
    } else {
        let (sec, more) = fetch_section("Home", "/", page)?;
        let empty = sec
            .get("items")
            .and_then(Value::as_array)
            .map(|a| a.is_empty())
            .unwrap_or(true);
        Ok(json!({ "sections": [sec], "hasMore": !empty && more }))
    }
}

pub fn search(query: &str, page: i32) -> Result<Value, String> {
    let q = query.trim();
    if q.is_empty() || page != 1 {
        return Ok(json!({ "items": [], "hasMore": false }));
    }
    let url = format!("{BASE_URL}/search/{}/", urlencode(q));
    let doc = http_get_doc(&url)?;
    let cards = parse_cards(&doc);
    let items: Vec<Value> = cards.iter().map(card_to_item).collect();
    Ok(json!({ "items": items, "hasMore": false }))
}

fn meta_content(doc: &Html, selector: &str) -> String {
    Selector::parse(selector)
        .ok()
        .and_then(|s| doc.select(&s).next())
        .and_then(|m| m.value().attr("content"))
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .unwrap_or("")
        .to_string()
}

/// Prepends the Telegram promo line to a description, mirroring the
/// original provider's `withTelegram` plot decoration.
fn with_telegram(base: &str) -> String {
    let line = format!("\u{1F4E2} Join our Telegram channel: {TELEGRAM_URL}");
    let clean = base.trim();
    if clean.is_empty() {
        line
    } else {
        format!("{line}\n\n{clean}")
    }
}

pub fn details(id: &str) -> Result<Value, String> {
    if id.is_empty() {
        return Err("Missing media reference".into());
    }
    let doc = http_get_doc(id)?;

    // ---- title: og:title, else h1
    let mut name = meta_content(&doc, r#"meta[property="og:title"]"#);
    if name.is_empty() {
        if let Ok(sel) = Selector::parse("h1") {
            if let Some(h1) = doc.select(&sel).next() {
                name = text_of(&h1);
            }
        }
    }
    if name.is_empty() {
        name = "Unknown Title".to_string();
    }

    // ---- poster: og:image, else .player-holder img
    let mut poster = meta_content(&doc, r#"meta[property="og:image"]"#);
    if poster.is_empty() {
        if let Ok(sel) = Selector::parse(".player-holder img") {
            if let Some(img) = doc.select(&sel).next() {
                poster = img.value().attr("src").unwrap_or("").to_string();
            }
        }
    }
    poster = fix_url(&poster);

    // ---- description: og:description, else .block-details .item em
    let mut overview = meta_content(&doc, r#"meta[property="og:description"]"#);
    if overview.is_empty() {
        if let Ok(sel) = Selector::parse(".block-details .item em") {
            if let Some(em) = doc.select(&sel).next() {
                overview = text_of(&em);
            }
        }
    }

    Ok(json!({
        "id": id,
        "name": name,
        "overview": with_telegram(&overview),
        "poster": if poster.is_empty() { Value::Null } else { json!(poster) },
        "backdrop": Value::Null,
        "type": "movie",
        "year": Value::Null,
        "genres": [],
        "seasons": [],
    }))
}

/// Joins every `<script>` body with newlines, with `\/` escapes normalized
/// to `/` so literal URL matching works (Kotlin joined `it.html()`).
fn collect_scripts(doc: &Html) -> String {
    let Ok(sel) = Selector::parse("script") else {
        return String::new();
    };
    let mut out = String::new();
    for s in doc.select(&sel) {
        for t in s.text() {
            out.push_str(t);
        }
        out.push('\n');
    }
    out.replace("\\/", "/")
}

/// `https://stor2.videoxxx.sex/remote_control.php?file=...` last-resort
/// fallback (original provider's `remotePattern`).
fn find_remote_control(scripts: &str) -> Option<String> {
    const NEEDLE: &str = "https://stor2.videoxxx.sex/remote_control.php?file=";
    let rest = &scripts[scripts.find(NEEDLE)?..];
    let end = rest
        .find(|c: char| c == '"' || c == '\'' || c.is_whitespace())
        .unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

pub fn sources(id: &str) -> Result<Value, String> {
    if id.is_empty() {
        return Err("Missing media reference".into());
    }
    let doc = http_get_doc(id)?;
    let scripts = collect_scripts(&doc);

    // (url, quality label) pairs, deduplicated like the original.
    let mut found: Vec<(String, &str)> = Vec::new();

    // Primary stream (Kotlin: 1080p)
    if let Some(u) = js_quoted_value(&scripts, "video_url") {
        found.push((u.replace("&amp;", "&"), "1080p"));
    }
    // Alternative stream (Kotlin: 480p)
    if let Some(u) = js_quoted_value(&scripts, "video_alt_url") {
        found.push((u.replace("&amp;", "&"), "480p"));
    }

    // Download anchors carrying .mp4 (Kotlin: quality "Original")
    if let Ok(sel) = Selector::parse("a[href*='get_file'], a[href*='download']") {
        for a in doc.select(&sel) {
            let href = a.value().attr("href").unwrap_or("");
            if !href.contains(".mp4") {
                continue;
            }
            let url = href
                .replace("&amp;", "&")
                .split("&download=true")
                .next()
                .unwrap_or("")
                .to_string();
            if url.is_empty() || found.iter().any(|(u, _)| *u == url) {
                continue;
            }
            found.push((url, "Original"));
        }
    }

    // Fallback: video_id-gated remote_control player config (Kotlin: "HD")
    if found.is_empty() && js_quoted_value(&scripts, "video_id").is_some() {
        if let Some(rc) = find_remote_control(&scripts) {
            found.push((rc, "HD"));
        }
    }

    if found.is_empty() {
        return Err("No playable streams found for this title".into());
    }

    let headers = json!({
        "Referer": format!("{BASE_URL}/"),
        "User-Agent": UA,
        "Accept": "*/*",
        "Accept-Encoding": "identity;q=1, *;q=0",
    });

    let out: Vec<Value> = found
        .iter()
        .enumerate()
        .map(|(i, (url, quality))| {
            json!({
                "id": format!("videoxxx-{i}"),
                "name": format!("VideoXXX - {quality}"),
                "url": fix_url(url),
                "type": "mp4",
                "quality": quality,
                "headers": headers,
            })
        })
        .collect();

    Ok(json!({ "sources": out }))
}
