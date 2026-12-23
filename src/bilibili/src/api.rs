//! Bilibili.tv API client and mapping to ZeroStream extension JSON (ABI v1).
//!
//! Reverse-engineered from the public `api.bilibili.tv/intl/gateway/web`
//! endpoints used by the www.bilibili.tv web player (search_v2, ogv timeline,
//! season_info, episodes, playurl, ugc play/info, subtitle).

use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;
use ureq::Agent;

pub const WEB_URL: &str = "https://www.bilibili.tv";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const API: &str = "https://api.bilibili.tv/intl/gateway/web/";

// ------------------------------------------------------------------ http

fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(25))
            .user_agent(UA)
            .build()
    })
}

fn get_json(path_query: &str) -> Result<Value, String> {
    let url = format!("{API}{path_query}");
    let resp = agent()
        .get(&url)
        .set("Referer", WEB_URL)
        .set("Origin", WEB_URL)
        .set("Accept", "application/json, text/plain, */*")
        .set("Accept-Language", "en-US,en;q=0.9")
        .call()
        .map_err(|e| format!("Network error: {e}"))?;
    let body = resp
        .into_string()
        .map_err(|e| format!("Failed to read response: {e}"))?;
    serde_json::from_str(&body).map_err(|_| "Invalid response from Bilibili".to_string())
}

fn api_data(path_query: &str) -> Result<Value, String> {
    let v = get_json(path_query)?;
    let code = v.get("code").and_then(Value::as_i64).unwrap_or(-1);
    if code != 0 {
        let msg = v.get("message").and_then(Value::as_str).unwrap_or("unknown");
        return Err(format!("Bilibili API error {code}: {msg}"));
    }
    Ok(v.get("data").cloned().unwrap_or(Value::Null))
}

// ------------------------------------------------------------------ helpers

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Accepts string or number JSON values (bilibili mixes these across fields).
fn num_or_str(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(x)) => x.to_string(),
        _ => String::new(),
    }
}

fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map(|a| a.as_slice())
        .unwrap_or(&[])
}

fn first_str(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        let x = s(v, k);
        if !x.is_empty() {
            return x.to_string();
        }
    }
    String::new()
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

fn parse_year(text: &str) -> Option<i64> {
    let mut best: Option<i64> = None;
    for token in text.split(|c: char| !c.is_ascii_digit()) {
        if token.len() == 4 {
            if let Ok(n) = token.parse::<i64>() {
                if (1900..=2100).contains(&n) {
                    best = Some(n);
                }
            }
        }
    }
    best
}

/// Human label for bilibili quality ids.
fn quality_name(q: i64) -> String {
    match q {
        5 | 30205 => "144P".into(),
        6 | 30206 => "240P".into(),
        16 | 30216 => "360P".into(),
        32 | 30232 => "480P".into(),
        64 | 30264 => "720P".into(),
        74 | 30274 => "720P (60fps)".into(),
        80 | 30280 => "1080P".into(),
        112 => "1080P+ (HD)".into(),
        116 => "1080P (60fps)".into(),
        120 => "4K".into(),
        125 => "HDR".into(),
        126 => "Dolby Vision".into(),
        127 => "8K".into(),
        _ => format!("{q}P"),
    }
}

fn style_names(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["styles", "style_list"] {
        for st in arr(v, key) {
            if let Some(x) = st.as_str() {
                if !x.is_empty() && !out.iter().any(|o: &String| o == x) {
                    out.push(x.to_string());
                }
            } else {
                for k in ["name", "title"] {
                    let x = s(st, k);
                    if !x.is_empty() && !out.iter().any(|o: &String| o == x) {
                        out.push(x.to_string());
                        break;
                    }
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ items

/// Maps one search module item to a ZeroStream MediaItem.
fn search_item(module: &Value, it: &Value) -> Option<Value> {
    let mtype = s(module, "type");
    if mtype == "ogv" {
        let sid = num_or_str(it, "season_id");
        if sid.is_empty() {
            return None;
        }
        Some(json!({
            "id": format!("season/{sid}"),
            "name": s(it, "title"),
            "poster": first_str(it, &["cover", "horizontal_cover", "vertical_cover"]),
            "type": "tv",
        }))
    } else if mtype == "ugc" {
        let aid = num_or_str(it, "aid");
        if aid.is_empty() {
            return None;
        }
        Some(json!({
            "id": format!("video/{aid}"),
            "name": s(it, "title"),
            "poster": s(it, "cover"),
            "type": "movie",
        }))
    } else {
        None
    }
}

// ------------------------------------------------------------------ home

fn timeline_section() -> Result<(String, Vec<Value>), String> {
    let data = api_data("v2/ogv/timeline?platform=web&s_locale=en_US")?;
    let mut items = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for day in arr(&data, "items") {
        for card in arr(day, "cards") {
            let sid = num_or_str(card, "season_id");
            if sid.is_empty() || !seen.insert(sid.clone()) {
                continue;
            }
            items.push(json!({
                "id": format!("season/{sid}"),
                "name": s(card, "title"),
                "poster": first_str(card, &["cover", "horizontal_cover", "vertical_cover"]),
                "type": "tv",
            }));
            if items.len() >= 20 {
                break;
            }
        }
        if items.len() >= 20 {
            break;
        }
    }
    Ok(("Latest Updates".into(), items))
}

fn genre_section(title: &'static str, kw: &'static str) -> Result<(String, Vec<Value>), String> {
    let data = api_data(&format!(
        "v2/search_v2?keyword={}&platform=web&pn=1&ps=20&s_locale=en_US",
        urlencode(kw)
    ))?;
    let mut items = Vec::new();
    for module in arr(&data, "modules") {
        for it in arr(module, "items") {
            if let Some(v) = search_item(module, it) {
                items.push(v);
            }
        }
    }
    items.truncate(12);
    Ok((title.to_string(), items))
}

pub fn home(page: i32) -> Result<Value, String> {
    if page > 1 {
        return Ok(json!({ "sections": [], "hasMore": false }));
    }
    const GENRES: &[(&str, &str)] = &[
        ("Anime", "anime"),
        ("Action", "action"),
        ("Drama", "drama"),
        ("Romance", "romance"),
        ("Isekai", "isekai"),
        ("Movies", "full movie"),
    ];

    let timeline = std::thread::spawn(timeline_section);
    let mut handles = Vec::new();
    for (title, kw) in GENRES {
        let t = *title;
        let k = *kw;
        handles.push(std::thread::spawn(move || genre_section(t, k)));
    }

    let mut sections: Vec<Value> = Vec::new();
    let mut last_err = String::new();
    let mut failures = 0usize;

    match timeline.join().unwrap_or_else(|_| Err("timeline panicked".into())) {
        Ok((title, items)) => {
            if !items.is_empty() {
                sections.push(json!({ "title": title, "items": items }));
            }
        }
        Err(e) => {
            failures += 1;
            last_err = e;
        }
    }
    for h in handles {
        match h.join().unwrap_or_else(|_| Err("search panicked".into())) {
            Ok((title, items)) => {
                if !items.is_empty() {
                    sections.push(json!({ "title": title, "items": items }));
                }
            }
            Err(e) => {
                failures += 1;
                last_err = e;
            }
        }
    }

    if sections.is_empty() && failures > 0 {
        return Err(last_err);
    }
    Ok(json!({ "sections": sections, "hasMore": false }))
}

// ------------------------------------------------------------------ search

pub fn search(query: &str, page: i32) -> Result<Value, String> {
    let q = query.trim();
    if q.is_empty() || page < 1 {
        return Ok(json!({ "items": [], "hasMore": false }));
    }
    let data = api_data(&format!(
        "v2/search_v2?keyword={}&platform=web&pn={page}&ps=30&s_locale=en_US",
        urlencode(q)
    ))?;
    let mut items = Vec::new();
    for module in arr(&data, "modules") {
        for it in arr(module, "items") {
            if let Some(v) = search_item(module, it) {
                items.push(v);
            }
        }
    }
    let has_more = data
        .get("has_next")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(json!({ "items": items, "hasMore": has_more }))
}

// ------------------------------------------------------------------ details

fn season_details(sid: &str) -> Result<Value, String> {
    let info = api_data(&format!(
        "v2/ogv/play/season_info?season_id={sid}&platform=web&s_locale=en_US"
    ))?;
    let season = info
        .get("season")
        .cloned()
        .ok_or_else(|| "Season not found".to_string())?;

    let mut seasons: Vec<Value> = Vec::new();
    let mut counter = 0i64;
    if let Ok(ed) = api_data(&format!(
        "v2/ogv/play/episodes?season_id={sid}&platform=web&s_locale=en_US"
    )) {
        for (idx, section) in arr(&ed, "sections").iter().enumerate() {
            let eps: Vec<Value> = arr(section, "episodes")
                .iter()
                .map(|ep| {
                    counter += 1;
                    let eid = num_or_str(ep, "episode_id");
                    let long = s(ep, "long_title_display");
                    let short = s(ep, "short_title_display");
                    json!({
                        "id": format!("ep/{eid}"),
                        "number": counter,
                        "title": if long.is_empty() { short } else { long },
                        "thumbnail": s(ep, "cover"),
                        "duration": null,
                    })
                })
                .collect();
            let mut title = s(section, "title").to_string();
            if title.is_empty() {
                title = s(section, "ep_list_title").to_string();
            }
            if title.is_empty() {
                title = format!("Season {}", idx + 1);
            }
            seasons.push(json!({ "number": idx + 1, "title": title, "episodes": eps }));
        }
    }

    Ok(json!({
        "id": format!("season/{sid}"),
        "name": s(&season, "title"),
        "overview": s(&season, "description"),
        "poster": first_str(&season, &["horizontal_cover", "cover"]),
        "backdrop": s(&season, "horizontal_cover"),
        "type": "tv",
        "year": parse_year(s(&season, "player_date")),
        "genres": style_names(&season),
        "seasons": seasons,
    }))
}

fn video_details(aid: &str) -> Result<Value, String> {
    let data = api_data(&format!(
        "v2/ugc/play/info?aid={aid}&platform=web&s_locale=en_US"
    ))?;
    let arch = data
        .get("archive")
        .cloned()
        .ok_or_else(|| "Video not found".to_string())?;
    let uploader = arch.get("uploader").cloned().unwrap_or(Value::Null);
    let author = s(&uploader, "name");
    let desc = s(&arch, "desc");
    let overview = if desc.is_empty() {
        format!("Uploaded by {author}")
    } else {
        desc.to_string()
    };
    Ok(json!({
        "id": format!("video/{aid}"),
        "name": s(&arch, "title"),
        "overview": overview,
        "poster": s(&arch, "cover"),
        "type": "movie",
        "year": parse_year(s(&arch, "formatted_pub_date")),
        "genres": [],
        "seasons": [],
    }))
}

pub fn details(id: &str) -> Result<Value, String> {
    if let Some(sid) = id.strip_prefix("season/") {
        season_details(sid)
    } else if let Some(aid) = id.strip_prefix("video/") {
        video_details(aid)
    } else if id.starts_with("ep/") {
        Err("Open the season first, then pick an episode".into())
    } else {
        Err(format!("Unknown media id: {id}"))
    }
}

// ------------------------------------------------------------------ sources

struct StreamEntry {
    q: i64,
    label: String,
    url: String,
    codecs: String,
    bandwidth: i64,
    width: i64,
    height: i64,
    is_hls: bool,
}

struct AudioEntry {
    url: String,
    codecs: String,
    bandwidth: i64,
}

fn desc_words(si: &Value) -> String {
    arr(si, "desc_words")
        .iter()
        .filter_map(|w| {
            w.as_str()
                .map(|x| x.to_string())
                .or_else(|| w.get("str").and_then(Value::as_str).map(|x| x.to_string()))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn pick_audio(playurl: &Value) -> Option<AudioEntry> {
    let mut best: Option<(i64, AudioEntry)> = None;
    for a in arr(playurl, "audio_resource") {
        let url = s(a, "url");
        if url.is_empty() {
            continue;
        }
        let q = a.get("quality").and_then(Value::as_i64).unwrap_or(0);
        let e = AudioEntry {
            url: url.to_string(),
            codecs: s(a, "codecs").to_string(),
            bandwidth: a.get("bandwidth").and_then(Value::as_i64).unwrap_or(128000),
        };
        if best.as_ref().map(|(bq, _)| q > *bq).unwrap_or(true) {
            best = Some((q, e));
        }
    }
    best.map(|(_, e)| e)
}

fn xml_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn build_mpd(e: &StreamEntry, audio: Option<&AudioEntry>, duration_s: f64) -> String {
    let dur_attr = if duration_s > 0.0 {
        format!(" mediaPresentationDuration=\"PT{duration_s:.3}S\"")
    } else {
        String::new()
    };
    let audio_block = match audio {
        Some(a) => format!(
            "    <AdaptationSet mimeType=\"audio/mp4\" contentType=\"audio\" lang=\"und\">\n      \
             <Representation id=\"audio\" codecs=\"{}\" bandwidth=\"{}\" startWithSAP=\"1\">\n        \
             <BaseURL>{}</BaseURL>\n      </Representation>\n    </AdaptationSet>\n",
            xml_esc(&a.codecs),
            a.bandwidth.max(1),
            xml_esc(&a.url)
        ),
        None => String::new(),
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" \
         profiles=\"urn:mpeg:dash:profile:isoff-on-demand:2011\" type=\"static\" \
         minBufferTime=\"PT1.5S\"{dur_attr}>\n  <Period>\n    \
         <AdaptationSet mimeType=\"video/mp4\" contentType=\"video\">\n      \
         <Representation id=\"video\" codecs=\"{}\" bandwidth=\"{}\" width=\"{}\" height=\"{}\" startWithSAP=\"1\">\n        \
         <BaseURL>{}</BaseURL>\n      </Representation>\n    </AdaptationSet>\n{audio_block}  </Period>\n</MPD>",
        xml_esc(&e.codecs),
        e.bandwidth.max(1),
        if e.width > 0 { e.width } else { 1280 },
        if e.height > 0 { e.height } else { 720 },
        xml_esc(&e.url),
    )
}

fn fetch_subtitles(query: &str) -> Value {
    let data = match api_data(query) {
        Ok(d) => d,
        Err(_) => return json!([]),
    };
    let mut out: Vec<Value> = Vec::new();
    for sub in arr(&data, "subtitles") {
        let url = s(sub, "url");
        if url.is_empty() {
            continue;
        }
        let lang = s(sub, "lang");
        let label = match sub.get("lang_doc") {
            Some(Value::String(x)) => x.clone(),
            Some(obj @ Value::Object(_)) => {
                let t = first_str(obj, &["title", "name"]);
                if t.is_empty() {
                    lang.to_string()
                } else {
                    t
                }
            }
            _ => lang.to_string(),
        };
        let format = if url.contains(".srt") { "srt" } else { "vtt" };
        out.push(json!({
            "url": url,
            "language": lang,
            "label": label,
            "format": format,
        }));
    }
    json!(out)
}

pub fn sources(id: &str) -> Result<Value, String> {
    let (play_url, sub_query) = if let Some(eid) = id.strip_prefix("ep/") {
        (
            format!("playurl?ep_id={eid}&s_locale=en_US&platform=web&qn=120"),
            Some(format!("v2/subtitle?ep_id={eid}&platform=web&s_locale=en_US")),
        )
    } else if let Some(aid) = id.strip_prefix("video/") {
        (
            format!("playurl?s_locale=en_US&platform=web&aid={aid}&qn=120"),
            Some(format!("v2/subtitle?aid={aid}&platform=web&s_locale=en_US")),
        )
    } else if id.starts_with("season/") {
        return Err("Pick an episode to play — this entry is a series".into());
    } else {
        return Err(format!("Unknown media id: {id}"));
    };

    let data = api_data(&play_url)?;
    let playurl = data
        .get("playurl")
        .cloned()
        .ok_or_else(|| "No stream data returned by Bilibili".to_string())?;

    let audio = pick_audio(&playurl);
    let mut seen_q: HashSet<i64> = HashSet::new();
    let mut entries: Vec<StreamEntry> = Vec::new();
    for v in arr(&playurl, "video") {
        let vr = match v.get("video_resource") {
            Some(x) => x,
            None => continue,
        };
        let url = s(vr, "url");
        if url.is_empty() {
            continue; // premium / geo-locked quality
        }
        let q = vr.get("quality").and_then(Value::as_i64).unwrap_or(0);
        if !seen_q.insert(q) {
            continue; // one entry per quality (server lists avc1 + hevc1)
        }
        let mut label = v
            .get("stream_info")
            .map(desc_words)
            .unwrap_or_default();
        if label.is_empty() {
            label = quality_name(q);
        }
        let codecs = s(vr, "codecs").to_string();
        if codecs.starts_with("hev1") || codecs.starts_with("hvc1") || codecs.starts_with("av01") {
            label.push_str(" (HEVC)");
        }
        entries.push(StreamEntry {
            q,
            label,
            url: url.to_string(),
            codecs,
            bandwidth: vr.get("bandwidth").and_then(Value::as_i64).unwrap_or(2_000_000),
            width: vr.get("width").and_then(Value::as_i64).unwrap_or(0),
            height: vr.get("height").and_then(Value::as_i64).unwrap_or(0),
            is_hls: url.contains(".m3u8"),
        });
    }

    if entries.is_empty() {
        return Err(
            "No playable streams for this title. It may be geo-locked (Bilibili.tv serves \
             some content only in Southeast Asia) or require a Bilibili premium subscription."
                .into(),
        );
    }

    // Best quality first.
    entries.sort_by(|a, b| b.q.cmp(&a.q));

    let duration_s = playurl
        .get("duration")
        .and_then(Value::as_i64)
        .unwrap_or(0) as f64
        / 1000.0;

    let subs = sub_query
        .as_deref()
        .map(fetch_subtitles)
        .unwrap_or(json!([]));

    let headers = json!({
        "Referer": WEB_URL,
        "User-Agent": UA,
        "Accept-Language": "en-US,en;q=0.9",
    });

    let mut sources_json: Vec<Value> = Vec::new();
    for e in &entries {
        let (url, typ, name) = if e.is_hls {
            (e.url.clone(), "hls", e.label.clone())
        } else {
            match crate::mpd::serve(build_mpd(e, audio.as_ref(), duration_s)) {
                Some(u) => (u, "dash", e.label.clone()),
                None => (
                    e.url.clone(),
                    "mp4",
                    format!("{} (video only, no audio)", e.label),
                ),
            }
        };
        sources_json.push(json!({
            "id": format!("{}-q{}", id.replace('/', "-"), e.q),
            "name": name,
            "url": url,
            "type": typ,
            "quality": quality_name(e.q),
            "headers": headers,
            "subtitles": subs,
        }));
    }

    Ok(json!({ "sources": sources_json }))
}
