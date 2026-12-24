//! DesiTales provider port (ABI v1), reverse-engineered from the
//! `com.desitales.DesiTalesProvider` CloudStream plugin.
//!
//! Pipeline:
//! 1. **Catalog** — KVS grids (`div.item`, ad items skipped) under the
//!    `/videos` path on home / category / search pages; card links must point
//!    at `/videos/` pages.
//! 2. **Details** — OpenGraph meta tags with `h1` / `.video-holder img.thumb`
//!    fallbacks and HTML-entity-cleaned descriptions.
//! 3. **Streams** — no playable URLs are exposed by the page; instead the
//!    `video_id` flashvar plus the screenshots folder (`/videos_screenshots/
//!    <folder>/<id>/`, `get_file` paths or the JSON-LD `contentUrl`) yield
//!    the direct CDN file `https://cdn.desitales2.com/<folder>/<id>/<id>.mp4`.

use scraper::{ElementRef, Html, Selector};
use serde_json::{json, Value};
use std::time::Duration;
use ureq::{Agent, Response};

pub const BASE_URL: &str = "https://www.desitales2.com";
pub const VIDEOS_URL: &str = "https://www.desitales2.com/videos";
pub const CDN_URL: &str = "https://cdn.desitales2.com";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// Telegram promo injected into every overview, mirroring the original
/// provider's `withTelegram` plot line.
pub const TELEGRAM_URL: &str = "https://t.me/projectredfox";

const CF_MSG: &str =
    "DesiTales is behind a Cloudflare human check right now. Please try again later.";

/// Home sections, mirroring the original provider's `mainPage` list
/// (`$mainUrl` = https://www.desitales2.com/videos).
const HOME_SECTIONS: &[(&str, &str)] = &[
    ("Home", "/videos/"),
    ("Latest Updates", "/videos/latest-updates/"),
    ("Top Rated", "/videos/top-rated/"),
    ("Most Viewed", "/videos/most-popular/"),
    ("Indian Sex MMS", "/videos/category/indian-sex-mms/"),
    ("Couple Sex", "/videos/category/couple-sex-video/"),
    ("Bhabhi Sex", "/videos/category/bhabhi-sex-video/"),
    ("Indian Sex", "/videos/category/indian-sex-video/"),
    ("Bangla Sex", "/videos/category/bangla-sex/"),
    ("College Girl Sex", "/videos/category/college-girl-sex/"),
    ("Mallu Sex", "/videos/category/mallu-sex/"),
    ("Pakistani Sex", "/videos/category/pakistani-sex-video/"),
    ("Indian XXX", "/videos/category/indian-xxx/"),
    ("English XXX", "/videos/category/english-xxx-video/"),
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

/// Browser-like request headers. The site sits behind Cloudflare, so — like
/// the movielinkbd crate — `Accept-Encoding` is set explicitly with canonical
/// casing and the `Sec-Fetch-*` set is sent to look less bot-like.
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
        ("Accept-Encoding", "gzip".to_string()),
        ("Sec-Fetch-Dest", "document".to_string()),
        ("Sec-Fetch-Mode", "navigate".to_string()),
        ("Sec-Fetch-Site", "none".to_string()),
        ("Sec-Fetch-User", "?1".to_string()),
        ("Upgrade-Insecure-Requests", "1".to_string()),
    ]
}

fn http_get(url: &str) -> Result<Response, String> {
    let mut req = agent().get(url);
    for (k, v) in base_headers() {
        req = req.set(k, &v);
    }
    match req.call() {
        Ok(r) => Ok(r),
        // Cloudflare answers challenges with 403/503.
        Err(ureq::Error::Status(403, _)) | Err(ureq::Error::Status(503, _)) => Err(CF_MSG.into()),
        Err(e) => Err(format!("Network error: {e}")),
    }
}

fn http_get_doc(url: &str) -> Result<Html, String> {
    let body = http_get(url)?
        .into_string()
        .map_err(|e| format!("Read error: {e}"))?;
    if body.contains("Just a moment") || body.contains("cf-turnstile") {
        return Err(CF_MSG.into());
    }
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

/// `cleanDescription` from the original provider: strips tags, decodes the
/// common entities and collapses whitespace.
fn clean_description(d: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in d.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extracts the `'value'` / `"value"` that follows `key:` in inline player
/// JavaScript (`video_id: '1234'`). Manual scan, no regex dependency.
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

/// `div.item` → id (absolute video page URL), name, poster. Ad items are
/// skipped and links must point at `/videos/` pages (original
/// `toSearchResult` filters).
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
        // `.ad` class items are banners (Kotlin `hasClass("ad")` filter).
        if item.value().attr("class").unwrap_or("").split_whitespace().any(|c| c == "ad") {
            continue;
        }
        let Some(link) = item.select(&link_sel).next() else {
            continue;
        };
        let href = link.value().attr("href").unwrap_or("").trim().to_string();
        if href.is_empty() {
            continue;
        }
        let lower = href.to_ascii_lowercase();
        if !lower.contains("/videos/")
            || lower.contains("support_us")
            || lower.contains("login")
            || lower.contains("signup")
        {
            continue;
        }

        // Title lives on the link's `title` attribute first, then strong.title.
        let mut name = link.value().attr("title").unwrap_or("").trim().to_string();
        if name.is_empty() {
            name = item
                .select(&title_sel)
                .next()
                .map(|t| text_of(&t))
                .unwrap_or_default();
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
                    .or_else(|| i.value().attr("data-webp"))
                    .or_else(|| i.value().attr("data-preview"))
            })
            .map(fix_url)
            .unwrap_or_default();

        out.push(Card {
            id: fix_url(&href),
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

/// Builds the page-N URL for a section path. The `/videos` root listing
/// paginates through `/videos/latest-updates/N/` (KVS convention, matching
/// the site's own Next link); every other section appends `/N/`.
fn section_url(path: &str, page: i32) -> String {
    if page <= 1 {
        return format!("{BASE_URL}{path}");
    }
    if path == "/videos/" {
        return format!("{VIDEOS_URL}/latest-updates/{page}/");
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
            return Err("DesiTales returned an empty catalog".into());
        }
        Ok(json!({ "sections": sections, "hasMore": true }))
    } else {
        let (sec, more) = fetch_section("Home", "/videos/", page)?;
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
    let url = format!("{VIDEOS_URL}/search/{}/", urlencode(q));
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

    // ---- poster: og:image, else .video-holder img.thumb
    let mut poster = meta_content(&doc, r#"meta[property="og:image"]"#);
    if poster.is_empty() {
        if let Ok(sel) = Selector::parse(".video-holder img.thumb") {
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
    let overview = clean_description(&overview);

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

/// Joins every `<script>` body with newlines, `\/` escapes normalized to `/`
/// (Kotlin joined `it.html()`).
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

/// Folder id from screenshot paths: `/videos_screenshots/<folder>/<video_id>/`
/// (Kotlin `imgPattern`).
fn folder_from_screenshots(scripts: &str, video_id: &str) -> Option<String> {
    let needle = format!("/{video_id}/");
    let mut from = 0usize;
    while let Some(rel) = scripts[from..].find("videos_screenshots/") {
        let start = from + rel + "videos_screenshots/".len();
        let rest = &scripts[start..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() && rest[digits.len()..].starts_with(&needle) {
            return Some(digits);
        }
        from += rel + "videos_screenshots/".len();
    }
    None
}

/// Folder id from `get_file` paths: `/get_file/<n>/<hash>/<folder>/<video_id>/`
/// (Kotlin `getFilePattern`).
fn folder_from_get_file(scripts: &str, video_id: &str) -> Option<String> {
    let mut from = 0usize;
    while let Some(rel) = scripts[from..].find("get_file/") {
        let start = from + rel + "get_file/".len();
        let rest = &scripts[start..];
        // segments: <n> / <hash> / <folder> / <video_id>/...
        let mut it = rest.splitn(4, '/');
        let n = it.next().unwrap_or("");
        let hash = it.next().unwrap_or("");
        let folder = it.next().unwrap_or("");
        let tail = it.next().unwrap_or("");
        if !n.is_empty()
            && n.chars().all(|c| c.is_ascii_digit())
            && !hash.is_empty()
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && !folder.is_empty()
            && folder.chars().all(|c| c.is_ascii_digit())
            && tail.starts_with(video_id)
            && tail[video_id.len()..].starts_with('/')
        {
            return Some(folder.to_string());
        }
        from += rel + "get_file/".len();
    }
    None
}

/// Folder id from the JSON-LD `contentUrl`: `".../<folder>/<video_id>/..."`
/// (Kotlin `contentUrlPattern`).
fn folder_from_ld_json(doc: &Html, video_id: &str) -> Option<String> {
    let Ok(sel) = Selector::parse(r#"script[type="application/ld+json"]"#) else {
        return None;
    };
    let needle = format!("/{video_id}/");
    for script in doc.select(&sel) {
        let body: String = script.text().collect();
        for (key, quote) in [("\"contentUrl\"", '"'), ("'contentUrl'", '\'')] {
            if let Some(pos) = body.find(key) {
                let rest = &body[pos + key.len()..];
                let rest = rest.trim_start().strip_prefix(':').unwrap_or(rest);
                let rest = rest.trim_start();
                if rest.starts_with(quote) {
                    if let Some(end) = rest[1..].find(quote) {
                        let url = &rest[1..1 + end];
                        if let Some(p) = url.find(&needle) {
                            let before = &url[..p];
                            let folder: String =
                                before.chars().rev().take_while(|c| *c != '/').collect();
                            let folder: String = folder.chars().rev().collect();
                            if !folder.is_empty() && folder.chars().all(|c| c.is_ascii_digit()) {
                                return Some(folder);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// `extractVideoInfo` + `constructCdnUrl` from the original provider:
/// `(video_id, folder)` → direct CDN mp4.
fn construct_cdn_url(doc: &Html, scripts: &str, video_id: &str) -> String {
    let folder = folder_from_screenshots(scripts, video_id)
        .or_else(|| folder_from_get_file(scripts, video_id))
        .or_else(|| folder_from_ld_json(doc, video_id))
        .unwrap_or_else(|| "3000".to_string());
    format!("{CDN_URL}/{folder}/{video_id}/{video_id}.mp4")
}

pub fn sources(id: &str) -> Result<Value, String> {
    if id.is_empty() {
        return Err("Missing media reference".into());
    }

    // Already a CDN URL (Kotlin loadLinks fast path).
    if id.contains("cdn.desitales2.com") {
        return Ok(json!({ "sources": [cdn_source(0, id)] }));
    }

    let doc = http_get_doc(id)?;
    let scripts = collect_scripts(&doc);

    let video_id = js_quoted_value(&scripts, "video_id")
        .or_else(|| js_quoted_value(&scripts, "videoId"))
        .ok_or_else(|| "No playable streams found for this title".to_string())?;

    let url = construct_cdn_url(&doc, &scripts, video_id);
    Ok(json!({ "sources": [cdn_source(0, &url)] }))
}

/// One CDN mp4 link, matching the original provider's ExtractorLink
/// (referer + browser headers, 1080p label).
fn cdn_source(index: usize, url: &str) -> Value {
    json!({
        "id": format!("desitales-{index}"),
        "name": "DesiTales - HD",
        "url": url,
        "type": "mp4",
        "quality": "1080p",
        "headers": {
            "Referer": format!("{BASE_URL}/"),
            "User-Agent": UA,
            "Accept": "*/*",
        },
    })
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_values() {
        let js = "var flashvars = { video_id: '3651', videoUrl: \"mp4\", video_alt_url: 'x' };";
        assert_eq!(js_quoted_value(js, "video_id"), Some("3651"));
        assert_eq!(js_quoted_value(js, "videoId"), None);
        assert_eq!(
            js_quoted_value("config = { videoId : \"77\" };", "videoId"),
            Some("77")
        );
        // key must be directly followed by ':' — no partial key matches
        let js2 = "a = { video_url_text: 'nope', video_url: 'yes' };";
        assert_eq!(js_quoted_value(js2, "video_url"), Some("yes"));
    }

    #[test]
    fn folder_from_screenshots_path() {
        let scripts = "var thumb = 'https://www.desitales2.com/contents/videos_screenshots/3000/3651/1.jpg';";
        assert_eq!(folder_from_screenshots(scripts, "3651"), Some("3000".to_string()));
        assert_eq!(folder_from_screenshots(scripts, "9999"), None);
    }

    #[test]
    fn folder_from_get_file_path() {
        let scripts = "u = 'https://www.desitales2.com/get_file/2/9f8e7d6c5b4a/3000/3651/3651.mp4/?md5=x';";
        assert_eq!(folder_from_get_file(scripts, "3651"), Some("3000".to_string()));
        assert_eq!(folder_from_get_file(scripts, "777"), None);
    }

    #[test]
    fn folder_from_ld_json_content_url() {
        let html = Html::parse_document(
            r#"<script type="application/ld+json">{"@type":"VideoObject",
            "contentUrl":"https://www.desitales2.com/get_file/2/abc123/3000/3651/3651.mp4/"}</script>"#,
        );
        assert_eq!(folder_from_ld_json(&html, "3651"), Some("3000".to_string()));
    }

    #[test]
    fn description_cleaning() {
        let raw = "  Desi &lt;bhabhi&gt;&amp; devar &quot;secret&#34; tape<br>full video  ";
        assert_eq!(
            clean_description(raw),
            "Desi <bhabhi>& devar \"secret\" tape full video"
        );
    }

    #[test]
    fn listing_cards_filter_ads_and_non_videos() {
        let html = Html::parse_document(
            r#"
            <div class="item ad"><a href="/tour/"><img class="thumb" src="/ad.jpg"></a></div>
            <div class="item">
              <a href="https://www.desitales2.com/videos/3651/bhabhi-sex.html" title="Bhabhi Sex Video">
                <img class="thumb" src="/contents/videos_screenshots/3000/3651/1.jpg">
              </a>
            </div>
            <div class="item">
              <a href="https://www.desitales2.com/members/login/"><strong class="title">Login</strong></a>
            </div>
            <div class="item">
              <a href="https://www.desitales2.com/videos/7777/couple.html"><strong class="title">Couple Sex</strong></a>
            </div>
            "#,
        );
        let cards = parse_cards(&html);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].id, "https://www.desitales2.com/videos/3651/bhabhi-sex.html");
        assert_eq!(cards[0].name, "Bhabhi Sex Video");
        assert_eq!(cards[0].poster, "https://www.desitales2.com/contents/videos_screenshots/3000/3651/1.jpg");
        // strong.title fallback when the link has no title attribute
        assert_eq!(cards[1].name, "Couple Sex");
    }

    #[test]
    fn sources_builds_cdn_url() {
        let html = Html::parse_document(
            r#"
            <script type="application/ld+json">{"contentUrl":"https://www.desitales2.com/get_file/2/abc/3000/3651/3651.mp4/"}</script>
            <script>
              var flashvars = {
                video_id: '3651',
                preview: 'https://www.desitales2.com/contents/videos_screenshots/3000/3651/1.jpg'
              };
            </script>
            "#,
        );
        let scripts = collect_scripts(&html);
        let vid = js_quoted_value(&scripts, "video_id").unwrap();
        assert_eq!(vid, "3651");
        let url = construct_cdn_url(&html, &scripts, vid);
        assert_eq!(url, "https://cdn.desitales2.com/3000/3651/3651.mp4");
    }

    #[test]
    fn cdn_url_passthrough() {
        let out = sources("https://cdn.desitales2.com/3000/3651/3651.mp4").unwrap();
        let srcs = out["sources"].as_array().unwrap();
        assert_eq!(srcs.len(), 1);
        assert_eq!(srcs[0]["url"], "https://cdn.desitales2.com/3000/3651/3651.mp4");
        assert_eq!(srcs[0]["type"], "mp4");
    }
}
